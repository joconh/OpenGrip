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

pub struct BigQueryDriver {
    label: String,
    read_only: bool,
    project_id: String,
    dataset: String,
    token: String,
    api_base: String,
    client: HttpClient,
    cancel: tokio::sync::watch::Sender<u64>,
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
            project_id,
            dataset,
            token,
            api_base: "https://bigquery.googleapis.com".to_string(),
            client,
            cancel: tokio::sync::watch::Sender::new(0),
            live_subscribers: new_live_subscribers(),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_api_base(mut self, base: impl Into<String>) -> Self {
        self.api_base = base.into().trim_end_matches('/').to_string();
        self
    }

    async fn post_query(&self, sql: &str, max_results: usize) -> Result<Value, DbError> {
        let uri = format!(
            "{}/bigquery/v2/projects/{}/queries",
            self.api_base, self.project_id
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

        let mut cancelled = self.cancel.subscribe();
        let resp = tokio::select! {
            biased;
            _ = cancelled.changed() => return Err(DbError::Cancelled),
            r = tokio::time::timeout(crate::CONNECT_TIMEOUT, self.client.request(req)) => {
                r.map_err(|_| DbError::ConnectionFailed(format!(
                    "BigQuery request timed out after {:.1}s",
                    crate::CONNECT_TIMEOUT.as_secs_f64()
                )))?
                .map_err(|e| DbError::ConnectionFailed(format!("BigQuery HTTP error: {e}")))?
            }
        };
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| DbError::QueryFailed(format!("BigQuery body read failed: {e}")))?
            .to_bytes();
        let val: Value = serde_json::from_slice(&bytes)
            .map_err(|e| DbError::QueryFailed(format!("Invalid BigQuery JSON ({status}): {e}")))?;
        if status == hyper::StatusCode::UNAUTHORIZED {
            let msg = val
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Unauthorized");
            return Err(DbError::AuthenticationFailed(format!(
                "BigQuery ({status}): {msg}"
            )));
        }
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

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let cancel = self.cancel.clone();
        Some(CancelHandle::new(move || cancel.send_modify(|n| *n += 1)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockHttpResponse, MockHttpServer};
    use opengrip_core::{EnterpriseAuthConfig, EnvironmentTag};
    use uuid::Uuid;

    fn bq_config(
        project_id: &str,
        dataset: &str,
        token: &str,
        read_only: bool,
    ) -> ConnectionConfig {
        ConnectionConfig {
            id: Uuid::new_v4(),
            name: "BQ Test".into(),
            folder: None,
            target: ConnectionTarget::BigQuery {
                project_id: project_id.into(),
                dataset: dataset.into(),
                token: token.into(),
            },
            ssh_tunnel: None,
            enterprise_auth: EnterpriseAuthConfig::default(),
            read_only,
            environment: EnvironmentTag::Development,
        }
    }

    #[test]
    fn connect_validates_target_and_project_id() {
        let wrong = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            BigQueryDriver::connect(&wrong),
            Err(DbError::InvalidConfig(_))
        ));

        let empty_proj = bq_config("", "analytics", "tok", false);
        assert!(matches!(
            BigQueryDriver::connect(&empty_proj),
            Err(DbError::InvalidConfig(_))
        ));

        let ok = BigQueryDriver::connect(&bq_config("proj-1", "ds", "tok", true)).unwrap();
        assert_eq!(ok.engine(), EngineKind::BigQuery);
        assert_eq!(ok.label(), "BQ Test");
        assert!(ok.is_read_only());
    }

    #[tokio::test]
    async fn test_connection_and_request_headers_and_default_dataset() {
        let server = MockHttpServer::with_responses(vec![
            MockHttpResponse::json(200, r#"{"jobComplete":true}"#),
            MockHttpResponse::json(200, r#"{"jobComplete":true}"#),
        ])
        .await;

        let drv = BigQueryDriver::connect(&bq_config("my-proj", "my_ds", "secret-tok", false))
            .unwrap()
            .with_api_base(server.base_url());
        drv.test_connection().await.unwrap();

        let drv_no_ds = BigQueryDriver::connect(&bq_config("my-proj", "", "", false))
            .unwrap()
            .with_api_base(server.base_url());
        drv_no_ds.test_connection().await.unwrap();

        let reqs = server.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(reqs[0].path, "/bigquery/v2/projects/my-proj/queries");
        assert_eq!(
            reqs[0].headers.get("authorization").map(String::as_str),
            Some("Bearer secret-tok")
        );
        let body0: Value = serde_json::from_str(&reqs[0].body).unwrap();
        assert_eq!(body0["query"], "SELECT 1");
        assert_eq!(body0["useLegacySql"], false);
        assert_eq!(body0["maxResults"], 1);
        assert_eq!(body0["defaultDataset"]["projectId"], "my-proj");
        assert_eq!(body0["defaultDataset"]["datasetId"], "my_ds");

        assert!(!reqs[1].headers.contains_key("authorization"));
        let body1: Value = serde_json::from_str(&reqs[1].body).unwrap();
        assert!(body1.get("defaultDataset").is_none());
    }

    #[tokio::test]
    async fn load_schema_handles_empty_dataset_and_groups_columns() {
        let server = MockHttpServer::with_responses(vec![MockHttpResponse::json(
            200,
            json!({
                "schema": {
                    "fields": [
                        {"name": "table_schema", "type": "STRING"},
                        {"name": "table_name", "type": "STRING"},
                        {"name": "column_name", "type": "STRING"},
                        {"name": "data_type", "type": "STRING"},
                        {"name": "is_nullable", "type": "STRING"}
                    ]
                },
                "rows": [
                    {"f": [{"v": "ds1"}, {"v": "events"}, {"v": "id"}, {"v": "INT64"}, {"v": "NO"}]},
                    {"f": [{"v": "ds1"}, {"v": "events"}, {"v": "payload"}, {"v": "JSON"}, {"v": "YES"}]},
                    {"f": [{"v": "ds1"}, {"v": "users"}, {"v": "email"}, {"v": "STRING"}, {"v": "NO"}]},
                    {"f": [{"v": "short_row"}]}
                ]
            })
            .to_string(),
        )])
        .await;

        // Empty dataset returns empty without HTTP call
        let drv_empty = BigQueryDriver::connect(&bq_config("proj", "", "tok", false))
            .unwrap()
            .with_api_base(server.base_url());
        assert!(drv_empty.load_schema().await.unwrap().is_empty());
        assert!(server.requests().is_empty());

        let drv = BigQueryDriver::connect(&bq_config("proj", "ds1", "tok", false))
            .unwrap()
            .with_api_base(server.base_url());
        let schemas = drv.load_schema().await.unwrap();
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0].name, "ds1");
        assert_eq!(schemas[0].tables.len(), 2);
        let events = &schemas[0].tables[0];
        assert_eq!(events.name, "events");
        assert_eq!(events.columns.len(), 2);
        assert!(!events.columns[0].nullable);
        assert!(events.columns[1].nullable);
    }

    #[tokio::test]
    async fn execute_query_decodes_cells_truncates_and_emits_live_messages() {
        let server = MockHttpServer::with_responses(vec![MockHttpResponse::json(
            200,
            json!({
                "jobReference": {"jobId": "job-42"},
                "totalBytesProcessed": "1024",
                "cacheHit": true,
                "numDmlAffectedRows": "3",
                "errors": [{"message": "minor warning"}],
                "schema": {
                    "fields": [
                        {"name": "id", "type": "INT64", "mode": "REQUIRED"},
                        {"name": "note", "type": "STRING", "mode": "NULLABLE"},
                        {"name": "meta", "type": "RECORD"},
                        {}
                    ]
                },
                "rows": [
                    {"f": [{"v": "1"}, {"v": null}, {"v": {"k": 1}}, {}]},
                    {"f": [{"v": "2"}, {"v": "hi"}, {"v": [1, 2]}, {"v": "x"}]},
                    {"f": [{"v": "3"}, {"v": "dropped"}, {"v": "z"}, {"v": "y"}]}
                ]
            })
            .to_string(),
        )])
        .await;

        let drv = BigQueryDriver::connect(&bq_config("proj", "ds", "tok", true))
            .unwrap()
            .with_api_base(server.base_url());

        // Read-only blocks DML
        assert!(matches!(
            drv.execute_query("DELETE FROM ds.t WHERE true", 10).await,
            Err(DbError::ReadOnlyViolation(_))
        ));

        let rx = drv.subscribe_server_messages().unwrap();
        let res = drv.execute_query("SELECT * FROM ds.t", 2).await.unwrap();
        assert_eq!(res.columns.len(), 4);
        assert_eq!(res.columns[0].name, "id");
        assert_eq!(res.columns[0].type_name, "INT64");
        assert_eq!(res.columns[0].nullable, Some(false));
        assert_eq!(res.columns[1].nullable, Some(true));
        assert_eq!(res.columns[3].name, "col");
        assert_eq!(res.columns[3].type_name, "STRING");

        assert_eq!(res.rows.len(), 2);
        assert_eq!(res.rows[0][0], CellValue::Text("1".into()));
        assert_eq!(res.rows[0][1], CellValue::Null);
        assert_eq!(res.rows[0][2], CellValue::Json(r#"{"k":1}"#.into()));
        assert_eq!(res.rows[0][3], CellValue::Null);
        assert_eq!(res.rows[1][1], CellValue::Text("hi".into()));

        assert_eq!(res.messages.len(), 3);
        assert!(res.messages[0].contains("job=job-42"));
        assert!(res.messages[0].contains("bytes_processed=1024"));
        assert!(res.messages[0].contains("cache_hit=true"));
        assert!(res.messages[1].contains("DML affected rows: 3"));
        assert!(res.messages[2].contains("minor warning"));
        assert_eq!(rx.try_recv().unwrap(), res.messages[0]);
        assert_eq!(rx.try_recv().unwrap(), res.messages[1]);
        assert_eq!(rx.try_recv().unwrap(), res.messages[2]);
    }

    #[tokio::test]
    async fn preview_table_execute_transaction_and_http_errors() {
        let server = MockHttpServer::with_responses(vec![
            MockHttpResponse::json(200, r#"{"schema":{"fields":[]},"rows":[]}"#),
            MockHttpResponse::json(200, r#"{}"#),
            MockHttpResponse::json(200, r#"{}"#),
            MockHttpResponse::json(400, r#"{"error":{"message":"Syntax error"}}"#),
            MockHttpResponse::json(500, r#"{}"#),
            MockHttpResponse::text(200, "not-json"),
        ])
        .await;

        let ro = BigQueryDriver::connect(&bq_config("proj", "ds", "", true))
            .unwrap()
            .with_api_base(server.base_url());
        assert!(matches!(
            ro.execute_transaction(&["INSERT INTO t VALUES (1)".into()])
                .await,
            Err(DbError::ReadOnlyViolation(_))
        ));

        let drv = BigQueryDriver::connect(&bq_config("proj", "ds", "", false))
            .unwrap()
            .with_api_base(server.base_url());
        drv.preview_table("ds", "events", 25).await.unwrap();
        let count = drv
            .execute_transaction(&["INSERT 1".into(), "INSERT 2".into()])
            .await
            .unwrap();
        assert_eq!(count, 2);

        let err1 = drv.execute_query("SELECT bad", 10).await.unwrap_err();
        assert!(err1.to_string().contains("Syntax error"));
        let err2 = drv.execute_query("SELECT err", 10).await.unwrap_err();
        assert!(err2.to_string().contains("BigQuery API error"));
        let err3 = drv.execute_query("SELECT broken", 10).await.unwrap_err();
        assert!(err3.to_string().contains("Invalid BigQuery JSON"));
    }

    #[tokio::test]
    async fn cancel_handle_aborts_stalled_bigquery_request() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stall = tokio::spawn(async move {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            drop(sock);
        });
        let drv = std::sync::Arc::new(
            BigQueryDriver::connect(&bq_config("proj", "ds", "", false))
                .unwrap()
                .with_api_base(format!("http://127.0.0.1:{port}")),
        );
        let cancel = drv.cancel_handle().expect("bigquery cancel handle");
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
