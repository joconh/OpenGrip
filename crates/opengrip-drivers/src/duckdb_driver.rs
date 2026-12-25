use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use duckdb::types::ValueRef;
use duckdb::{AccessMode, Config, Connection};
use opengrip_core::{
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, IndexInfo, QueryResult, SchemaInfo, SequenceInfo,
    TableInfo, TableKind, quote_ident,
};
use opengrip_sql::analyze_sql;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub struct DuckDbDriver {
    label: String,
    read_only: bool,
    conn: Arc<Mutex<Connection>>,
    interrupt: Arc<duckdb::InterruptHandle>,
    in_manual_tx: Arc<AtomicBool>,
    live_subscribers: LiveMessageSubscribers,
}

impl DuckDbDriver {
    pub fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (path, in_memory) = match &config.target {
            ConnectionTarget::DuckDb { path, in_memory } => (path, *in_memory),
            _ => {
                return Err(DbError::InvalidConfig(
                    "Expected DuckDB connection config".to_string(),
                ));
            }
        };

        let conn = if in_memory {
            Connection::open_in_memory().map_err(|e| DbError::ConnectionFailed(e.to_string()))?
        } else {
            let mut duck_cfg = Config::default();
            if config.read_only {
                duck_cfg = duck_cfg
                    .access_mode(AccessMode::ReadOnly)
                    .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
            }
            Connection::open_with_flags(path, duck_cfg)
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))?
        };

        let interrupt = conn.interrupt_handle();
        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            conn: Arc::new(Mutex::new(conn)),
            interrupt,
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            live_subscribers: new_live_subscribers(),
        })
    }
}

#[async_trait]
impl DatabaseDriver for DuckDbDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::DuckDb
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
        let handle = Arc::clone(&self.interrupt);
        Some(CancelHandle::new(move || handle.interrupt()))
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::ConnectionFailed("DuckDB mutex poisoned".to_string()))?;
            guard
                .query_row("SELECT 1", [], |_| Ok(()))
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))
        })
        .await
        .map_err(|e| DbError::ConnectionFailed(e.to_string()))?
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;

            let mut tbl_stmt = guard
                .prepare(
                    "SELECT table_schema, table_name, table_type
                     FROM information_schema.tables
                     WHERE table_schema NOT IN ('information_schema', 'pg_catalog')
                     ORDER BY table_schema, table_type, table_name",
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let tbl_entries: Vec<(String, String, String)> = tbl_stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .map_err(|e| DbError::QueryFailed(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let mut col_stmt = guard
                .prepare(
                    "SELECT table_schema, table_name, column_name, data_type, is_nullable, column_default
                     FROM information_schema.columns
                     WHERE table_schema NOT IN ('information_schema', 'pg_catalog')
                     ORDER BY table_schema, table_name, ordinal_position",
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let col_entries: Vec<(String, String, String, String, String, Option<String>)> =
                col_stmt
                    .query_map([], |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    })
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let mut cols_by_table: BTreeMap<(String, String), Vec<ColumnInfo>> = BTreeMap::new();
            for (schema, table, name, data_type, is_nullable, default_value) in col_entries {
                cols_by_table
                    .entry((schema, table))
                    .or_default()
                    .push(ColumnInfo {
                        name,
                        data_type,
                        nullable: is_nullable.eq_ignore_ascii_case("YES"),
                        is_primary_key: false,
                        default_value,
                        comment: None,
                        enum_values: Vec::new(),
                    });
            }

            let mut idxs_by_table: BTreeMap<(String, String), Vec<IndexInfo>> = BTreeMap::new();
            if let Ok(mut idx_stmt) = guard.prepare(
                "SELECT schema_name, table_name, index_name, is_unique, is_primary
                 FROM duckdb_indexes()
                 ORDER BY schema_name, table_name, index_name",
            )
                && let Ok(rows) = idx_stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3).unwrap_or(false),
                        row.get::<_, bool>(4).unwrap_or(false),
                    ))
                }) {
                    for (schema, table, name, is_unique, is_primary) in rows.flatten() {
                        idxs_by_table
                            .entry((schema, table))
                            .or_default()
                            .push(IndexInfo {
                                name,
                                columns: Vec::new(),
                                is_unique,
                                is_primary,
                            });
                    }
                }

            let mut seqs_by_schema: BTreeMap<String, Vec<SequenceInfo>> = BTreeMap::new();
            if let Ok(mut seq_stmt) = guard.prepare(
                "SELECT schema_name, sequence_name
                 FROM duckdb_sequences()
                 ORDER BY schema_name, sequence_name",
            )
                && let Ok(rows) = seq_stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                }) {
                    for (schema, name) in rows.flatten() {
                        seqs_by_schema
                            .entry(schema)
                            .or_default()
                            .push(SequenceInfo { name });
                    }
                }

            let mut schemas: BTreeMap<String, Vec<TableInfo>> = BTreeMap::new();
            for (schema, name, table_type) in tbl_entries {
                let kind = if table_type.to_uppercase().contains("VIEW") {
                    TableKind::View
                } else {
                    TableKind::Table
                };
                let columns = cols_by_table
                    .remove(&(schema.clone(), name.clone()))
                    .unwrap_or_default();
                let indexes = idxs_by_table
                    .remove(&(schema.clone(), name.clone()))
                    .unwrap_or_default();
                schemas.entry(schema.clone()).or_default().push(TableInfo {
                    schema,
                    name,
                    kind,
                    columns,
                    foreign_keys: Vec::new(),
                    indexes,
                    triggers: Vec::new(),
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                });
            }

            Ok(schemas
                .into_iter()
                .map(|(name, tables)| SchemaInfo {
                    routines: Vec::new().into(),
                    sequences: seqs_by_schema.remove(&name).unwrap_or_default().into(),
                    name,
                    tables: tables.into(),
                })
                .collect())
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn set_active_schema(&self, schema: &str) -> Result<(), DbError> {
        let trimmed = schema.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let escaped = trimmed.replace('\'', "''");
        let sql = format!("SET schema = '{escaped}';");
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;
            guard
                .execute_batch(&sql)
                .map_err(|e| DbError::QueryFailed(e.to_string()))
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn load_object_ddl(
        &self,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        let conn = Arc::clone(&self.conn);
        let s = schema.to_string();
        let n = name.to_string();
        let k = kind.to_ascii_uppercase();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;
            let query = match k.as_str() {
                "VIEW" => "SELECT sql FROM duckdb_views() WHERE schema_name = ?1 AND view_name = ?2",
                "INDEX" => "SELECT sql FROM duckdb_indexes() WHERE schema_name = ?1 AND index_name = ?2",
                "SEQUENCE" => "SELECT sql FROM duckdb_sequences() WHERE schema_name = ?1 AND sequence_name = ?2",
                _ => return Ok(format!("-- DDL unavailable for {k} {s}.{n}")),
            };
            let ddl: Option<String> = guard
                .query_row(query, [&s, &n], |r| r.get::<_, Option<String>>(0))
                .ok()
                .flatten();
            Ok(ddl.unwrap_or_else(|| format!("-- No DDL found for {k} {s}.{n}")))
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(QueryResult::empty(0));
        }

        if self.read_only {
            let analysis = analyze_sql(trimmed, EngineKind::DuckDb);
            if analysis.is_write {
                return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
            }
        }

        let conn = Arc::clone(&self.conn);
        let sql_owned = trimmed.to_string();
        let live_subscribers = Arc::clone(&self.live_subscribers);

        tokio::task::spawn_blocking(move || {
            let start = Instant::now();
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;

            let mut stmt = guard
                .prepare(&sql_owned)
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let mut rows_cursor = stmt
                .query([])
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let col_count = rows_cursor.as_ref().map(|s| s.column_count()).unwrap_or(0);

            if col_count == 0 {
                let elapsed = start.elapsed().as_millis() as u64;
                let msg = emit_live_message(
                    &live_subscribers,
                    format!("[DUCKDB] Statement executed cleanly ({elapsed} ms)"),
                );
                return Ok(QueryResult::command_ok(0, elapsed).with_messages(vec![msg]));
            }

            let columns: Vec<ColumnMeta> = rows_cursor
                .as_ref()
                .map(|s| {
                    s.column_names()
                        .into_iter()
                        .map(|name| ColumnMeta {
                            name,
                            type_name: "DUCKDB".to_string(),
                            nullable: None,
                        })
                        .collect()
                })
                .unwrap_or_default();

            let mut rows = Vec::with_capacity(max_rows.min(1024));
            let mut truncated = false;

            while let Some(row) = rows_cursor
                .next()
                .map_err(|e| DbError::QueryFailed(e.to_string()))?
            {
                if rows.len() >= max_rows {
                    truncated = true;
                    break;
                }
                let mut cells = Vec::with_capacity(col_count);
                for idx in 0..col_count {
                    let cell = match row.get_ref(idx) {
                        Ok(val) => decode_duckdb_value(val),
                        Err(_) => CellValue::Null,
                    };
                    cells.push(cell);
                }
                rows.push(cells);
            }

            Ok(QueryResult {
                columns,
                rows,
                rows_affected: None,
                elapsed_ms: start.elapsed().as_millis() as u64,
                truncated,
                messages: Vec::new(),
            })
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let qname = if schema.is_empty() || schema == "main" {
            quote_ident(table)
        } else {
            format!("{}.{}", quote_ident(schema), quote_ident(table))
        };
        let sql = format!("SELECT * FROM {qname} LIMIT {limit};");
        self.execute_query(&sql, limit).await
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    async fn open_session(&self) -> Result<Option<Arc<dyn DatabaseDriver>>, DbError> {
        let conn = Arc::clone(&self.conn);
        let cloned = tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::ConnectionFailed("DuckDB mutex poisoned".to_string()))?;
            guard
                .try_clone()
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))
        })
        .await
        .map_err(|e| DbError::ConnectionFailed(e.to_string()))??;
        let interrupt = cloned.interrupt_handle();
        Ok(Some(Arc::new(Self {
            label: self.label.clone(),
            read_only: self.read_only,
            conn: Arc::new(Mutex::new(cloned)),
            interrupt,
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            live_subscribers: new_live_subscribers(),
        })))
    }

    async fn begin_transaction(&self) -> Result<(), DbError> {
        if self.in_manual_tx.load(Ordering::SeqCst) {
            return Ok(());
        }
        let conn = Arc::clone(&self.conn);
        let in_tx = Arc::clone(&self.in_manual_tx);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;
            guard
                .execute_batch("BEGIN TRANSACTION")
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            in_tx.store(true, Ordering::SeqCst);
            Ok(())
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn commit_transaction(&self) -> Result<(), DbError> {
        let conn = Arc::clone(&self.conn);
        let in_tx = Arc::clone(&self.in_manual_tx);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;
            let res = guard
                .execute_batch("COMMIT")
                .map_err(|e| DbError::QueryFailed(e.to_string()));
            in_tx.store(false, Ordering::SeqCst);
            res
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn rollback_transaction(&self) -> Result<(), DbError> {
        let conn = Arc::clone(&self.conn);
        let in_tx = Arc::clone(&self.in_manual_tx);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;
            let res = guard
                .execute_batch("ROLLBACK")
                .map_err(|e| DbError::QueryFailed(e.to_string()));
            in_tx.store(false, Ordering::SeqCst);
            res
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if statements.is_empty() {
            return Ok(0);
        }
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(statements[0].clone()));
        }

        let conn = Arc::clone(&self.conn);
        let stmts = statements.to_vec();
        let already_in_tx = self.in_manual_tx.load(Ordering::SeqCst);

        tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("DuckDB mutex poisoned".to_string()))?;
            if already_in_tx {
                let mut total = 0u64;
                for sql in &stmts {
                    let n = guard
                        .execute(sql, [])
                        .map_err(|e| DbError::QueryFailed(e.to_string()))?
                        as u64;
                    total += n;
                }
                Ok(total)
            } else {
                let tx = guard
                    .transaction()
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let mut total = 0u64;
                for sql in &stmts {
                    let n = tx
                        .execute(sql, [])
                        .map_err(|e| DbError::QueryFailed(e.to_string()))?
                        as u64;
                    total += n;
                }
                tx.commit()
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                Ok(total)
            }
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }
}

fn decode_duckdb_value(val: ValueRef<'_>) -> CellValue {
    match val {
        ValueRef::Null => CellValue::Null,
        ValueRef::Boolean(b) => CellValue::Bool(b),
        ValueRef::TinyInt(v) => CellValue::Int(i64::from(v)),
        ValueRef::SmallInt(v) => CellValue::Int(i64::from(v)),
        ValueRef::Int(v) => CellValue::Int(i64::from(v)),
        ValueRef::BigInt(v) => CellValue::Int(v),
        ValueRef::UTinyInt(v) => CellValue::Int(i64::from(v)),
        ValueRef::USmallInt(v) => CellValue::Int(i64::from(v)),
        ValueRef::UInt(v) => CellValue::Int(i64::from(v)),
        ValueRef::UBigInt(v) => match i64::try_from(v) {
            Ok(i) => CellValue::Int(i),
            Err(_) => CellValue::Decimal(Arc::from(v.to_string())),
        },
        ValueRef::HugeInt(v) => CellValue::Decimal(Arc::from(v.to_string())),
        ValueRef::UHugeInt(v) => CellValue::Decimal(Arc::from(v.to_string())),
        ValueRef::Float(v) => CellValue::Float(f64::from(v)),
        ValueRef::Double(v) => CellValue::Float(v),
        ValueRef::Decimal(d) => CellValue::Decimal(Arc::from(d.to_string())),
        ValueRef::Text(bytes) => {
            CellValue::Text(Arc::from(String::from_utf8_lossy(bytes).as_ref()))
        }
        ValueRef::Blob(bytes) => CellValue::Bytes(Arc::from(bytes)),
        other => CellValue::Text(Arc::from(format!("{other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn duckdb_in_memory_and_csv_analytics_work() {
        let cfg = ConnectionConfig::duckdb_memory("DuckDB Analytics");
        let driver = DuckDbDriver::connect(&cfg).unwrap();
        driver.test_connection().await.unwrap();

        driver
            .execute_transaction(&[
                "CREATE TABLE metrics (service VARCHAR, p99 DOUBLE);".to_string(),
                "INSERT INTO metrics VALUES ('edge', 3.4), ('billing', 12.1);".to_string(),
            ])
            .await
            .unwrap();

        let schemas = driver.load_schema().await.unwrap();
        assert!(
            schemas
                .iter()
                .any(|s| s.tables.iter().any(|t| t.name == "metrics"))
        );

        let res = driver
            .execute_query("SELECT service, p99 FROM metrics ORDER BY p99 ASC;", 100)
            .await
            .unwrap();
        assert_eq!(res.rows.len(), 2);
        assert_eq!(res.rows[0][0].display_text(), "edge");
    }

    #[tokio::test]
    async fn duckdb_manual_transaction_rollback_and_commit() {
        let cfg = ConnectionConfig::duckdb_memory("DuckDB Tx");
        let driver = DuckDbDriver::connect(&cfg).unwrap();
        assert!(driver.supports_transactions());

        driver
            .execute_query("CREATE TABLE items (id INT, name VARCHAR);", 10)
            .await
            .unwrap();

        driver.begin_transaction().await.unwrap();
        driver
            .execute_transaction(&["INSERT INTO items VALUES (1, 'temp');".to_string()])
            .await
            .unwrap();
        driver.rollback_transaction().await.unwrap();
        let after_rb = driver
            .execute_query("SELECT COUNT(*) FROM items;", 10)
            .await
            .unwrap();
        assert_eq!(after_rb.rows[0][0].display_text(), "0");

        driver.begin_transaction().await.unwrap();
        driver
            .execute_transaction(&["INSERT INTO items VALUES (2, 'kept');".to_string()])
            .await
            .unwrap();
        driver.commit_transaction().await.unwrap();
        let after_commit = driver
            .execute_query("SELECT name FROM items WHERE id = 2;", 10)
            .await
            .unwrap();
        assert_eq!(after_commit.rows[0][0].display_text(), "kept");
    }

    #[tokio::test]
    async fn duckdb_wrong_target_and_file_backed_read_only() {
        let wrong = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            DuckDbDriver::connect(&wrong),
            Err(DbError::InvalidConfig(_))
        ));

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("analytics.duckdb");
        let rw =
            DuckDbDriver::connect(&ConnectionConfig::duckdb_file("Duck RW", &db_path)).unwrap();
        assert_eq!(rw.engine(), EngineKind::DuckDb);
        assert_eq!(rw.label(), "Duck RW");
        assert!(!rw.is_read_only());

        rw.execute_transaction(&[
            "CREATE TABLE events (id INT, label VARCHAR);".into(),
            "INSERT INTO events VALUES (1, 'boot');".into(),
        ])
        .await
        .unwrap();
        drop(rw);

        let mut ro_cfg = ConnectionConfig::duckdb_file("Duck RO", &db_path);
        ro_cfg.read_only = true;
        let ro = DuckDbDriver::connect(&ro_cfg).unwrap();
        assert!(ro.is_read_only());

        let rows = ro
            .execute_query("SELECT label FROM events;", 10)
            .await
            .unwrap();
        assert_eq!(rows.rows[0][0], CellValue::Text("boot".into()));

        assert!(matches!(
            ro.execute_query("INSERT INTO events VALUES (2, 'no');", 10)
                .await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert!(matches!(
            ro.execute_transaction(&["DELETE FROM events;".into()])
                .await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert_eq!(ro.execute_transaction(&[]).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn duckdb_schema_ddl_active_schema_preview_truncation_and_tx_rollback() {
        let driver =
            DuckDbDriver::connect(&ConnectionConfig::duckdb_memory("Duck Comprehensive")).unwrap();
        let rx = driver.subscribe_server_messages().unwrap();

        // Empty query
        assert!(
            driver
                .execute_query("   ", 10)
                .await
                .unwrap()
                .rows
                .is_empty()
        );

        // Create schema, table, index, view, sequence
        driver
            .execute_transaction(&[
                "CREATE SCHEMA analytics;".into(),
                "CREATE TABLE main.items (id INT, name VARCHAR);".into(),
                "INSERT INTO main.items VALUES (1, 'a'), (2, 'b'), (3, 'c');".into(),
                "CREATE INDEX idx_items_id ON main.items(id);".into(),
                "CREATE VIEW main.v_items AS SELECT id, name FROM main.items;".into(),
                "CREATE SEQUENCE main.seq_items START 1;".into(),
                "CREATE TABLE analytics.metrics (k VARCHAR, v INT);".into(),
                "INSERT INTO analytics.metrics VALUES ('qps', 100);".into(),
            ])
            .await
            .unwrap();

        // DDL/command execution (e.g. CREATE SCHEMA / SET)
        let cmd_res = driver
            .execute_query("CREATE SCHEMA IF NOT EXISTS scratch_cmd;", 10)
            .await
            .unwrap();
        assert!(cmd_res.rows.is_empty());
        if !cmd_res.messages.is_empty() {
            assert!(cmd_res.messages[0].contains("[DUCKDB]"));
            assert_eq!(rx.try_recv().unwrap(), cmd_res.messages[0]);
        }

        // Schema load picks up view, index, sequence, and custom schema
        let schemas = driver.load_schema().await.unwrap();
        let main_schema = schemas.iter().find(|s| s.name == "main").unwrap();
        let items_tbl = main_schema
            .tables
            .iter()
            .find(|t| t.name == "items")
            .unwrap();
        assert!(items_tbl.indexes.iter().any(|ix| ix.name == "idx_items_id"));
        assert!(
            main_schema
                .tables
                .iter()
                .any(|t| t.name == "v_items" && t.kind == TableKind::View)
        );
        assert!(main_schema.sequences.iter().any(|s| s.name == "seq_items"));

        // set_active_schema empty (no-op) & non-empty
        driver.set_active_schema("   ").await.unwrap();
        driver.set_active_schema("analytics").await.unwrap();
        let active_q = driver
            .execute_query("SELECT k FROM metrics;", 10)
            .await
            .unwrap();
        assert_eq!(active_q.rows[0][0], CellValue::Text("qps".into()));
        driver.set_active_schema("main").await.unwrap();

        // load_object_ddl for VIEW, INDEX, SEQUENCE, unsupported kind, missing
        let v_ddl = driver
            .load_object_ddl("main", "v_items", "view")
            .await
            .unwrap();
        assert!(v_ddl.to_uppercase().contains("CREATE VIEW"));
        let ix_ddl = driver
            .load_object_ddl("main", "idx_items_id", "INDEX")
            .await
            .unwrap();
        assert!(ix_ddl.to_uppercase().contains("CREATE INDEX"));
        let sq_ddl = driver
            .load_object_ddl("main", "seq_items", "SEQUENCE")
            .await
            .unwrap();
        assert!(sq_ddl.to_uppercase().contains("CREATE SEQUENCE"));
        let other_ddl = driver
            .load_object_ddl("main", "items", "TABLE")
            .await
            .unwrap();
        assert!(other_ddl.contains("DDL unavailable"));
        let missing_ddl = driver
            .load_object_ddl("main", "nope", "VIEW")
            .await
            .unwrap();
        assert!(missing_ddl.contains("No DDL found"));

        // preview_table on main vs custom schema & max_rows truncation
        let prev_main = driver.preview_table("main", "items", 2).await.unwrap();
        assert_eq!(prev_main.rows.len(), 2);
        let prev_custom = driver
            .preview_table("analytics", "metrics", 10)
            .await
            .unwrap();
        assert_eq!(prev_custom.rows.len(), 1);
        let trunc = driver
            .execute_query("SELECT id FROM main.items ORDER BY id;", 2)
            .await
            .unwrap();
        assert!(trunc.truncated);
        assert_eq!(trunc.rows.len(), 2);

        // Failing standalone execute_transaction rolls back
        let err = driver
            .execute_transaction(&[
                "INSERT INTO main.items VALUES (99, 'temp');".into(),
                "INSERT INTO missing_table VALUES (1);".into(),
            ])
            .await;
        assert!(err.is_err());
        let count_after = driver
            .execute_query("SELECT COUNT(*) FROM main.items;", 10)
            .await
            .unwrap();
        assert_eq!(count_after.rows[0][0], CellValue::Int(3));

        // Failing execute_transaction inside manual tx + idempotent begin_transaction
        driver.begin_transaction().await.unwrap();
        driver.begin_transaction().await.unwrap(); // idempotent
        assert!(
            driver
                .execute_transaction(&["INSERT INTO missing_table VALUES (1);".into()])
                .await
                .is_err()
        );
        driver.rollback_transaction().await.unwrap();
    }

    #[tokio::test]
    async fn duckdb_decodes_all_supported_sql_types() {
        let driver = DuckDbDriver::connect(&ConnectionConfig::duckdb_memory("Duck Types")).unwrap();

        let sql = "\
            SELECT \
                TRUE::BOOLEAN AS c_bool, \
                (-5)::TINYINT AS c_ti, \
                (-300)::SMALLINT AS c_si, \
                (-70000)::INTEGER AS c_i, \
                (-9000000000)::BIGINT AS c_bi, \
                5::UTINYINT AS c_uti, \
                500::USMALLINT AS c_usi, \
                50000::UINTEGER AS c_ui, \
                42::UBIGINT AS c_ubi_fit, \
                18446744073709551615::UBIGINT AS c_ubi_big, \
                170141183460469231731687303715884105727::HUGEINT AS c_hi, \
                340282366920938463463374607431768211455::UHUGEINT AS c_uhi, \
                1.5::FLOAT AS c_flt, \
                2.25::DOUBLE AS c_dbl, \
                123.45::DECIMAL(10, 2) AS c_dec, \
                'hello'::VARCHAR AS c_txt, \
                '\\xDE\\xAD'::BLOB AS c_blob, \
                DATE '2026-12-06' AS c_date, \
                TIMESTAMP '2026-12-06 12:34:56' AS c_ts, \
                NULL AS c_null;";

        let res = driver.execute_query(sql, 10).await.unwrap();
        assert_eq!(res.rows.len(), 1);
        let r = &res.rows[0];
        assert_eq!(r[0], CellValue::Bool(true));
        assert_eq!(r[1], CellValue::Int(-5));
        assert_eq!(r[2], CellValue::Int(-300));
        assert_eq!(r[3], CellValue::Int(-70000));
        assert_eq!(r[4], CellValue::Int(-9000000000));
        assert_eq!(r[5], CellValue::Int(5));
        assert_eq!(r[6], CellValue::Int(500));
        assert_eq!(r[7], CellValue::Int(50000));
        assert_eq!(r[8], CellValue::Int(42));
        assert_eq!(r[9], CellValue::Decimal("18446744073709551615".into()));
        assert!(matches!(r[10], CellValue::Decimal(_)));
        assert!(matches!(r[11], CellValue::Decimal(_)));
        assert_eq!(r[12], CellValue::Float(1.5));
        assert_eq!(r[13], CellValue::Float(2.25));
        assert_eq!(r[14], CellValue::Decimal("123.45".into()));
        assert_eq!(r[15], CellValue::Text("hello".into()));
        assert_eq!(r[16], CellValue::Bytes(vec![0xDE, 0xAD].into()));
        assert!(matches!(r[17], CellValue::Text(_))); // DATE fallback branch
        assert!(matches!(r[18], CellValue::Text(_))); // TIMESTAMP fallback branch
        assert_eq!(r[19], CellValue::Null);
    }

    #[tokio::test]
    async fn duckdb_open_session_creates_independent_handle() {
        let drv = DuckDbDriver::connect(&ConnectionConfig::duckdb_memory("sess")).unwrap();
        drv.execute_query("CREATE TABLE s_items (id INT);", 10)
            .await
            .unwrap();
        let session = drv.open_session().await.unwrap().expect("duckdb session");
        session
            .execute_query("INSERT INTO s_items VALUES (7);", 10)
            .await
            .unwrap();
        let res = drv
            .execute_query("SELECT id FROM s_items;", 10)
            .await
            .unwrap();
        assert_eq!(res.rows.len(), 1);
        assert_eq!(res.rows[0][0].display_text(), "7");
    }

    #[tokio::test]
    async fn duckdb_cancel_handle_exists_and_works() {
        let drv = DuckDbDriver::connect(&ConnectionConfig::duckdb_memory("cancel")).unwrap();
        let cancel = drv.cancel_handle().expect("duckdb cancel handle");
        cancel.cancel();
        let res = drv.execute_query("SELECT 1;", 10).await.unwrap();
        assert_eq!(res.rows[0][0].display_text(), "1");
    }
}
