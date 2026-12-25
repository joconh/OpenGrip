use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use base64::Engine as _;
use http_body_util::{BodyExt as _, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use opengrip_core::{
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, QueryResult, SchemaInfo, SessionInfo, TableInfo,
    TableKind, quote_ident_for,
};
use opengrip_sql::is_read_only_sql;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;

type HttpClient = Client<
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
    Full<Bytes>,
>;

pub struct ClickHouseDriver {
    label: String,
    read_only: bool,
    endpoint: String,
    database: RwLock<String>,
    user: String,
    password: String,
    client: HttpClient,
    active_query_id: Arc<RwLock<Option<String>>>,
    cancel: tokio::sync::watch::Sender<u64>,
    rt_handle: Option<tokio::runtime::Handle>,
    live_subscribers: LiveMessageSubscribers,
}

#[derive(Deserialize)]
struct ChStats {
    elapsed: Option<f64>,
    rows_read: Option<u64>,
    bytes_read: Option<u64>,
}

#[derive(Deserialize)]
struct ChMeta {
    name: String,
    #[serde(rename = "type")]
    col_type: String,
}

#[derive(Deserialize)]
struct ChJsonCompact {
    meta: Vec<ChMeta>,
    data: Vec<Vec<serde_json::Value>>,
    #[serde(default)]
    statistics: Option<ChStats>,
}

impl ClickHouseDriver {
    pub fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (url, database, user, password) = match &config.target {
            ConnectionTarget::ClickHouse {
                url,
                database,
                user,
                password,
            } => (url, database, user, password),
            _ => {
                return Err(DbError::InvalidConfig(
                    "Expected ClickHouse connection config".to_string(),
                ));
            }
        };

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
            endpoint: url.trim_end_matches('/').to_string(),
            database: RwLock::new(database.clone()),
            user: user.clone(),
            password: password.clone(),
            client,
            active_query_id: Arc::new(RwLock::new(None)),
            cancel: tokio::sync::watch::Sender::new(0),
            rt_handle: tokio::runtime::Handle::try_current().ok(),
            live_subscribers: new_live_subscribers(),
        })
    }

    fn current_database(&self) -> String {
        self.database
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "default".to_string())
    }

    fn build_query_uri(&self, max_result_rows: Option<usize>) -> String {
        // `readonly=1` makes the server refuse writes too.
        let read_only = if self.read_only { "&readonly=1" } else { "" };
        let limit_params = match max_result_rows {
            Some(limit) => format!(
                "&max_result_rows={}&result_overflow_mode=break",
                limit.max(1)
            ),
            None => String::new(),
        };
        format!(
            "{}/?database={}{read_only}{limit_params}",
            self.endpoint,
            self.current_database()
        )
    }

    async fn send_sql(&self, sql: &str) -> Result<String, DbError> {
        self.send_sql_with_row_limit(sql, None).await
    }

    async fn send_sql_with_row_limit(
        &self,
        sql: &str,
        max_result_rows: Option<usize>,
    ) -> Result<String, DbError> {
        let query_id = uuid::Uuid::new_v4().to_string();
        if let Ok(mut g) = self.active_query_id.write() {
            *g = Some(query_id.clone());
        }
        let uri = format!(
            "{}&query_id={query_id}",
            self.build_query_uri(max_result_rows)
        );
        let mut req_builder = Request::builder()
            .method(Method::POST)
            .uri(&uri)
            .header("Content-Type", "text/plain; charset=utf-8");

        if !self.user.is_empty() {
            let token = base64::engine::general_purpose::STANDARD
                .encode(format!("{}:{}", self.user, self.password));
            req_builder = req_builder.header("Authorization", format!("Basic {token}"));
        }

        let req = req_builder
            .body(Full::new(Bytes::from(sql.to_string())))
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut cancelled = self.cancel.subscribe();
        let resp = tokio::select! {
            biased;
            _ = cancelled.changed() => {
                if let Ok(mut g) = self.active_query_id.write() {
                    *g = None;
                }
                return Err(DbError::Cancelled);
            }
            r = tokio::time::timeout(crate::CONNECT_TIMEOUT, self.client.request(req)) => {
                r.map_err(|_| DbError::ConnectionFailed(format!(
                    "ClickHouse request timed out after {:.1}s",
                    crate::CONNECT_TIMEOUT.as_secs_f64()
                )))?
                .map_err(|e| DbError::ConnectionFailed(format!("ClickHouse HTTP error: {e}")))?
            }
        };
        if let Ok(mut g) = self.active_query_id.write() {
            *g = None;
        }

        let status = resp.status();
        let ch_query_id = resp
            .headers()
            .get("x-clickhouse-query-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let ch_summary = resp
            .headers()
            .get("x-clickhouse-summary")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let body_bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?
            .to_bytes();
        let body = String::from_utf8_lossy(&body_bytes).into_owned();

        if status == hyper::StatusCode::UNAUTHORIZED {
            return Err(DbError::AuthenticationFailed(format!(
                "ClickHouse ({status}): {}",
                body.trim()
            )));
        }
        if !status.is_success() {
            return Err(DbError::QueryFailed(format!(
                "ClickHouse ({status}): {}",
                body.trim()
            )));
        }

        if let Some(qid) = ch_query_id {
            let summary_part = ch_summary
                .as_deref()
                .map(|s| format!(" · summary={s}"))
                .unwrap_or_default();
            emit_live_message(
                &self.live_subscribers,
                format!("[CLICKHOUSE] query_id={qid}{summary_part}"),
            );
        }

        Ok(body)
    }

    async fn query_json_compact(&self, sql: &str) -> Result<ChJsonCompact, DbError> {
        self.query_json_compact_limited(sql, None).await
    }

    async fn query_json_compact_limited(
        &self,
        sql: &str,
        max_result_rows: Option<usize>,
    ) -> Result<ChJsonCompact, DbError> {
        let clean = sql.trim().trim_end_matches(';');
        // On its own line, so a trailing `--` comment cannot swallow it.
        let with_format = if clean.to_uppercase().contains(" FORMAT ") {
            clean.to_string()
        } else {
            format!("{clean}\nFORMAT JSONCompact")
        };
        let body = self
            .send_sql_with_row_limit(&with_format, max_result_rows)
            .await?;
        serde_json::from_str(&body)
            .map_err(|e| DbError::QueryFailed(format!("Failed to parse ClickHouse JSON: {e}")))
    }
}

#[async_trait]
impl DatabaseDriver for ClickHouseDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::ClickHouse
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
        let active_query_id = Arc::clone(&self.active_query_id);
        let client = self.client.clone();
        let endpoint = self.endpoint.clone();
        let user = self.user.clone();
        let password = self.password.clone();
        let rt_handle = self.rt_handle.clone();
        Some(CancelHandle::new(move || {
            cancel.send_modify(|n| *n += 1);
            let qid = active_query_id.read().ok().and_then(|g| g.clone());
            if let (Some(qid), Some(rt)) = (qid, rt_handle.clone()) {
                let client = client.clone();
                let endpoint = endpoint.clone();
                let user = user.clone();
                let password = password.clone();
                rt.spawn(async move {
                    let kill_sql = format!(
                        "KILL QUERY WHERE query_id = '{}' SYNC",
                        qid.replace('\'', "''")
                    );
                    let mut req_b = Request::builder()
                        .method(Method::POST)
                        .uri(format!("{endpoint}/"))
                        .header("Content-Type", "text/plain; charset=utf-8");
                    if !user.is_empty() {
                        let token = base64::engine::general_purpose::STANDARD
                            .encode(format!("{user}:{password}"));
                        req_b = req_b.header("Authorization", format!("Basic {token}"));
                    }
                    if let Ok(req) = req_b.body(Full::new(Bytes::from(kill_sql))) {
                        let _ = tokio::time::timeout(
                            std::time::Duration::from_secs(5),
                            client.request(req),
                        )
                        .await;
                    }
                });
            }
        }))
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        self.send_sql("SELECT 1").await.map(|_| ())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let db = self.current_database().replace('\'', "''");
        let tbl_res = self
            .query_json_compact(&format!(
                "SELECT database, name, engine, total_rows, comment
                 FROM system.tables
                 WHERE database = '{db}'
                 ORDER BY database, name"
            ))
            .await?;

        let col_res = self
            .query_json_compact(&format!(
                "SELECT database, table, name, type, is_in_primary_key, default_expression, comment
                 FROM system.columns
                 WHERE database = '{db}'
                 ORDER BY database, table, position"
            ))
            .await?;

        let mut cols_by_table: BTreeMap<(String, String), Vec<ColumnInfo>> = BTreeMap::new();
        for row in col_res.data {
            if row.len() < 6 {
                continue;
            }
            let schema = json_as_string(&row[0]);
            let table = json_as_string(&row[1]);
            let name = json_as_string(&row[2]);
            let data_type = json_as_string(&row[3]);
            let is_pk = row[4].as_u64().unwrap_or(0) > 0;
            let def_str = json_as_string(&row[5]);
            let col_comment = row.get(6).map(json_as_string).unwrap_or_default();
            let nullable = data_type.starts_with("Nullable(");
            cols_by_table
                .entry((schema, table))
                .or_default()
                .push(ColumnInfo {
                    name,
                    data_type,
                    nullable,
                    is_primary_key: is_pk,
                    default_value: (!def_str.is_empty()).then_some(def_str),
                    comment: (!col_comment.trim().is_empty()).then_some(col_comment),
                    enum_values: Vec::new(),
                });
        }

        let mut schemas: BTreeMap<String, Vec<TableInfo>> = BTreeMap::new();
        for row in tbl_res.data {
            if row.len() < 4 {
                continue;
            }
            let schema = json_as_string(&row[0]);
            let name = json_as_string(&row[1]);
            let engine = json_as_string(&row[2]);
            let tbl_comment = row.get(4).map(json_as_string).unwrap_or_default();
            let row_estimate = row[3]
                .as_i64()
                .or_else(|| row[3].as_str().and_then(|s| s.parse().ok()));
            let kind = if engine.contains("MaterializedView") {
                TableKind::MaterializedView
            } else if engine.contains("View") {
                TableKind::View
            } else {
                TableKind::Table
            };
            let columns = cols_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            schemas.entry(schema.clone()).or_default().push(TableInfo {
                schema,
                name,
                kind,
                columns,
                foreign_keys: Vec::new(),
                indexes: Vec::new(),
                triggers: Vec::new(),
                row_estimate,
                comment: (!tbl_comment.trim().is_empty()).then_some(tbl_comment),
                check_constraints: Vec::new(),
            });
        }

        Ok(schemas
            .into_iter()
            .map(|(name, tables)| SchemaInfo {
                name,
                tables: tables.into(),
                routines: Vec::new().into(),
                sequences: Vec::new().into(),
            })
            .collect())
    }

    async fn set_active_schema(&self, schema: &str) -> Result<(), DbError> {
        let trimmed = schema.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        if let Ok(mut guard) = self.database.write() {
            *guard = trimmed.to_string();
        }
        Ok(())
    }

    async fn load_object_ddl(
        &self,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        let db = if schema.trim().is_empty() {
            self.database
                .read()
                .map(|g| g.clone())
                .unwrap_or_else(|_| "default".to_string())
        } else {
            schema.trim().to_string()
        };
        let qobj = format!(
            "{}.{}",
            opengrip_core::quote_ident_for(&db, EngineKind::ClickHouse),
            opengrip_core::quote_ident_for(name, EngineKind::ClickHouse)
        );
        let res = self
            .execute_query(&format!("SHOW CREATE TABLE {qobj}"), 1)
            .await?;
        if let Some(ddl) = res
            .rows
            .first()
            .and_then(|r| r.first())
            .map(|c| c.display_text())
            .filter(|s| !s.trim().is_empty())
        {
            return Ok(format!("{ddl};"));
        }
        Ok(format!("-- DDL unavailable for {kind} {db}.{name}"))
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(QueryResult::empty(0));
        }

        if self.read_only && !is_read_only_sql(trimmed, EngineKind::ClickHouse) {
            return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
        }

        let start = Instant::now();
        if !returns_rows(trimmed) {
            self.send_sql(trimmed).await?;
            return Ok(QueryResult::command_ok(
                0,
                start.elapsed().as_millis() as u64,
            ));
        }

        // Request one extra row server-side so ClickHouse bounds response memory while
        // still letting us detect whether more rows existed beyond `max_rows`.
        let parsed = self
            .query_json_compact_limited(trimmed, Some(max_rows.saturating_add(1)))
            .await?;
        let columns: Vec<ColumnMeta> = parsed
            .meta
            .into_iter()
            .map(|m| ColumnMeta {
                name: m.name,
                type_name: m.col_type,
                nullable: None,
            })
            .collect();

        let truncated = parsed.data.len() > max_rows;
        let rows: Vec<Vec<CellValue>> = parsed
            .data
            .into_iter()
            .take(max_rows)
            .map(|row| row.into_iter().map(decode_json_cell).collect())
            .collect();

        let mut messages = Vec::new();
        if let Some(st) = parsed.statistics {
            messages.push(emit_live_message(
                &self.live_subscribers,
                format!(
                    "[CLICKHOUSE] rows_read={} · bytes_read={} · elapsed={:.3}s",
                    st.rows_read.unwrap_or(0),
                    st.bytes_read.unwrap_or(0),
                    st.elapsed.unwrap_or(0.0),
                ),
            ));
        }

        Ok(QueryResult {
            columns,
            rows,
            rows_affected: None,
            elapsed_ms: start.elapsed().as_millis() as u64,
            truncated,
            messages,
        })
    }

    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let qname = if schema.is_empty() {
            quote_ident_for(table, EngineKind::ClickHouse)
        } else {
            format!(
                "{}.{}",
                quote_ident_for(schema, EngineKind::ClickHouse),
                quote_ident_for(table, EngineKind::ClickHouse)
            )
        };
        let sql = format!("SELECT * FROM {qname} LIMIT {limit}");
        self.execute_query(&sql, limit).await
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only && !statements.is_empty() {
            return Err(DbError::ReadOnlyViolation(statements[0].clone()));
        }
        for sql in statements {
            self.send_sql(sql).await?;
        }
        Ok(statements.len() as u64)
    }

    async fn load_sessions(&self) -> Result<Vec<SessionInfo>, DbError> {
        let sql = "SELECT query_id, user, current_database, \
                   if(is_cancelled, 'cancelled', 'running') AS state, \
                   concat(toString(round(elapsed, 1)), 's') AS duration, \
                   substring(query, 1, 240) AS query \
                   FROM system.processes \
                   ORDER BY elapsed DESC LIMIT 100 FORMAT JSONCompact";
        let resp: ChJsonCompact = serde_json::from_str(&self.send_sql(sql).await?)
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(resp
            .data
            .into_iter()
            .map(|r| SessionInfo {
                pid: r.first().map(json_as_string).unwrap_or_default(),
                user: r.get(1).map(json_as_string).unwrap_or_default(),
                database: r.get(2).map(json_as_string).unwrap_or_default(),
                state: r.get(3).map(json_as_string).unwrap_or_default(),
                duration: r.get(4).map(json_as_string).unwrap_or_default(),
                query: r.get(5).map(json_as_string).unwrap_or_default(),
            })
            .collect())
    }

    async fn kill_session(&self, pid: &str) -> Result<(), DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(format!("KILL QUERY {pid}")));
        }
        let escaped = pid.replace('\'', "''");
        let sql = format!("KILL QUERY WHERE query_id = '{escaped}' SYNC");
        self.send_sql(&sql).await?;
        Ok(())
    }
}

/// Whether the statement answers with rows, judged by its first word after any comments.
fn returns_rows(sql: &str) -> bool {
    let mut rest = sql;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '(');
        rest = if let Some(comment) = rest.strip_prefix("--") {
            comment.split_once('\n').map_or("", |(_, after)| after)
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.split_once("*/").map_or("", |(_, after)| after)
        } else {
            break;
        };
    }
    let word: String = rest
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_uppercase();
    matches!(
        word.as_str(),
        "SELECT" | "WITH" | "SHOW" | "DESCRIBE" | "DESC" | "EXPLAIN" | "EXISTS"
    )
}

fn json_as_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn decode_json_cell(val: serde_json::Value) -> CellValue {
    match val {
        serde_json::Value::Null => CellValue::Null,
        serde_json::Value::Bool(b) => CellValue::Bool(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                CellValue::Int(i)
            } else if let Some(f) = n.as_f64() {
                CellValue::Float(f)
            } else {
                CellValue::Decimal(Arc::from(n.to_string()))
            }
        }
        serde_json::Value::String(s) => CellValue::Text(Arc::from(s)),
        other => CellValue::Json(Arc::from(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockHttpResponse, MockHttpServer};
    use opengrip_core::{EnterpriseAuthConfig, EnvironmentTag};
    use serde_json::json;
    use uuid::Uuid;

    fn ch_config(
        url: &str,
        database: &str,
        user: &str,
        password: &str,
        read_only: bool,
    ) -> ConnectionConfig {
        ConnectionConfig {
            id: Uuid::new_v4(),
            name: "CH Test".into(),
            folder: None,
            target: ConnectionTarget::ClickHouse {
                url: url.into(),
                database: database.into(),
                user: user.into(),
                password: password.into(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only,
            environment: EnvironmentTag::Development,
        }
    }

    #[test]
    fn pure_helpers_decode_and_classify_sql() {
        assert!(returns_rows("SELECT 1"));
        assert!(returns_rows(
            "  -- comment\n  /* block */ (WITH cte AS (SELECT 1) SELECT * FROM cte)"
        ));
        assert!(returns_rows("SHOW TABLES"));
        assert!(returns_rows("DESCRIBE t"));
        assert!(returns_rows("DESC t"));
        assert!(returns_rows("EXPLAIN SELECT 1"));
        assert!(returns_rows("EXISTS TABLE t"));
        assert!(!returns_rows("INSERT INTO t VALUES (1)"));
        assert!(!returns_rows("CREATE TABLE t (id Int32) ENGINE = Memory"));
        assert!(!returns_rows("-- only a comment"));

        assert_eq!(json_as_string(&json!("abc")), "abc");
        assert_eq!(json_as_string(&json!(null)), "");
        assert_eq!(json_as_string(&json!(42)), "42");

        assert_eq!(decode_json_cell(json!(null)), CellValue::Null);
        assert_eq!(decode_json_cell(json!(true)), CellValue::Bool(true));
        assert_eq!(decode_json_cell(json!(-9)), CellValue::Int(-9));
        assert_eq!(decode_json_cell(json!(2.5)), CellValue::Float(2.5));
        assert_eq!(decode_json_cell(json!("hi")), CellValue::Text("hi".into()));
        assert_eq!(
            decode_json_cell(json!([1, 2])),
            CellValue::Json("[1,2]".into())
        );
    }

    #[test]
    fn connect_validates_target_and_trims_trailing_slash() {
        assert!(matches!(
            ClickHouseDriver::connect(&ConnectionConfig::demo_sqlite()),
            Err(DbError::InvalidConfig(_))
        ));

        let drv = ClickHouseDriver::connect(&ch_config(
            "http://127.0.0.1:8123///",
            "analytics",
            "default",
            "pw",
            true,
        ))
        .unwrap();
        assert_eq!(drv.engine(), EngineKind::ClickHouse);
        assert_eq!(drv.label(), "CH Test");
        assert!(drv.is_read_only());
        assert_eq!(drv.endpoint, "http://127.0.0.1:8123");
    }

    #[tokio::test]
    async fn send_sql_auth_readonly_headers_live_messages_and_errors() {
        let server = MockHttpServer::with_responses(vec![
            MockHttpResponse::text(200, "1\n")
                .with_header("x-clickhouse-query-id", "qid-123")
                .with_header("x-clickhouse-summary", r#"{"read_rows":"1"}"#),
            MockHttpResponse::text(403, "Code: 164. Read-only mode"),
            MockHttpResponse::text(200, "not-valid-json"),
        ])
        .await;

        let drv = ClickHouseDriver::connect(&ch_config(
            &format!("{}/", server.base_url()),
            "mydb",
            "alice",
            "s3cr3t",
            true,
        ))
        .unwrap();
        let rx = drv.subscribe_server_messages().unwrap();

        drv.test_connection().await.unwrap();
        let live_msg = rx.try_recv().unwrap();
        assert!(live_msg.contains("query_id=qid-123"));
        assert!(live_msg.contains("summary="));

        // Non-2xx error
        let err = drv.test_connection().await.unwrap_err();
        assert!(err.to_string().contains("403"));
        assert!(err.to_string().contains("Read-only mode"));

        // Invalid JSON compact error
        let bad = drv.execute_query("SELECT 1", 10).await.unwrap_err();
        assert!(bad.to_string().contains("Failed to parse ClickHouse JSON"));

        let reqs = server.requests();
        assert_eq!(reqs.len(), 3);
        assert!(
            reqs[0]
                .path
                .starts_with("/?database=mydb&readonly=1&query_id="),
            "unexpected path: {}",
            reqs[0].path
        );
        let expected_auth = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("alice:s3cr3t")
        );
        assert_eq!(
            reqs[0].headers.get("authorization").map(String::as_str),
            Some(expected_auth.as_str())
        );
        assert!(
            reqs[2].path.starts_with(
                "/?database=mydb&readonly=1&max_result_rows=11&result_overflow_mode=break&query_id="
            ),
            "unexpected path: {}",
            reqs[2].path
        );
        assert!(reqs[2].body.ends_with("\nFORMAT JSONCompact"));
    }

    #[tokio::test]
    async fn load_schema_and_set_active_schema() {
        let server = MockHttpServer::with_responses(vec![
            // system.tables
            MockHttpResponse::json(
                200,
                json!({
                    "meta": [
                        {"name": "database", "type": "String"},
                        {"name": "name", "type": "String"},
                        {"name": "engine", "type": "String"},
                        {"name": "total_rows", "type": "Nullable(UInt64)"},
                        {"name": "comment", "type": "String"}
                    ],
                    "data": [
                        ["prod", "events", "MergeTree", "1200", "event log"],
                        ["prod", "v_events", "View", null, ""],
                        ["prod", "mv_events", "MaterializedView", 50, "mv note"],
                        ["short"]
                    ]
                })
                .to_string(),
            ),
            // system.columns
            MockHttpResponse::json(
                200,
                json!({
                    "meta": [
                        {"name": "database", "type": "String"},
                        {"name": "table", "type": "String"},
                        {"name": "name", "type": "String"},
                        {"name": "type", "type": "String"},
                        {"name": "is_in_primary_key", "type": "UInt8"},
                        {"name": "default_expression", "type": "String"},
                        {"name": "comment", "type": "String"}
                    ],
                    "data": [
                        ["prod", "events", "id", "UInt64", 1, "", "primary"],
                        ["prod", "events", "tag", "Nullable(String)", 0, "'none'", ""],
                        ["short"]
                    ]
                })
                .to_string(),
            ),
        ])
        .await;

        let drv =
            ClickHouseDriver::connect(&ch_config(&server.base_url(), "default", "", "", false))
                .unwrap();
        // Empty schema is a no-op
        drv.set_active_schema("   ").await.unwrap();
        assert_eq!(drv.current_database(), "default");
        drv.set_active_schema("prod").await.unwrap();
        assert_eq!(drv.current_database(), "prod");

        let schemas = drv.load_schema().await.unwrap();
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0].name, "prod");
        assert_eq!(schemas[0].tables.len(), 3);

        let events = &schemas[0].tables[0];
        assert_eq!(events.kind, TableKind::Table);
        assert_eq!(events.row_estimate, Some(1200));
        assert_eq!(events.comment.as_deref(), Some("event log"));
        assert_eq!(events.columns.len(), 2);
        assert!(events.columns[0].is_primary_key);
        assert!(!events.columns[0].nullable);
        assert_eq!(events.columns[0].comment.as_deref(), Some("primary"));
        assert!(events.columns[1].nullable);
        assert_eq!(events.columns[1].default_value.as_deref(), Some("'none'"));

        assert_eq!(schemas[0].tables[1].kind, TableKind::View);
        assert_eq!(schemas[0].tables[1].row_estimate, None);
        assert_eq!(schemas[0].tables[2].kind, TableKind::MaterializedView);
        assert_eq!(schemas[0].tables[2].row_estimate, Some(50));
    }

    #[tokio::test]
    async fn execute_query_preview_transaction_and_sessions() {
        let server = MockHttpServer::with_responses(vec![
            // Non-row DDL
            MockHttpResponse::text(200, ""),
            // Row query with FORMAT already present, truncation, statistics
            MockHttpResponse::json(
                200,
                json!({
                    "meta": [
                        {"name": "id", "type": "Int64"},
                        {"name": "name", "type": "String"}
                    ],
                    "data": [[1, "a"], [2, "b"], [3, "c"]],
                    "statistics": {"elapsed": 0.012, "rows_read": 3, "bytes_read": 128}
                })
                .to_string(),
            ),
            // preview_table (with schema)
            MockHttpResponse::json(200, json!({"meta": [], "data": []}).to_string()),
            // preview_table (without schema)
            MockHttpResponse::json(200, json!({"meta": [], "data": []}).to_string()),
            // execute_transaction x2
            MockHttpResponse::text(200, ""),
            MockHttpResponse::text(200, ""),
            // load_sessions
            MockHttpResponse::json(
                200,
                json!({
                    "meta": [],
                    "data": [["q-1", "default", "prod", "running", "1.5s", "SELECT * FROM big"]]
                })
                .to_string(),
            ),
            // kill_session
            MockHttpResponse::text(200, ""),
        ])
        .await;

        // Read-only checks
        let ro = ClickHouseDriver::connect(&ch_config(&server.base_url(), "default", "", "", true))
            .unwrap();
        assert!(matches!(
            ro.execute_query("DROP TABLE t", 10).await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert!(matches!(
            ro.execute_transaction(&["INSERT INTO t VALUES (1)".into()])
                .await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert!(matches!(
            ro.kill_session("q-1").await,
            Err(DbError::ReadOnlyViolation(_))
        ));

        let drv =
            ClickHouseDriver::connect(&ch_config(&server.base_url(), "default", "", "", false))
                .unwrap();
        let rx = drv.subscribe_server_messages().unwrap();

        // Empty SQL
        assert!(drv.execute_query("   ", 10).await.unwrap().rows.is_empty());

        // Non-row DDL/DML
        let ddl = drv
            .execute_query("INSERT INTO t VALUES (1)", 10)
            .await
            .unwrap();
        assert_eq!(ddl.rows_affected, Some(0));

        // Query with explicit FORMAT skips appending another FORMAT
        let res = drv
            .execute_query("SELECT id, name FROM t FORMAT JSONCompact;", 2)
            .await
            .unwrap();
        assert!(res.truncated);
        assert_eq!(res.rows.len(), 2);
        assert_eq!(res.rows[0][0], CellValue::Int(1));
        assert_eq!(res.messages.len(), 1);
        assert!(res.messages[0].contains("rows_read=3"));
        assert_eq!(rx.try_recv().unwrap(), res.messages[0]);

        drv.preview_table("prod", "events", 5).await.unwrap();
        drv.preview_table("", "events", 5).await.unwrap();

        let tx_count = drv
            .execute_transaction(&[
                "INSERT INTO t VALUES (1)".into(),
                "INSERT INTO t VALUES (2)".into(),
            ])
            .await
            .unwrap();
        assert_eq!(tx_count, 2);

        let sessions = drv.load_sessions().await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].pid, "q-1");
        assert_eq!(sessions[0].state, "running");

        drv.kill_session("q'1").await.unwrap();

        let reqs = server.requests();
        // Verify explicit FORMAT was not duplicated
        assert_eq!(reqs[1].body, "SELECT id, name FROM t FORMAT JSONCompact");
        // Verify quote escaping in KILL QUERY
        assert_eq!(
            reqs.last().unwrap().body,
            "KILL QUERY WHERE query_id = 'q''1' SYNC"
        );
    }

    #[tokio::test]
    async fn cancel_handle_aborts_stalled_clickhouse_request() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stall = tokio::spawn(async move {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            drop(sock);
        });
        let cfg = ch_config(
            &format!("http://127.0.0.1:{port}"),
            "default",
            "",
            "",
            false,
        );
        let drv = std::sync::Arc::new(ClickHouseDriver::connect(&cfg).unwrap());
        let cancel = drv.cancel_handle().expect("clickhouse cancel handle");
        let drv2 = std::sync::Arc::clone(&drv);
        let q = tokio::spawn(async move { drv2.execute_query("SELECT sleep(10)", 10).await });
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
