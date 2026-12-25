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
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, ForeignKeyInfo, IndexInfo, QueryResult, SchemaInfo,
    TableInfo, TableKind, quote_ident,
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
    cancel: tokio::sync::watch::Sender<u64>,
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
            cancel: tokio::sync::watch::Sender::new(0),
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

        let mut cancelled = self.cancel.subscribe();
        let resp = tokio::select! {
            biased;
            _ = cancelled.changed() => return Err(DbError::Cancelled),
            r = tokio::time::timeout(crate::CONNECT_TIMEOUT, self.client.request(req)) => {
                r.map_err(|_| DbError::ConnectionFailed(format!(
                    "LibSQL request timed out after {:.1}s",
                    crate::CONNECT_TIMEOUT.as_secs_f64()
                )))?
                .map_err(|e| DbError::ConnectionFailed(format!("LibSQL HTTP error: {e}")))?
            }
        };

        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?
            .to_bytes();
        let body = String::from_utf8_lossy(&bytes).into_owned();
        if status == hyper::StatusCode::UNAUTHORIZED {
            return Err(DbError::AuthenticationFailed(format!(
                "LibSQL HTTP {status}: {}",
                body.trim()
            )));
        }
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

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let cancel = self.cancel.clone();
        Some(CancelHandle::new(move || cancel.send_modify(|n| *n += 1)))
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
                    enum_values: Vec::new(),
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
                check_constraints: Vec::new(),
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
        if self.read_only && !is_read_only_sql(trimmed, EngineKind::LibSql) {
            return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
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

    async fn load_object_ddl(
        &self,
        _schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        let escaped_name = name.replace('\'', "''");
        let escaped_kind = kind.to_ascii_lowercase().replace('\'', "''");
        let sql = format!(
            "SELECT sql FROM sqlite_master WHERE name = '{escaped_name}' AND lower(type) = '{escaped_kind}'"
        );
        let res = self.execute_query(&sql, 1).await?;
        if let Some(ddl) = res
            .rows
            .first()
            .and_then(|r| r.first())
            .filter(|c| !c.is_null())
            .map(|c| c.display_text())
            .filter(|s| !s.trim().is_empty())
        {
            return Ok(format!("{ddl};"));
        }
        Ok(format!(
            "-- No DDL stored in sqlite_master for {kind} {name}"
        ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockHttpResponse, MockHttpServer};
    use opengrip_core::{EnterpriseAuthConfig, EnvironmentTag};
    use uuid::Uuid;

    fn libsql_config(url: &str, token: &str, read_only: bool) -> ConnectionConfig {
        ConnectionConfig {
            id: Uuid::new_v4(),
            name: "LibSQL Test".into(),
            folder: None,
            target: ConnectionTarget::LibSql {
                url: url.into(),
                auth_token: token.into(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only,
            environment: EnvironmentTag::Development,
        }
    }

    fn hrana_ok(result: Value) -> Value {
        json!({ "type": "ok", "response": { "type": "execute", "result": result } })
    }

    #[test]
    fn pure_helpers_handle_errors_batches_cells_and_results() {
        assert_eq!(error_message(&json!({"message": "boom"})), "boom");
        assert_eq!(error_message(&json!({})), "LibSQL error");

        let err_frame = json!({"type": "error", "error": {"message": "syntax bad"}});
        assert!(
            response_result(&err_frame)
                .unwrap_err()
                .to_string()
                .contains("syntax bad")
        );
        let ok_frame = hrana_ok(json!({"affected_row_count": 2}));
        assert!(response_result(&ok_frame).unwrap().is_some());

        // transaction_batch structure: BEGIN, stmt1, stmt2, COMMIT, ROLLBACK
        let batch = transaction_batch(&["INSERT 1".into(), "INSERT 2".into()]);
        let steps = batch["batch"]["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 5);
        assert_eq!(steps[0]["stmt"]["sql"], "BEGIN");
        assert_eq!(steps[1]["stmt"]["sql"], "INSERT 1");
        assert_eq!(steps[1]["condition"]["step"], 0);
        assert_eq!(steps[2]["stmt"]["sql"], "INSERT 2");
        assert_eq!(steps[2]["condition"]["step"], 1);
        assert_eq!(steps[3]["stmt"]["sql"], "COMMIT");
        assert_eq!(steps[3]["condition"]["step"], 2);
        assert_eq!(steps[4]["stmt"]["sql"], "ROLLBACK");
        assert_eq!(steps[4]["condition"]["type"], "not");
        assert_eq!(steps[4]["condition"]["cond"]["step"], 3);

        // transaction_outcome success
        let ok_tx = json!({
            "step_results": [
                {},
                {"affected_row_count": 2},
                {"affected_row_count": 3},
                {},
                null
            ],
            "step_errors": [null, null, null, null, null]
        });
        assert_eq!(transaction_outcome(&ok_tx, 2).unwrap(), 5);

        // transaction_outcome failure on step 2 (ignoring ROLLBACK error)
        let err_tx = json!({
            "step_results": [{}, {"affected_row_count": 1}, null, null, {}],
            "step_errors": [null, null, {"message": "constraint failed"}, null, null]
        });
        assert!(
            transaction_outcome(&err_tx, 2)
                .unwrap_err()
                .to_string()
                .contains("constraint failed")
        );

        // transaction_outcome missing COMMIT result
        let no_commit = json!({
            "step_results": [{}, {}, null, null],
            "step_errors": [null, null, null, null]
        });
        assert!(
            transaction_outcome(&no_commit, 1)
                .unwrap_err()
                .to_string()
                .contains("did not commit")
        );

        // hrana_cell_to_value variants including padded, unpadded, and invalid base64
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "null"})),
            CellValue::Null
        );
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "integer", "value": "42"})),
            CellValue::Int(42)
        );
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "integer", "value": "bad"})),
            CellValue::Null
        );
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "float", "value": 3.25})),
            CellValue::Float(3.25)
        );
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "text", "value": "hello"})),
            CellValue::Text("hello".into())
        );
        // Unpadded base64 for "hi" -> "aGk"
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "blob", "base64": "aGk"})),
            CellValue::Bytes(b"hi".as_slice().into())
        );
        // Padded base64 for "hi" -> "aGk="
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "blob", "base64": "aGk="})),
            CellValue::Bytes(b"hi".as_slice().into())
        );
        // Invalid base64
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "blob", "base64": "!!!not-base64!!!"})),
            CellValue::Null
        );
        // Unknown type
        assert_eq!(
            hrana_cell_to_value(&json!({"type": "weird"})),
            CellValue::Null
        );

        // hrana_result_to_query_result: command_ok when cols empty
        let cmd_res = hrana_result_to_query_result(&json!({"affected_row_count": 7}), 10, 5);
        assert_eq!(cmd_res.rows_affected, Some(7));
        assert!(cmd_res.columns.is_empty());

        // hrana_result_to_query_result: rows + truncation
        let row_res = hrana_result_to_query_result(
            &json!({
                "cols": [{"name": "id", "decltype": "INTEGER"}, {"name": "v"}],
                "rows": [
                    [{"type": "integer", "value": "1"}, {"type": "text", "value": "a"}],
                    [{"type": "integer", "value": "2"}, {"type": "text", "value": "b"}]
                ]
            }),
            1,
            3,
        );
        assert!(row_res.truncated);
        assert_eq!(row_res.rows.len(), 1);
        assert_eq!(row_res.columns[1].type_name, "TEXT");
    }

    #[test]
    fn connect_rewrites_libsql_scheme_trims_slash_and_checks_target() {
        assert!(matches!(
            LibSqlDriver::connect(&ConnectionConfig::demo_sqlite()),
            Err(DbError::InvalidConfig(_))
        ));

        let drv = LibSqlDriver::connect(&libsql_config("libsql://db-org.turso.io///", "tok", true))
            .unwrap();
        assert_eq!(drv.endpoint, "https://db-org.turso.io/v2/pipeline");
        assert_eq!(drv.engine(), EngineKind::LibSql);
        assert_eq!(drv.label(), "LibSQL Test");
        assert!(drv.is_read_only());
    }

    #[tokio::test]
    async fn test_connection_auth_pipeline_close_and_http_errors() {
        let server = MockHttpServer::with_responses(vec![
            MockHttpResponse::json(
                200,
                json!({
                    "results": [
                        hrana_ok(json!({"cols": [{"name": "1"}], "rows": [[{"type": "integer", "value": "1"}]]})),
                        {"type": "ok", "response": {"type": "close"}}
                    ]
                })
                .to_string(),
            ),
            MockHttpResponse::text(401, "unauthorized"),
            MockHttpResponse::text(200, "{broken json"),
        ])
        .await;

        let drv =
            LibSqlDriver::connect(&libsql_config(&server.base_url(), "my-jwt", false)).unwrap();
        drv.test_connection().await.unwrap();

        let err401 = drv.test_connection().await.unwrap_err();
        assert!(err401.to_string().contains("401"));
        let err_json = drv.test_connection().await.unwrap_err();
        assert!(
            err_json
                .to_string()
                .contains("Invalid LibSQL response JSON")
        );

        let reqs = server.requests();
        assert_eq!(reqs[0].path, "/v2/pipeline");
        assert_eq!(
            reqs[0].headers.get("authorization").map(String::as_str),
            Some("Bearer my-jwt")
        );
        let body0: Value = serde_json::from_str(&reqs[0].body).unwrap();
        let frames = body0["requests"].as_array().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "execute");
        assert_eq!(frames[1]["type"], "close");
    }

    #[tokio::test]
    async fn load_schema_inspects_tables_views_pragmas_fks_and_indexes() {
        let server = MockHttpServer::with_responses(vec![
            // sqlite_master
            MockHttpResponse::json(
                200,
                json!({
                    "results": [hrana_ok(json!({
                        "cols": [{"name": "name"}, {"name": "type"}],
                        "rows": [
                            [{"type": "text", "value": "orders"}, {"type": "text", "value": "table"}],
                            [{"type": "text", "value": "active_orders"}, {"type": "text", "value": "view"}]
                        ]
                    }))]
                })
                .to_string(),
            ),
            // PRAGMA table_info("orders")
            MockHttpResponse::json(
                200,
                json!({
                    "results": [hrana_ok(json!({
                        "cols": [{"name": "cid"}, {"name": "name"}, {"name": "type"}, {"name": "notnull"}, {"name": "dflt_value"}, {"name": "pk"}],
                        "rows": [
                            [
                                {"type": "integer", "value": "0"},
                                {"type": "text", "value": "id"},
                                {"type": "text", "value": "INTEGER"},
                                {"type": "integer", "value": "1"},
                                {"type": "null"},
                                {"type": "integer", "value": "1"}
                            ],
                            [
                                {"type": "integer", "value": "1"},
                                {"type": "text", "value": "user_id"},
                                {"type": "text", "value": ""},
                                {"type": "integer", "value": "0"},
                                {"type": "text", "value": "0"},
                                {"type": "integer", "value": "0"}
                            ]
                        ]
                    }))]
                })
                .to_string(),
            ),
            // PRAGMA foreign_key_list("orders")
            MockHttpResponse::json(
                200,
                json!({
                    "results": [hrana_ok(json!({
                        "cols": [{"name": "id"}, {"name": "seq"}, {"name": "table"}, {"name": "from"}, {"name": "to"}],
                        "rows": [[
                            {"type": "integer", "value": "0"},
                            {"type": "integer", "value": "0"},
                            {"type": "text", "value": "users"},
                            {"type": "text", "value": "user_id"},
                            {"type": "text", "value": "id"}
                        ]]
                    }))]
                })
                .to_string(),
            ),
            // PRAGMA index_list("orders")
            MockHttpResponse::json(
                200,
                json!({
                    "results": [hrana_ok(json!({
                        "cols": [{"name": "seq"}, {"name": "name"}, {"name": "unique"}, {"name": "origin"}],
                        "rows": [[
                            {"type": "integer", "value": "0"},
                            {"type": "text", "value": "idx_orders_user"},
                            {"type": "integer", "value": "1"},
                            {"type": "text", "value": "pk"}
                        ]]
                    }))]
                })
                .to_string(),
            ),
            // PRAGMA table_info/fk/index for active_orders view
            MockHttpResponse::json(200, json!({"results": [hrana_ok(json!({"cols": [], "rows": []}))]}).to_string()),
            MockHttpResponse::json(200, json!({"results": [hrana_ok(json!({"cols": [], "rows": []}))]}).to_string()),
            MockHttpResponse::json(200, json!({"results": [hrana_ok(json!({"cols": [], "rows": []}))]}).to_string()),
        ])
        .await;

        let drv = LibSqlDriver::connect(&libsql_config(&server.base_url(), "", false)).unwrap();
        let schemas = drv.load_schema().await.unwrap();
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0].tables.len(), 2);
        let orders = &schemas[0].tables[0];
        assert_eq!(orders.kind, TableKind::Table);
        assert_eq!(orders.columns.len(), 2);
        assert!(orders.columns[0].is_primary_key);
        assert!(!orders.columns[0].nullable);
        assert_eq!(orders.columns[1].data_type, "ANY");
        assert!(orders.columns[1].nullable);
        assert_eq!(orders.columns[1].default_value.as_deref(), Some("0"));
        assert_eq!(orders.foreign_keys.len(), 1);
        assert_eq!(orders.foreign_keys[0].target_table, "users");
        assert_eq!(orders.indexes.len(), 1);
        assert!(orders.indexes[0].is_unique);
        assert!(orders.indexes[0].is_primary);
        assert_eq!(schemas[0].tables[1].kind, TableKind::View);
    }

    #[tokio::test]
    async fn execute_query_preview_and_atomic_transaction_end_to_end() {
        let server = MockHttpServer::with_responses(vec![
            // INSERT live message
            MockHttpResponse::json(
                200,
                json!({
                    "results": [hrana_ok(json!({
                        "cols": [],
                        "rows": [],
                        "affected_row_count": 1,
                        "last_insert_rowid": "99",
                        "replication_index": "1001"
                    }))]
                })
                .to_string(),
            ),
            // preview_table
            MockHttpResponse::json(
                200,
                json!({
                    "results": [hrana_ok(json!({
                        "cols": [{"name": "id", "decltype": "INTEGER"}],
                        "rows": [[{"type": "integer", "value": "1"}]]
                    }))]
                })
                .to_string(),
            ),
            // execute_transaction success
            MockHttpResponse::json(
                200,
                json!({
                    "results": [{
                        "type": "ok",
                        "response": {
                            "type": "batch",
                            "result": {
                                "step_results": [{}, {"affected_row_count": 2}, {"affected_row_count": 1}, {}, null],
                                "step_errors": [null, null, null, null, null]
                            }
                        }
                    }]
                })
                .to_string(),
            ),
            // execute_transaction failure (rollback)
            MockHttpResponse::json(
                200,
                json!({
                    "results": [{
                        "type": "ok",
                        "response": {
                            "type": "batch",
                            "result": {
                                "step_results": [{}, {"affected_row_count": 1}, null, null, {}],
                                "step_errors": [null, null, {"message": "UNIQUE constraint failed"}, null, null]
                            }
                        }
                    }]
                })
                .to_string(),
            ),
        ])
        .await;

        let ro = LibSqlDriver::connect(&libsql_config(&server.base_url(), "", true)).unwrap();
        assert!(matches!(
            ro.execute_query("DELETE FROM t", 10).await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert!(matches!(
            ro.execute_transaction(&["DELETE FROM t".into()]).await,
            Err(DbError::ReadOnlyViolation(_))
        ));

        let drv = LibSqlDriver::connect(&libsql_config(&server.base_url(), "", false)).unwrap();
        let rx = drv.subscribe_server_messages().unwrap();

        assert!(drv.execute_query("   ", 10).await.unwrap().rows.is_empty());
        assert_eq!(drv.execute_transaction(&[]).await.unwrap(), 0);

        let ins = drv
            .execute_query("INSERT INTO t VALUES (1)", 10)
            .await
            .unwrap();
        assert_eq!(ins.rows_affected, Some(1));
        assert_eq!(ins.messages.len(), 1);
        assert!(ins.messages[0].contains("affected=1"));
        assert!(ins.messages[0].contains("last_insert_rowid=99"));
        assert!(ins.messages[0].contains("replication_index=1001"));
        assert_eq!(rx.try_recv().unwrap(), ins.messages[0]);

        let prev = drv.preview_table("main", "orders", 5).await.unwrap();
        assert_eq!(prev.rows.len(), 1);

        let affected = drv
            .execute_transaction(&["UPDATE t SET x=1".into(), "UPDATE t SET x=2".into()])
            .await
            .unwrap();
        assert_eq!(affected, 3);

        let tx_err = drv
            .execute_transaction(&["INSERT 1".into(), "INSERT dup".into()])
            .await
            .unwrap_err();
        assert!(tx_err.to_string().contains("UNIQUE constraint failed"));
    }

    #[tokio::test]
    async fn cancel_handle_aborts_stalled_libsql_request() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stall = tokio::spawn(async move {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            drop(sock);
        });
        let url = format!("http://127.0.0.1:{port}");
        let drv = Arc::new(LibSqlDriver::connect(&libsql_config(&url, "", false)).unwrap());
        let cancel = drv.cancel_handle().expect("libsql cancel handle");
        let drv2 = Arc::clone(&drv);
        let q = tokio::spawn(async move { drv2.execute_query("SELECT 1", 10).await });
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        cancel.cancel();
        let res = tokio::time::timeout(std::time::Duration::from_secs(2), q)
            .await
            .expect("query must cancel promptly")
            .unwrap();
        assert!(matches!(res, Err(DbError::Cancelled)), "got: {res:?}");
        stall.abort();
    }
}
