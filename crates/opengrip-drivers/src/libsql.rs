use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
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
use opengrip_sql::is_read_only_sql;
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
        let requests = stmts
            .iter()
            .map(|sql| json!({ "type": "execute", "stmt": { "sql": *sql } }))
            .collect();
        let results = self.send(requests).await?;
        let mut out = Vec::new();
        for res in results.into_iter().take(stmts.len()) {
            if let Some(exec_res) = response_result(&res)? {
                out.push(exec_res.clone());
            }
        }
        Ok(out)
    }

    /// Sends stream requests, then closes the stream. Returns one result per request.
    async fn send(&self, mut requests: Vec<Value>) -> Result<Vec<Value>, DbError> {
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
        Ok(parsed
            .get("results")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default())
    }
}

fn error_message(error: &Value) -> String {
    error
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("LibSQL error")
        .to_string()
}

/// The `result` of one stream request, or its error.
fn response_result(res: &Value) -> Result<Option<&Value>, DbError> {
    if res.get("type").and_then(|v| v.as_str()) == Some("error") {
        let error = res.get("error").unwrap_or(&Value::Null);
        return Err(DbError::QueryFailed(error_message(error)));
    }
    Ok(res.get("response").and_then(|r| r.get("result")))
}

/// A batch that applies all `statements` or none. A pipeline would not do: the server runs every
/// request in it even after one fails, so `COMMIT` would keep the statements that had worked.
fn transaction_batch(statements: &[String]) -> Value {
    let after = |step: usize| json!({ "type": "ok", "step": step });
    let mut steps = vec![json!({ "stmt": { "sql": "BEGIN" } })];
    for sql in statements {
        let previous = steps.len() - 1;
        steps.push(json!({ "condition": after(previous), "stmt": { "sql": sql } }));
    }
    let last = steps.len() - 1;
    steps.push(json!({ "condition": after(last), "stmt": { "sql": "COMMIT" } }));
    let commit = steps.len() - 1;
    steps.push(json!({
        "condition": { "type": "not", "cond": after(commit) },
        "stmt": { "sql": "ROLLBACK" }
    }));
    json!({ "type": "batch", "batch": { "steps": steps } })
}

/// Rows affected by the transaction, or the first error of its steps (not of the `ROLLBACK`).
fn transaction_outcome(result: &Value, statements: usize) -> Result<u64, DbError> {
    let steps = |key: &str| {
        result
            .get(key)
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    // `BEGIN`, the statements, `COMMIT`.
    if let Some(error) = steps("step_errors")
        .iter()
        .take(statements + 2)
        .find(|e| !e.is_null())
    {
        return Err(DbError::QueryFailed(error_message(error)));
    }
    let results = steps("step_results");
    if results.get(statements + 1).is_none_or(Value::is_null) {
        return Err(DbError::QueryFailed(
            "LibSQL did not commit the transaction".into(),
        ));
    }
    Ok(results
        .iter()
        .skip(1)
        .take(statements)
        .filter_map(|v| v.get("affected_row_count").and_then(Value::as_u64))
        .sum())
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
        // Unpadded base64.
        "blob" => val
            .get("base64")
            .and_then(|v| v.as_str())
            .and_then(|s| STANDARD_NO_PAD.decode(s.trim_end_matches('=')).ok())
            .map(|bytes| CellValue::Bytes(bytes.into()))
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
            if !is_read_only_sql(trimmed, EngineKind::LibSql) {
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
        if statements.is_empty() {
            return Ok(0);
        }
        let results = self.send(vec![transaction_batch(statements)]).await?;
        let result = match results.first() {
            Some(first) => response_result(first)?,
            None => None,
        };
        transaction_outcome(result.unwrap_or(&Value::Null), statements.len())
    }
}
