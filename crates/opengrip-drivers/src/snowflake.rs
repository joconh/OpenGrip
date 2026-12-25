//! Pure-Rust Snowflake SQL REST API v2 driver over `hyper` + `hyper-rustls`.

use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use opengrip_core::{
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, QueryResult, SchemaInfo, TableInfo, TableKind,
};
use opengrip_sql::is_read_only_sql;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Instant;

type HttpClient = Client<
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
    Full<Bytes>,
>;

pub struct SnowflakeDriver {
    label: String,
    read_only: bool,
    account_url: String,
    warehouse: String,
    database: String,
    schema: String,
    token: String,
    client: HttpClient,
    cancel: tokio::sync::watch::Sender<u64>,
    live_subscribers: LiveMessageSubscribers,
}

impl SnowflakeDriver {
    pub fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (account_url, warehouse, database, schema, token) = match &config.target {
            ConnectionTarget::Snowflake {
                account_url,
                warehouse,
                database,
                schema,
                token,
            } => (
                account_url.trim_end_matches('/').to_string(),
                warehouse.clone(),
                database.clone(),
                if schema.is_empty() {
                    "PUBLIC".to_string()
                } else {
                    schema.clone()
                },
                token.clone(),
            ),
            _ => return Err(DbError::InvalidConfig("Expected Snowflake target".into())),
        };
        if account_url.is_empty() {
            return Err(DbError::InvalidConfig(
                "Snowflake account URL is empty".into(),
            ));
        }
        let https = HttpsConnectorBuilder::new()
            .with_native_roots()
            .map_err(|e| DbError::ConnectionFailed(format!("TLS init failed: {e}")))?
            .https_or_http()
            .enable_http1()
            .build();
        let client: HttpClient = Client::builder(TokioExecutor::new()).build(https);
        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            account_url,
            warehouse,
            database,
            schema,
            token,
            client,
            cancel: tokio::sync::watch::Sender::new(0),
            live_subscribers: new_live_subscribers(),
        })
    }

    async fn post_statement(&self, sql: &str) -> Result<Value, DbError> {
        let uri = format!("{}/api/v2/statements", self.account_url);
        let body = json!({
            "statement": sql,
            "timeout": 60,
            "database": self.database,
            "schema": self.schema,
            "warehouse": self.warehouse,
        });
        let mut req_builder = Request::builder()
            .method(Method::POST)
            .uri(&uri)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .header("User-Agent", "OpenGrip/0.14");
        if !self.token.is_empty() {
            req_builder = req_builder.header("Authorization", format!("Bearer {}", self.token));
        }
        let req = req_builder
            .body(Full::new(Bytes::from(body.to_string())))
            .map_err(|e| DbError::QueryFailed(format!("Invalid Snowflake request: {e}")))?;

        let mut cancelled = self.cancel.subscribe();
        let resp = tokio::select! {
            biased;
            _ = cancelled.changed() => return Err(DbError::Cancelled),
            r = tokio::time::timeout(crate::CONNECT_TIMEOUT, self.client.request(req)) => {
                r.map_err(|_| DbError::ConnectionFailed(format!(
                    "Snowflake request timed out after {:.1}s",
                    crate::CONNECT_TIMEOUT.as_secs_f64()
                )))?
                .map_err(|e| DbError::ConnectionFailed(format!("Snowflake HTTP error: {e}")))?
            }
        };
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| DbError::QueryFailed(format!("Snowflake body read failed: {e}")))?
            .to_bytes();
        let json_val: Value = serde_json::from_slice(&bytes).map_err(|e| {
            DbError::QueryFailed(format!("Invalid Snowflake JSON response ({status}): {e}"))
        })?;
        if status == hyper::StatusCode::UNAUTHORIZED {
            let msg = json_val
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Unauthorized");
            return Err(DbError::AuthenticationFailed(format!(
                "Snowflake ({status}): {msg}"
            )));
        }
        if !status.is_success() {
            let msg = json_val
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Snowflake API error");
            return Err(DbError::QueryFailed(format!("Snowflake ({status}): {msg}")));
        }
        Ok(json_val)
    }
}

#[async_trait]
impl DatabaseDriver for SnowflakeDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::Snowflake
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
        self.post_statement("SELECT 1").await?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let res = self
            .execute_query(
                "SELECT table_schema, table_name, column_name, data_type, is_nullable \
                 FROM INFORMATION_SCHEMA.COLUMNS \
                 WHERE table_schema != 'INFORMATION_SCHEMA' \
                 ORDER BY table_schema, table_name, ordinal_position",
                5000,
            )
            .await?;

        let mut by_schema: BTreeMap<String, BTreeMap<String, TableInfo>> = BTreeMap::new();
        for row in res.rows {
            if row.len() < 5 {
                continue;
            }
            let sname = row[0].display_text();
            let tname = row[1].display_text();
            let cname = row[2].display_text();
            let dtype = row[3].display_text();
            let nullable = row[4].display_text().eq_ignore_ascii_case("YES");
            let tbl = by_schema
                .entry(sname.clone())
                .or_default()
                .entry(tname.clone())
                .or_insert_with(|| TableInfo {
                    schema: sname,
                    name: tname,
                    kind: TableKind::Table,
                    columns: vec![],
                    foreign_keys: vec![],
                    indexes: vec![],
                    triggers: vec![],
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                });
            tbl.columns.push(ColumnInfo {
                name: cname,
                data_type: dtype,
                nullable,
                is_primary_key: false,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            });
        }

        Ok(by_schema
            .into_iter()
            .map(|(name, tmap)| SchemaInfo {
                name,
                tables: tmap.into_values().collect(),
                routines: vec![].into(),
                sequences: vec![].into(),
            })
            .collect())
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        if self.read_only && !is_read_only_sql(sql, EngineKind::Snowflake) {
            return Err(DbError::ReadOnlyViolation(sql.to_string()));
        }
        let started = Instant::now();
        let val = self.post_statement(sql).await?;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        let columns: Vec<ColumnMeta> = val
            .pointer("/resultSetMetaData/rowType")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|c| ColumnMeta {
                        name: c
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("col")
                            .to_string(),
                        type_name: c
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("TEXT")
                            .to_string(),
                        nullable: c.get("nullable").and_then(Value::as_bool),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut rows = Vec::new();
        let mut truncated = false;
        if let Some(data_rows) = val.get("data").and_then(Value::as_array) {
            for (idx, r) in data_rows.iter().enumerate() {
                if idx >= max_rows {
                    truncated = true;
                    break;
                }
                if let Some(arr) = r.as_array() {
                    rows.push(
                        arr.iter()
                            .map(|cell| match cell {
                                Value::Null => CellValue::Null,
                                Value::String(s) => CellValue::Text(s.clone().into()),
                                Value::Number(n) => {
                                    if let Some(i) = n.as_i64() {
                                        CellValue::Int(i)
                                    } else if let Some(f) = n.as_f64() {
                                        CellValue::Float(f)
                                    } else {
                                        CellValue::Text(n.to_string().into())
                                    }
                                }
                                Value::Bool(b) => CellValue::Bool(*b),
                                other => CellValue::Json(other.to_string().into()),
                            })
                            .collect(),
                    );
                }
            }
        }

        let mut messages = Vec::new();
        if let Some(msg) = val.get("message").and_then(Value::as_str)
            && !msg.trim().is_empty()
        {
            messages.push(emit_live_message(
                &self.live_subscribers,
                format!("[SNOWFLAKE] {msg}"),
            ));
        }
        if let Some(handle) = val.get("statementHandle").and_then(Value::as_str) {
            messages.push(emit_live_message(
                &self.live_subscribers,
                format!("[INFO] Statement handle: {handle}"),
            ));
        }
        if let Some(stats) = val.get("stats").and_then(Value::as_object) {
            let mut parts = Vec::new();
            for (k, v) in stats {
                if let Some(n) = v.as_i64()
                    && n != 0
                {
                    parts.push(format!("{k}={n}"));
                }
            }
            if !parts.is_empty() {
                messages.push(emit_live_message(
                    &self.live_subscribers,
                    format!("[STATS] {}", parts.join(", ")),
                ));
            }
        }

        Ok(QueryResult {
            columns,
            rows,
            rows_affected: None,
            elapsed_ms,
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
        let q = opengrip_core::qualified_table(schema, table, EngineKind::Snowflake);
        self.execute_query(&format!("SELECT * FROM {q} LIMIT {limit}"), limit)
            .await
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(
                "Snowflake connection is read-only".into(),
            ));
        }
        let mut count = 0u64;
        for stmt in statements {
            self.execute_query(stmt, 100).await?;
            count += 1;
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockHttpResponse, MockHttpServer};
    use opengrip_core::{EnterpriseAuthConfig, EnvironmentTag};
    use uuid::Uuid;

    fn sf_config(
        account_url: &str,
        warehouse: &str,
        database: &str,
        schema: &str,
        token: &str,
        read_only: bool,
    ) -> ConnectionConfig {
        ConnectionConfig {
            id: Uuid::new_v4(),
            name: "Snowflake Test".into(),
            folder: None,
            target: ConnectionTarget::Snowflake {
                account_url: account_url.into(),
                warehouse: warehouse.into(),
                database: database.into(),
                schema: schema.into(),
                token: token.into(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only,
            environment: EnvironmentTag::Development,
        }
    }

    #[test]
    fn connect_validates_target_empty_url_default_schema_and_trailing_slash() {
        assert!(matches!(
            SnowflakeDriver::connect(&ConnectionConfig::demo_sqlite()),
            Err(DbError::InvalidConfig(_))
        ));
        assert!(matches!(
            SnowflakeDriver::connect(&sf_config("", "WH", "DB", "", "tok", false)),
            Err(DbError::InvalidConfig(_))
        ));

        let drv = SnowflakeDriver::connect(&sf_config(
            "http://127.0.0.1:9999///",
            "WH",
            "DB",
            "",
            "tok",
            true,
        ))
        .unwrap();
        assert_eq!(drv.engine(), EngineKind::Snowflake);
        assert_eq!(drv.label(), "Snowflake Test");
        assert!(drv.is_read_only());
        assert_eq!(drv.account_url, "http://127.0.0.1:9999");
        assert_eq!(drv.schema, "PUBLIC");

        let custom = SnowflakeDriver::connect(&sf_config(
            "http://127.0.0.1:9999",
            "WH",
            "DB",
            "ANALYTICS",
            "",
            false,
        ))
        .unwrap();
        assert_eq!(custom.schema, "ANALYTICS");
    }

    #[tokio::test]
    async fn test_connection_sends_expected_payload_and_bearer_auth() {
        let server = MockHttpServer::with_responses(vec![
            MockHttpResponse::json(200, r#"{"data": [["1"]]}"#),
            MockHttpResponse::json(200, r#"{"data": [["1"]]}"#),
        ])
        .await;

        let drv = SnowflakeDriver::connect(&sf_config(
            &format!("{}/", server.base_url()),
            "COMPUTE_WH",
            "PROD_DB",
            "",
            "jwt-token",
            false,
        ))
        .unwrap();
        drv.test_connection().await.unwrap();

        let drv_no_tok = SnowflakeDriver::connect(&sf_config(
            &server.base_url(),
            "COMPUTE_WH",
            "PROD_DB",
            "CUSTOM",
            "",
            false,
        ))
        .unwrap();
        drv_no_tok.test_connection().await.unwrap();

        let reqs = server.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(reqs[0].path, "/api/v2/statements");
        assert_eq!(
            reqs[0].headers.get("authorization").map(String::as_str),
            Some("Bearer jwt-token")
        );
        let body0: Value = serde_json::from_str(&reqs[0].body).unwrap();
        assert_eq!(body0["statement"], "SELECT 1");
        assert_eq!(body0["database"], "PROD_DB");
        assert_eq!(body0["schema"], "PUBLIC");
        assert_eq!(body0["warehouse"], "COMPUTE_WH");

        assert!(!reqs[1].headers.contains_key("authorization"));
        let body1: Value = serde_json::from_str(&reqs[1].body).unwrap();
        assert_eq!(body1["schema"], "CUSTOM");
    }

    #[tokio::test]
    async fn load_schema_groups_tables_and_columns() {
        let server = MockHttpServer::with_responses(vec![MockHttpResponse::json(
            200,
            json!({
                "resultSetMetaData": {
                    "rowType": [
                        {"name": "table_schema", "type": "text"},
                        {"name": "table_name", "type": "text"},
                        {"name": "column_name", "type": "text"},
                        {"name": "data_type", "type": "text"},
                        {"name": "is_nullable", "type": "text"}
                    ]
                },
                "data": [
                    ["PUBLIC", "ORDERS", "ID", "NUMBER", "NO"],
                    ["PUBLIC", "ORDERS", "NOTES", "VARCHAR", "YES"],
                    ["ANALYTICS", "EVENTS", "TS", "TIMESTAMP", "NO"],
                    ["SHORT_ROW"]
                ]
            })
            .to_string(),
        )])
        .await;

        let drv = SnowflakeDriver::connect(&sf_config(
            &server.base_url(),
            "WH",
            "DB",
            "PUBLIC",
            "tok",
            false,
        ))
        .unwrap();
        let schemas = drv.load_schema().await.unwrap();
        assert_eq!(schemas.len(), 2);
        assert_eq!(schemas[0].name, "ANALYTICS");
        assert_eq!(schemas[1].name, "PUBLIC");
        assert_eq!(schemas[1].tables[0].name, "ORDERS");
        assert_eq!(schemas[1].tables[0].columns.len(), 2);
        assert!(!schemas[1].tables[0].columns[0].nullable);
        assert!(schemas[1].tables[0].columns[1].nullable);
    }

    #[tokio::test]
    async fn execute_query_decodes_all_types_truncates_and_emits_live_messages() {
        let server = MockHttpServer::with_responses(vec![MockHttpResponse::json(
            200,
            json!({
                "message": "Statement executed successfully.",
                "statementHandle": "01b2c3-handle",
                "stats": {
                    "numRowsInserted": 4,
                    "numRowsDeleted": 0
                },
                "resultSetMetaData": {
                    "rowType": [
                        {"name": "c_null", "type": "text", "nullable": true},
                        {"name": "c_str", "type": "text", "nullable": false},
                        {"name": "c_int", "type": "fixed"},
                        {"name": "c_flt", "type": "real"},
                        {"name": "c_bool", "type": "boolean"},
                        {"name": "c_obj", "type": "variant"}
                    ]
                },
                "data": [
                    [null, "hello", 42, 3.5, true, {"a": 1}],
                    ["x", "world", -7, 0.25, false, [1, 2]],
                    ["y", "truncated", 99, 1.0, true, null]
                ]
            })
            .to_string(),
        )])
        .await;

        let drv = SnowflakeDriver::connect(&sf_config(
            &server.base_url(),
            "WH",
            "DB",
            "PUBLIC",
            "tok",
            true,
        ))
        .unwrap();

        assert!(matches!(
            drv.execute_query("DROP TABLE t", 10).await,
            Err(DbError::ReadOnlyViolation(_))
        ));

        let rx = drv.subscribe_server_messages().unwrap();
        let res = drv.execute_query("SELECT * FROM t", 2).await.unwrap();
        assert!(res.truncated);
        assert_eq!(res.rows.len(), 2);
        assert_eq!(res.columns.len(), 6);
        assert_eq!(res.columns[0].nullable, Some(true));
        assert_eq!(res.columns[1].nullable, Some(false));
        assert_eq!(res.rows[0][0], CellValue::Null);
        assert_eq!(res.rows[0][1], CellValue::Text("hello".into()));
        assert_eq!(res.rows[0][2], CellValue::Int(42));
        assert_eq!(res.rows[0][3], CellValue::Float(3.5));
        assert_eq!(res.rows[0][4], CellValue::Bool(true));
        assert_eq!(res.rows[0][5], CellValue::Json(r#"{"a":1}"#.into()));

        assert_eq!(res.messages.len(), 3);
        assert!(res.messages[0].contains("Statement executed successfully."));
        assert!(res.messages[1].contains("01b2c3-handle"));
        assert!(res.messages[2].contains("numRowsInserted=4"));
        assert!(!res.messages[2].contains("numRowsDeleted"));
        assert_eq!(rx.try_recv().unwrap(), res.messages[0]);
        assert_eq!(rx.try_recv().unwrap(), res.messages[1]);
        assert_eq!(rx.try_recv().unwrap(), res.messages[2]);
    }

    #[tokio::test]
    async fn preview_table_execute_transaction_and_http_errors() {
        let server = MockHttpServer::with_responses(vec![
            MockHttpResponse::json(200, r#"{"data": []}"#),
            MockHttpResponse::json(200, r#"{"data": []}"#),
            MockHttpResponse::json(200, r#"{"data": []}"#),
            MockHttpResponse::json(422, r#"{"message": "SQL compilation error"}"#),
            MockHttpResponse::json(500, r#"{}"#),
            MockHttpResponse::text(200, "<html>bad gateway</html>"),
        ])
        .await;

        let ro = SnowflakeDriver::connect(&sf_config(
            &server.base_url(),
            "WH",
            "DB",
            "PUBLIC",
            "",
            true,
        ))
        .unwrap();
        assert!(matches!(
            ro.execute_transaction(&["INSERT INTO t VALUES (1)".into()])
                .await,
            Err(DbError::ReadOnlyViolation(_))
        ));

        let drv = SnowflakeDriver::connect(&sf_config(
            &server.base_url(),
            "WH",
            "DB",
            "PUBLIC",
            "",
            false,
        ))
        .unwrap();
        drv.preview_table("PUBLIC", "ORDERS", 10).await.unwrap();
        let count = drv
            .execute_transaction(&["INSERT 1".into(), "INSERT 2".into()])
            .await
            .unwrap();
        assert_eq!(count, 2);

        let err1 = drv.execute_query("SELECT bad", 10).await.unwrap_err();
        assert!(err1.to_string().contains("SQL compilation error"));
        let err2 = drv.execute_query("SELECT err", 10).await.unwrap_err();
        assert!(err2.to_string().contains("Snowflake API error"));
        let err3 = drv.execute_query("SELECT html", 10).await.unwrap_err();
        assert!(err3.to_string().contains("Invalid Snowflake JSON response"));
    }

    #[tokio::test]
    async fn cancel_handle_aborts_stalled_snowflake_request() {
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
        let drv = std::sync::Arc::new(
            SnowflakeDriver::connect(&sf_config(&url, "WH", "DB", "PUBLIC", "", false)).unwrap(),
        );
        let cancel = drv.cancel_handle().expect("snowflake cancel handle");
        let drv2 = std::sync::Arc::clone(&drv);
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
