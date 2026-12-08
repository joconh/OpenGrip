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
    CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError,
    EngineKind, QueryResult, SchemaInfo, TableInfo, TableKind,
};
use opengrip_sql::is_read_only_sql;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Instant;

pub struct SnowflakeDriver {
    label: String,
    read_only: bool,
    account_url: String,
    warehouse: String,
    database: String,
    schema: String,
    token: String,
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
        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            account_url,
            warehouse,
            database,
            schema,
            token,
            live_subscribers: new_live_subscribers(),
        })
    }

    async fn post_statement(&self, sql: &str) -> Result<Value, DbError> {
        let https = HttpsConnectorBuilder::new()
            .with_native_roots()
            .map_err(|e| DbError::ConnectionFailed(format!("TLS init failed: {e}")))?
            .https_or_http()
            .enable_http1()
            .build();
        let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build(https);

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

        let resp = client
            .request(req)
            .await
            .map_err(|e| DbError::ConnectionFailed(format!("Snowflake HTTP error: {e}")))?;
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
                });
            tbl.columns.push(ColumnInfo {
                name: cname,
                data_type: dtype,
                nullable,
                is_primary_key: false,
                default_value: None,
                comment: None,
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
        if let Some(msg) = val.get("message").and_then(Value::as_str) {
            if !msg.trim().is_empty() {
                messages.push(emit_live_message(
                    &self.live_subscribers,
                    format!("[SNOWFLAKE] {msg}"),
                ));
            }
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
                if let Some(n) = v.as_i64() {
                    if n != 0 {
                        parts.push(format!("{k}={n}"));
                    }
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
