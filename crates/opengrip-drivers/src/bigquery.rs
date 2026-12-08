//! Pure-Rust Google BigQuery REST API v2 driver over `hyper` + `hyper-rustls`.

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

pub struct BigQueryDriver {
    label: String,
    read_only: bool,
    project_id: String,
    dataset: String,
    token: String,
    live_subscribers: LiveMessageSubscribers,
}

impl BigQueryDriver {
    pub fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (project_id, dataset, token) = match &config.target {
            ConnectionTarget::BigQuery {
                project_id,
                dataset,
                token,
            } => (project_id.clone(), dataset.clone(), token.clone()),
            _ => return Err(DbError::InvalidConfig("Expected BigQuery target".into())),
        };
        if project_id.is_empty() {
            return Err(DbError::InvalidConfig(
                "BigQuery project_id is required".into(),
            ));
        }
        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            project_id,
            dataset,
            token,
            live_subscribers: new_live_subscribers(),
        })
    }

    async fn post_query(&self, sql: &str, max_results: usize) -> Result<Value, DbError> {
        let https = HttpsConnectorBuilder::new()
            .with_native_roots()
            .map_err(|e| DbError::ConnectionFailed(format!("TLS init failed: {e}")))?
            .https_or_http()
            .enable_http1()
            .build();
        let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build(https);

        let uri = format!(
            "https://bigquery.googleapis.com/bigquery/v2/projects/{}/queries",
            self.project_id
        );
        let mut body = json!({
            "query": sql,
            "useLegacySql": false,
            "maxResults": max_results.min(10_000),
        });
        if !self.dataset.is_empty() {
            body["defaultDataset"] = json!({
                "projectId": self.project_id,
                "datasetId": self.dataset,
            });
        }

        let mut req_builder = Request::builder()
            .method(Method::POST)
            .uri(&uri)
            .header("Content-Type", "application/json");
        if !self.token.is_empty() {
            req_builder = req_builder.header("Authorization", format!("Bearer {}", self.token));
        }
        let req = req_builder
            .body(Full::new(Bytes::from(body.to_string())))
            .map_err(|e| DbError::QueryFailed(format!("Invalid BigQuery request: {e}")))?;

        let resp = client
            .request(req)
            .await
            .map_err(|e| DbError::ConnectionFailed(format!("BigQuery HTTP error: {e}")))?;
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| DbError::QueryFailed(format!("BigQuery body read failed: {e}")))?
            .to_bytes();
        let val: Value = serde_json::from_slice(&bytes)
            .map_err(|e| DbError::QueryFailed(format!("Invalid BigQuery JSON ({status}): {e}")))?;
        if !status.is_success() {
            let msg = val
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("BigQuery API error");
            return Err(DbError::QueryFailed(format!("BigQuery ({status}): {msg}")));
        }
        Ok(val)
    }
}

#[async_trait]
impl DatabaseDriver for BigQueryDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::BigQuery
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
        self.post_query("SELECT 1", 1).await?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        if self.dataset.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT table_schema, table_name, column_name, data_type, is_nullable \
             FROM `{}`.`{}`.INFORMATION_SCHEMA.COLUMNS \
             ORDER BY table_name, ordinal_position",
            self.project_id, self.dataset
        );
        let res = self.execute_query(&sql, 5000).await?;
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
        if self.read_only && !is_read_only_sql(sql, EngineKind::BigQuery) {
            return Err(DbError::ReadOnlyViolation(sql.to_string()));
        }
        let started = Instant::now();
        let val = self.post_query(sql, max_rows).await?;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        let columns: Vec<ColumnMeta> = val
            .pointer("/schema/fields")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|f| ColumnMeta {
                        name: f
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("col")
                            .to_string(),
                        type_name: f
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or("STRING")
                            .to_string(),
                        nullable: Some(
                            !f.get("mode")
                                .and_then(Value::as_str)
                                .is_some_and(|m| m.eq_ignore_ascii_case("REQUIRED")),
                        ),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut rows = Vec::new();
        if let Some(raw_rows) = val.get("rows").and_then(Value::as_array) {
            for r in raw_rows.iter().take(max_rows) {
                if let Some(fields) = r.get("f").and_then(Value::as_array) {
                    let row = fields
                        .iter()
                        .map(|f| match f.get("v") {
                            None | Some(Value::Null) => CellValue::Null,
                            Some(Value::String(s)) => CellValue::Text(s.clone().into()),
                            Some(other) => CellValue::Json(other.to_string().into()),
                        })
                        .collect();
                    rows.push(row);
                }
            }
        }

        let mut messages = Vec::new();
        if let Some(job_id) = val.pointer("/jobReference/jobId").and_then(Value::as_str) {
            let bytes = val
                .get("totalBytesProcessed")
                .and_then(Value::as_str)
                .unwrap_or("0");
            let cached = val
                .get("cacheHit")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            messages.push(emit_live_message(
                &self.live_subscribers,
                format!("[BIGQUERY] job={job_id} · bytes_processed={bytes} · cache_hit={cached}"),
            ));
        }
        if let Some(dml) = val.get("numDmlAffectedRows").and_then(Value::as_str) {
            messages.push(emit_live_message(
                &self.live_subscribers,
                format!("[INFO] DML affected rows: {dml}"),
            ));
        }
        if let Some(errors) = val.get("errors").and_then(Value::as_array) {
            for e in errors {
                if let Some(msg) = e.get("message").and_then(Value::as_str) {
                    messages.push(emit_live_message(
                        &self.live_subscribers,
                        format!("[WARNING] {msg}"),
                    ));
                }
            }
        }

        Ok(QueryResult {
            columns,
            rows,
            rows_affected: None,
            elapsed_ms,
            truncated: false,
            messages,
        })
    }

    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let q = opengrip_core::qualified_table(schema, table, EngineKind::BigQuery);
        self.execute_query(&format!("SELECT * FROM {q} LIMIT {limit}"), limit)
            .await
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(
                "BigQuery connection is read-only".into(),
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
