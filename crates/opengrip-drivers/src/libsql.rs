use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use http_body_util::{BodyExt as _, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use opengrip_core::{
    CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError,
    EngineKind, ForeignKeyInfo, IndexInfo, QueryResult, SchemaInfo, TableInfo, TableKind,
    quote_ident,
};
use opengrip_sql::analyze_sql;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Instant;

type HttpClient = Client<
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
    Full<Bytes>,
>;

/// Pure-Rust LibSQL / Turso Hrana v2 HTTP pipeline driver.
pub struct LibSqlDriver {
    label: String,
    read_only: bool,
    endpoint: String,
    auth_token: String,
    client: HttpClient,
    live_subscribers: LiveMessageSubscribers,
}

impl LibSqlDriver {
    pub fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (url, auth_token) = match &config.target {
            ConnectionTarget::LibSql { url, auth_token } => (url, auth_token),
            _ => {
                return Err(DbError::InvalidConfig(
                    "Expected LibSQL / Turso connection config".to_string(),
                ));
            }
        };

        let http_base = if let Some(rest) = url.strip_prefix("libsql://") {
            format!("https://{rest}")
        } else {
            url.clone()
        };
        let endpoint = format!("{}/v2/pipeline", http_base.trim_end_matches('/'));

        let https = HttpsConnectorBuilder::new()
            .with_native_roots()
            .map_err(|e| DbError::ConnectionFailed(format!("TLS roots failed: {e}")))?
            .https_or_http()
            .enable_http1()
            .build();
        let client: HttpClient = Client::builder(TokioExecutor::new()).build(https);

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            endpoint,
            auth_token: auth_token.clone(),
            client,
            live_subscribers: new_live_subscribers(),
        })
    }

    async fn run_pipeline(&self, stmts: &[&str]) -> Result<Vec<Value>, DbError> {
        let mut requests: Vec<Value> = stmts
            .iter()
            .map(|sql| {
                json!({
                    "type": "execute",
                    "stmt": { "sql": *sql }
                })
            })
            .collect();
        requests.push(json!({ "type": "close" }));

        let payload = serde_json::to_string(&json!({ "requests": requests }))
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut req_builder = Request::builder()
            .method(Method::POST)
            .uri(&self.endpoint)
            .header("Content-Type", "application/json");
        if !self.auth_token.is_empty() {
            req_builder =
                req_builder.header("Authorization", format!("Bearer {}", self.auth_token));
        }

        let req = req_builder
            .body(Full::new(Bytes::from(payload)))
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let resp = self
            .client
            .request(req)
            .await
            .map_err(|e| DbError::ConnectionFailed(format!("LibSQL HTTP error: {e}")))?;

        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?
            .to_bytes();
        let body = String::from_utf8_lossy(&bytes).into_owned();
        if !status.is_success() {
            return Err(DbError::QueryFailed(format!(
                "LibSQL HTTP {status}: {}",
                body.trim()
            )));
        }

        let parsed: Value = serde_json::from_str(&body)
            .map_err(|e| DbError::QueryFailed(format!("Invalid LibSQL response JSON: {e}")))?;
        let results = parsed
            .get("results")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut out = Vec::new();
        for res in results.into_iter().take(stmts.len()) {
            if res.get("type").and_then(|v| v.as_str()) == Some("error") {
                let msg = res
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("LibSQL error");
                return Err(DbError::QueryFailed(msg.to_string()));
            }
            if let Some(exec_res) = res.get("response").and_then(|r| r.get("result")) {
                out.push(exec_res.clone());
            }
        }
        Ok(out)
    }
}

fn hrana_cell_to_value(val: &Value) -> CellValue {
    let ty = val.get("type").and_then(|v| v.as_str()).unwrap_or("null");
    match ty {
        "null" => CellValue::Null,
        "integer" => val
            .get("value")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<i64>().ok())
            .map(CellValue::Int)
            .unwrap_or(CellValue::Null),
        "float" => val
            .get("value")
            .and_then(|v| v.as_f64())
            .map(CellValue::Float)
            .unwrap_or(CellValue::Null),
        "text" => val
            .get("value")
            .and_then(|v| v.as_str())
            .map(|s| CellValue::Text(Arc::from(s)))
            .unwrap_or(CellValue::Null),
        "blob" => val
            .get("base64")
            .and_then(|v| v.as_str())
            .map(|s| CellValue::Text(Arc::from(s)))
            .unwrap_or(CellValue::Null),
        _ => CellValue::Null,
    }
}

fn hrana_result_to_query_result(val: &Value, max_rows: usize, elapsed_ms: u64) -> QueryResult {
    let cols_json = val.get("cols").and_then(|v| v.as_array());
    let rows_json = val.get("rows").and_then(|v| v.as_array());

    let columns: Vec<ColumnMeta> = cols_json
        .map(|arr| {
            arr.iter()
                .map(|c| ColumnMeta {
                    name: c
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    type_name: c
                        .get("decltype")
                        .and_then(|v| v.as_str())
                        .unwrap_or("TEXT")
                        .to_string(),
                    nullable: None,
                })
                .collect()
        })
        .unwrap_or_default();

    if columns.is_empty() {
        let affected = val
            .get("affected_row_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        return QueryResult::command_ok(affected, elapsed_ms);
    }

    let raw_rows = rows_json.map(Vec::as_slice).unwrap_or(&[]);
    let truncated = raw_rows.len() > max_rows;
    let rows: Vec<Vec<CellValue>> = raw_rows
        .iter()
        .take(max_rows)
        .map(|row| {
            row.as_array()
                .map(|cells| cells.iter().map(hrana_cell_to_value).collect())
                .unwrap_or_default()
        })
        .collect();

    QueryResult {
        columns,
        rows,
        rows_affected: None,
        elapsed_ms,
        truncated,
        messages: Vec::new(),
    }
}

#[async_trait]
impl DatabaseDriver for LibSqlDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::LibSql
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn subscribe_server_messages(&self) -> Option<std::sync::mpsc::Receiver<String>> {
        Some(subscribe_live(&self.live_subscribers))
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        self.run_pipeline(&["SELECT 1"]).await.map(|_| ())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let tbl_res = self
            .execute_query(
                "SELECT name, type FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name",
                1000,
            )
            .await?;

        let mut tables = Vec::new();
        for row in tbl_res.rows {
            let name = row.first().map(CellValue::display_text).unwrap_or_default();
            let kind_str = row.get(1).map(CellValue::display_text).unwrap_or_default();
            let kind = if kind_str.eq_ignore_ascii_case("view") {
                TableKind::View
            } else {
                TableKind::Table
            };
            let q = quote_ident(&name);
            let cols_res = self
                .execute_query(&format!("PRAGMA table_info({q})"), 500)
                .await
                .unwrap_or_else(|_| QueryResult::empty(0));
            let columns: Vec<ColumnInfo> = cols_res
                .rows
                .into_iter()
                .map(|r| ColumnInfo {
                    name: r.get(1).map(CellValue::display_text).unwrap_or_default(),
                    data_type: r
                        .get(2)
                        .map(CellValue::display_text)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "ANY".to_string()),
                    nullable: r.get(3).map(CellValue::display_text).as_deref() == Some("0"),
                    is_primary_key: r.get(5).map(CellValue::display_text).as_deref() != Some("0"),
                    default_value: r
                        .get(4)
                        .filter(|v| !matches!(v, CellValue::Null))
                        .map(CellValue::display_text),
                    comment: None,
                })
                .collect();

            let fks_res = self
                .execute_query(&format!("PRAGMA foreign_key_list({q})"), 200)
                .await
                .unwrap_or_else(|_| QueryResult::empty(0));
            let foreign_keys: Vec<ForeignKeyInfo> = fks_res
                .rows
                .into_iter()
                .map(|r| ForeignKeyInfo {
                    target_schema: "main".to_string(),
                    target_table: r.get(2).map(CellValue::display_text).unwrap_or_default(),
                    column: r.get(3).map(CellValue::display_text).unwrap_or_default(),
                    target_column: r.get(4).map(CellValue::display_text).unwrap_or_default(),
                })
                .collect();

            let idxs_res = self
                .execute_query(&format!("PRAGMA index_list({q})"), 200)
                .await
                .unwrap_or_else(|_| QueryResult::empty(0));
            let indexes: Vec<IndexInfo> = idxs_res
                .rows
                .into_iter()
                .map(|r| IndexInfo {
                    name: r.get(1).map(CellValue::display_text).unwrap_or_default(),
                    columns: Vec::new(),
                    is_unique: r.get(2).map(CellValue::display_text).as_deref() != Some("0"),
                    is_primary: r.get(3).map(CellValue::display_text).as_deref() == Some("pk"),
                })
                .collect();

            tables.push(TableInfo {
                schema: "main".to_string(),
                name,
                kind,
                columns,
                foreign_keys,
                indexes,
                triggers: Vec::new(),
                row_estimate: None,
                comment: None,
            });
        }

        Ok(vec![SchemaInfo {
            name: "main".to_string(),
            tables: tables.into(),
            routines: Vec::new().into(),
            sequences: Vec::new().into(),
        }])
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(QueryResult::empty(0));
        }
        if self.read_only {
            let analysis = analyze_sql(trimmed, EngineKind::LibSql);
            if analysis.is_write {
                return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
            }
        }
        let start = Instant::now();
        let results = self.run_pipeline(&[trimmed]).await?;
        let elapsed_ms = start.elapsed().as_millis() as u64;
        let mut qres = results
            .first()
            .map(|r| hrana_result_to_query_result(r, max_rows, elapsed_ms))
            .unwrap_or_else(|| QueryResult::empty(elapsed_ms));
        if let Some(first) = results.first() {
            let affected = first
                .get("affected_row_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let last_id = first
                .get("last_insert_rowid")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let repl = first
                .get("replication_index")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            if qres.columns.is_empty() || affected > 0 || last_id.is_some() || repl.is_some() {
                let mut parts = vec![format!("affected={affected}")];
                if let Some(id) = last_id {
                    parts.push(format!("last_insert_rowid={id}"));
                }
                if let Some(idx) = repl {
                    parts.push(format!("replication_index={idx}"));
                }
                qres.messages.push(emit_live_message(
                    &self.live_subscribers,
                    format!("[LIBSQL] {} · {elapsed_ms} ms", parts.join(" · ")),
                ));
            }
        }
        Ok(qres)
    }

    async fn preview_table(
        &self,
        _schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let sql = format!("SELECT * FROM {} LIMIT {limit}", quote_ident(table));
        self.execute_query(&sql, limit).await
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(
                "Transaction blocked".to_string(),
            ));
        }
        let mut batch: Vec<&str> = Vec::with_capacity(statements.len() + 2);
        batch.push("BEGIN");
        for s in statements {
            batch.push(s.as_str());
        }
        batch.push("COMMIT");
        let results = self.run_pipeline(&batch).await?;
        let affected: u64 = results
            .iter()
            .filter_map(|v| v.get("affected_row_count").and_then(|c| c.as_u64()))
            .sum();
        Ok(affected)
    }
}
