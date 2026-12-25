use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use opengrip_core::{
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, ForeignKeyInfo, IndexInfo, QueryResult, SchemaInfo,
    SequenceInfo, TableInfo, TableKind, TriggerInfo,
};
use opengrip_sql::analyze_sql;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub struct SqliteDriver {
    label: String,
    read_only: bool,
    file_path: Option<std::path::PathBuf>,
    conn: Arc<Mutex<Connection>>,
    interrupt: Arc<rusqlite::InterruptHandle>,
    in_manual_tx: Arc<AtomicBool>,
    live_subscribers: LiveMessageSubscribers,
}

impl SqliteDriver {
    pub fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (path, in_memory) = match &config.target {
            ConnectionTarget::Sqlite { path, in_memory } => (path, *in_memory),
            _ => {
                return Err(DbError::InvalidConfig(
                    "Expected SQLite connection config".to_string(),
                ));
            }
        };

        let conn = if in_memory {
            Connection::open_in_memory().map_err(|e| DbError::ConnectionFailed(e.to_string()))?
        } else if config.read_only {
            Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?
        } else {
            Connection::open(path).map_err(|e| DbError::ConnectionFailed(e.to_string()))?
        };

        if config.read_only {
            let _ = conn.execute_batch("PRAGMA query_only = ON;");
        }
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));

        let interrupt = Arc::new(conn.get_interrupt_handle());

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            file_path: (!in_memory).then(|| path.clone()),
            conn: Arc::new(Mutex::new(conn)),
            interrupt,
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            live_subscribers: new_live_subscribers(),
        })
    }

    /// Creates an in-memory SQLite database pre-populated with realistic sample tables.
    pub fn demo() -> Result<Self, DbError> {
        let cfg = ConnectionConfig::demo_sqlite();
        let driver = Self::connect(&cfg)?;
        {
            let conn = driver
                .conn
                .lock()
                .map_err(|_| DbError::ConnectionFailed("SQLite mutex poisoned".to_string()))?;
            conn.execute_batch(DEMO_SEED_SQL)
                .map_err(|e| DbError::ConnectionFailed(format!("Failed to seed demo DB: {e}")))?;
        }
        Ok(driver)
    }
}

#[async_trait]
impl DatabaseDriver for SqliteDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::Sqlite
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

    async fn open_session(&self) -> Result<Option<Arc<dyn DatabaseDriver>>, DbError> {
        let Some(ref path) = self.file_path else {
            return Ok(None);
        };
        let path_owned = path.clone();
        let read_only = self.read_only;
        let label = self.label.clone();
        let conn = tokio::task::spawn_blocking(move || {
            let c = if read_only {
                Connection::open_with_flags(
                    &path_owned,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
            } else {
                Connection::open(&path_owned)
            }
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
            if read_only {
                let _ = c.execute_batch("PRAGMA query_only = ON;");
            }
            let _ = c.busy_timeout(std::time::Duration::from_secs(5));
            Ok::<_, DbError>(c)
        })
        .await
        .map_err(|e| DbError::ConnectionFailed(e.to_string()))??;
        let interrupt = Arc::new(conn.get_interrupt_handle());
        Ok(Some(Arc::new(Self {
            label,
            read_only,
            file_path: Some(path.clone()),
            conn: Arc::new(Mutex::new(conn)),
            interrupt,
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            live_subscribers: new_live_subscribers(),
        })))
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::ConnectionFailed("Mutex poisoned".to_string()))?;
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
                .map_err(|_| DbError::QueryFailed("Mutex poisoned".to_string()))?;

            let mut stmt = guard
                .prepare(
                    "SELECT name, type FROM sqlite_master
                     WHERE type IN ('table', 'view')
                       AND name NOT LIKE 'sqlite_%'
                     ORDER BY type ASC, name ASC",
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let table_entries: Vec<(String, String)> = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(|e| DbError::QueryFailed(e.to_string()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            let mut tables = Vec::with_capacity(table_entries.len());
            for (name, kind_str) in table_entries {
                let kind = if kind_str == "view" {
                    TableKind::View
                } else {
                    TableKind::Table
                };

                let quoted = quote_sqlite_ident(&name);
                let mut col_stmt = guard
                    .prepare(&format!("PRAGMA table_info({quoted})"))
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;

                let columns: Vec<ColumnInfo> = col_stmt
                    .query_map([], |row| {
                        let col_name: String = row.get(1)?;
                        let data_type: String = row.get::<_, String>(2).unwrap_or_default();
                        let not_null: i64 = row.get(3)?;
                        let default_value: Option<String> = row.get(4)?;
                        let pk: i64 = row.get(5)?;
                        Ok(ColumnInfo {
                            name: col_name,
                            data_type: if data_type.is_empty() {
                                "ANY".to_string()
                            } else {
                                data_type
                            },
                            nullable: not_null == 0,
                            is_primary_key: pk > 0,
                            default_value,
                            comment: None,
                            enum_values: Vec::new(),
                        })
                    })
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;

                let foreign_keys: Vec<ForeignKeyInfo> = if kind == TableKind::Table {
                    guard
                        .prepare(&format!("PRAGMA foreign_key_list({quoted})"))
                        .and_then(|mut fk_stmt| {
                            let mapped = fk_stmt.query_map([], |row| {
                                Ok(ForeignKeyInfo {
                                    target_schema: "main".to_string(),
                                    target_table: row.get::<_, String>(2)?,
                                    column: row.get::<_, String>(3)?,
                                    target_column: row.get::<_, String>(4)?,
                                })
                            })?;
                            mapped.collect::<Result<Vec<_>, _>>()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };

                let indexes: Vec<IndexInfo> = if kind == TableKind::Table {
                    guard
                        .prepare(&format!("PRAGMA index_list({quoted})"))
                        .and_then(|mut idx_stmt| {
                            let idx_rows: Vec<(String, i64, String)> = idx_stmt
                                .query_map([], |row| {
                                    Ok((
                                        row.get::<_, String>(1)?,
                                        row.get::<_, i64>(2)?,
                                        row.get::<_, String>(3).unwrap_or_default(),
                                    ))
                                })?
                                .collect::<Result<Vec<_>, _>>()?;
                            let mut out = Vec::with_capacity(idx_rows.len());
                            for (idx_name, unique_flag, origin) in idx_rows {
                                let idx_q = quote_sqlite_ident(&idx_name);
                                let idx_cols: Vec<String> = guard
                                    .prepare(&format!("PRAGMA index_info({idx_q})"))
                                    .and_then(|mut col_s| {
                                        let mapped = col_s.query_map([], |r| {
                                            Ok(r.get::<_, Option<String>>(2)?.unwrap_or_default())
                                        })?;
                                        mapped.collect::<Result<Vec<_>, _>>()
                                    })
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter(|c| !c.is_empty())
                                    .collect();
                                out.push(IndexInfo {
                                    name: idx_name,
                                    columns: idx_cols,
                                    is_unique: unique_flag != 0,
                                    is_primary: origin.eq_ignore_ascii_case("pk"),
                                });
                            }
                            Ok(out)
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };

                let triggers: Vec<TriggerInfo> = if kind == TableKind::Table {
                    guard
                        .prepare(
                            "SELECT name, COALESCE(sql, '') FROM sqlite_master
                             WHERE type = 'trigger' AND tbl_name = ?1
                             ORDER BY name ASC",
                        )
                        .and_then(|mut trg_stmt| {
                            let mapped = trg_stmt.query_map([&name], |row| {
                                let tname: String = row.get(0)?;
                                let tsql: String = row.get(1)?;
                                let (timing, event) = parse_sqlite_trigger_meta(&tsql);
                                Ok(TriggerInfo {
                                    name: tname,
                                    timing,
                                    event,
                                })
                            })?;
                            mapped.collect::<Result<Vec<_>, _>>()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };

                let row_estimate = if kind == TableKind::Table {
                    guard
                        .query_row(&format!("SELECT COUNT(*) FROM {quoted}"), [], |r| {
                            r.get::<_, i64>(0)
                        })
                        .ok()
                } else {
                    None
                };

                tables.push(TableInfo {
                    schema: "main".to_string(),
                    name,
                    kind,
                    columns,
                    foreign_keys,
                    indexes,
                    triggers,
                    row_estimate,
                    comment: None,
                    check_constraints: Vec::new(),
                });
            }

            let sequences: Vec<SequenceInfo> = guard
                .prepare("SELECT name FROM sqlite_sequence ORDER BY name ASC")
                .and_then(|mut s| {
                    let mapped = s.query_map([], |row| {
                        Ok(SequenceInfo {
                            name: row.get::<_, String>(0)?,
                        })
                    })?;
                    mapped.collect::<Result<Vec<_>, _>>()
                })
                .unwrap_or_default();

            Ok(vec![SchemaInfo {
                name: "main".to_string(),
                tables: tables.into(),
                routines: Vec::new().into(),
                sequences: sequences.into(),
            }])
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn load_object_ddl(
        &self,
        _schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        let conn = Arc::clone(&self.conn);
        let obj_name = name.to_string();
        let obj_kind = kind.to_ascii_lowercase();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Mutex poisoned".to_string()))?;
            if obj_kind == "sequence" {
                let seq: Option<i64> = guard
                    .query_row(
                        "SELECT seq FROM sqlite_sequence WHERE name = ?1",
                        [&obj_name],
                        |r| r.get(0),
                    )
                    .ok();
                return Ok(format!(
                    "-- SQLite AUTOINCREMENT sequence for table `{obj_name}`\n-- Current value: {}",
                    seq.map(|v| v.to_string())
                        .unwrap_or_else(|| "0".to_string())
                ));
            }
            let sql_opt: Option<String> = guard
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE name = ?1 AND lower(type) = ?2",
                    [&obj_name, &obj_kind],
                    |r| r.get(0),
                )
                .ok()
                .flatten();
            Ok(sql_opt.map(|s| format!("{s};")).unwrap_or_else(|| {
                format!("-- No DDL stored in sqlite_master for {obj_kind} {obj_name}")
            }))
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
            let analysis = analyze_sql(trimmed, EngineKind::Sqlite);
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
                .map_err(|_| DbError::QueryFailed("Mutex poisoned".to_string()))?;

            let mut stmt = guard.prepare(&sql_owned).map_err(map_sqlite_err)?;
            let col_count = stmt.column_count();

            if col_count == 0 {
                let affected = stmt.execute([]).map_err(map_sqlite_err)? as u64;
                let elapsed = start.elapsed().as_millis() as u64;
                let last_id = guard.last_insert_rowid();
                let mut messages = Vec::new();
                let upper = sql_owned.trim_start().to_ascii_uppercase();
                let detail = if upper.starts_with("INSERT") && last_id > 0 {
                    format!(
                        "[SQLITE] {affected} row(s) affected · last_insert_rowid={last_id} · {elapsed} ms"
                    )
                } else {
                    format!("[SQLITE] Command completed ({affected} row(s) affected · {elapsed} ms)")
                };
                messages.push(emit_live_message(&live_subscribers, detail));
                return Ok(QueryResult::command_ok(affected, elapsed).with_messages(messages));
            }

            let columns: Vec<ColumnMeta> = stmt
                .column_names()
                .into_iter()
                .map(|name| ColumnMeta {
                    name: name.to_string(),
                    type_name: "SQLITE".to_string(),
                    nullable: None,
                })
                .collect();

            let mut rows_cursor = stmt.query([]).map_err(map_sqlite_err)?;
            let mut rows = Vec::with_capacity(max_rows.min(1024));
            let mut truncated = false;

            while let Some(row) = rows_cursor.next().map_err(map_sqlite_err)? {
                if rows.len() >= max_rows {
                    truncated = true;
                    break;
                }
                let mut cells = Vec::with_capacity(col_count);
                for i in 0..col_count {
                    let val = match row.get_ref(i).map_err(map_sqlite_err)? {
                        ValueRef::Null => CellValue::Null,
                        ValueRef::Integer(v) => CellValue::Int(v),
                        ValueRef::Real(v) => CellValue::Float(v),
                        ValueRef::Text(bytes) => {
                            CellValue::Text(Arc::from(String::from_utf8_lossy(bytes).as_ref()))
                        }
                        ValueRef::Blob(bytes) => CellValue::Bytes(Arc::from(bytes)),
                    };
                    cells.push(val);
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
        _schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let quoted = quote_sqlite_ident(table);
        let sql = format!("SELECT * FROM {quoted} LIMIT {limit};");
        self.execute_query(&sql, limit).await
    }

    fn supports_transactions(&self) -> bool {
        true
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
                .map_err(|_| DbError::QueryFailed("Mutex poisoned".to_string()))?;
            guard.execute_batch("BEGIN").map_err(map_sqlite_err)?;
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
                .map_err(|_| DbError::QueryFailed("Mutex poisoned".to_string()))?;
            let res = guard.execute_batch("COMMIT").map_err(map_sqlite_err);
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
                .map_err(|_| DbError::QueryFailed("Mutex poisoned".to_string()))?;
            let res = guard.execute_batch("ROLLBACK").map_err(map_sqlite_err);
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
                .map_err(|_| DbError::QueryFailed("Mutex poisoned".to_string()))?;
            if already_in_tx {
                guard
                    .execute_batch("SAVEPOINT opengrip_apply")
                    .map_err(map_sqlite_err)?;
                let mut total_affected = 0u64;
                for sql in &stmts {
                    match guard.execute(sql, []) {
                        Ok(affected) => total_affected += affected as u64,
                        Err(err) => {
                            let _ = guard.execute_batch(
                                "ROLLBACK TO SAVEPOINT opengrip_apply; RELEASE SAVEPOINT opengrip_apply;",
                            );
                            return Err(map_sqlite_err(err));
                        }
                    }
                }
                guard
                    .execute_batch("RELEASE SAVEPOINT opengrip_apply")
                    .map_err(map_sqlite_err)?;
                Ok(total_affected)
            } else {
                let tx = guard.transaction().map_err(map_sqlite_err)?;
                let mut total_affected = 0u64;
                for sql in &stmts {
                    let affected = tx.execute(sql, []).map_err(map_sqlite_err)? as u64;
                    total_affected += affected;
                }
                tx.commit().map_err(map_sqlite_err)?;
                Ok(total_affected)
            }
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }
}

fn quote_sqlite_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

fn map_sqlite_err(err: rusqlite::Error) -> DbError {
    if let rusqlite::Error::SqliteFailure(inner, _) = &err
        && inner.code == rusqlite::ErrorCode::OperationInterrupted
    {
        return DbError::Cancelled;
    }
    DbError::QueryFailed(err.to_string())
}

const DEMO_SEED_SQL: &str = r#"
CREATE TABLE organizations (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    plan TEXT NOT NULL,
    seats INTEGER NOT NULL DEFAULT 5,
    created_at TEXT NOT NULL
);

CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    org_id INTEGER NOT NULL REFERENCES organizations(id),
    email TEXT NOT NULL UNIQUE,
    full_name TEXT NOT NULL,
    role TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    last_login_at TEXT
);

CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    org_id INTEGER NOT NULL REFERENCES organizations(id),
    slug TEXT NOT NULL,
    language TEXT NOT NULL,
    monthly_requests INTEGER NOT NULL,
    p99_latency_ms REAL NOT NULL,
    status TEXT NOT NULL
);

CREATE TABLE deployments (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id),
    version TEXT NOT NULL,
    region TEXT NOT NULL,
    deployed_by INTEGER NOT NULL REFERENCES users(id),
    duration_sec REAL NOT NULL,
    succeeded INTEGER NOT NULL,
    deployed_at TEXT NOT NULL
);

CREATE VIEW active_project_metrics AS
SELECT
    o.name AS organization,
    p.slug AS project,
    p.language,
    p.monthly_requests,
    p.p99_latency_ms,
    COUNT(d.id) AS total_deployments
FROM projects p
JOIN organizations o ON o.id = p.org_id
LEFT JOIN deployments d ON d.project_id = p.id
WHERE p.status = 'active'
GROUP BY p.id;

INSERT INTO organizations (id, name, plan, seats, created_at) VALUES
    (1, 'Acme Cloud', 'enterprise', 48, '2024-02-14T09:15:00Z'),
    (2, 'Ferris Labs', 'pro', 14, '2025-01-08T14:30:00Z'),
    (3, 'Nordic Data Co', 'pro', 22, '2025-06-21T11:00:00Z');

INSERT INTO users (id, org_id, email, full_name, role, active, last_login_at) VALUES
    (1, 1, 'elena@acme.dev', 'Elena Navarro', 'admin', 1, '2026-12-05T18:10:00Z'),
    (2, 1, 'marcus@acme.dev', 'Marcus Vance', 'engineer', 1, '2026-12-05T17:42:00Z'),
    (3, 2, 'sora@ferrislabs.io', 'Sora Takahashi', 'admin', 1, '2026-12-05T19:05:00Z'),
    (4, 2, 'liam@ferrislabs.io', 'Liam OConnor', 'engineer', 1, '2026-12-04T22:19:00Z'),
    (5, 3, 'freja@nordicdata.se', 'Freja Lindqvist', 'analyst', 1, '2026-12-05T16:50:00Z'),
    (6, 1, 'archived@acme.dev', 'Old Service Bot', 'bot', 0, NULL);

INSERT INTO projects (id, org_id, slug, language, monthly_requests, p99_latency_ms, status) VALUES
    (1, 1, 'edge-gateway', 'Rust', 84200000, 4.2, 'active'),
    (2, 1, 'billing-api', 'Go', 12400000, 18.7, 'active'),
    (3, 2, 'opengrip-sync', 'Rust', 31500000, 2.9, 'active'),
    (4, 2, 'query-planner', 'Rust', 9800000, 6.4, 'active'),
    (5, 3, 'telemetry-ingest', 'Rust', 156000000, 5.1, 'active'),
    (6, 3, 'legacy-etl', 'Python', 450000, 142.3, 'deprecated');

INSERT INTO deployments (id, project_id, version, region, deployed_by, duration_sec, succeeded, deployed_at) VALUES
    (1, 1, 'v2.14.0', 'eu-west-1', 1, 24.5, 1, '2026-12-03T10:12:00Z'),
    (2, 1, 'v2.14.1', 'us-east-1', 2, 21.8, 1, '2026-12-04T15:40:00Z'),
    (3, 2, 'v1.9.3', 'eu-west-1', 2, 38.2, 1, '2026-12-04T19:00:00Z'),
    (4, 3, 'v0.1.0', 'eu-central-1', 3, 12.1, 1, '2026-12-05T08:30:00Z'),
    (5, 3, 'v0.1.1', 'us-west-2', 4, 14.0, 0, '2026-12-05T11:15:00Z'),
    (6, 3, 'v0.1.2', 'us-west-2', 3, 11.4, 1, '2026-12-05T11:45:00Z'),
    (7, 5, 'v4.2.0', 'eu-north-1', 5, 19.6, 1, '2026-12-05T16:00:00Z');

CREATE INDEX idx_users_org_id ON users(org_id);
CREATE INDEX idx_projects_org_status ON projects(org_id, status);
CREATE INDEX idx_deployments_project_time ON deployments(project_id, deployed_at);

CREATE TRIGGER trg_deployments_audit
AFTER INSERT ON deployments
BEGIN
    SELECT 1;
END;
"#;

fn parse_sqlite_trigger_meta(sql: &str) -> (String, String) {
    let upper = sql.to_ascii_uppercase();
    let timing = if upper.contains("INSTEAD OF") {
        "INSTEAD OF"
    } else if upper.contains("BEFORE") {
        "BEFORE"
    } else {
        "AFTER"
    };
    let event = if upper.contains(" DELETE ") || upper.contains(" DELETE\n") {
        "DELETE"
    } else if upper.contains(" UPDATE ") || upper.contains(" UPDATE\n") {
        "UPDATE"
    } else {
        "INSERT"
    };
    (timing.to_string(), event.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn demo_sqlite_loads_schema_and_queries() {
        let driver = SqliteDriver::demo().unwrap();
        driver.test_connection().await.unwrap();

        let schemas = driver.load_schema().await.unwrap();
        assert_eq!(schemas.len(), 1);
        let users = schemas[0]
            .tables
            .iter()
            .find(|t| t.name == "users")
            .unwrap();
        assert!(users.indexes.iter().any(|ix| ix.name == "idx_users_org_id"));
        let deployments = schemas[0]
            .tables
            .iter()
            .find(|t| t.name == "deployments")
            .unwrap();
        assert!(
            deployments
                .triggers
                .iter()
                .any(|trg| trg.name == "trg_deployments_audit")
        );
        assert!(schemas[0].tables.iter().any(|t| t.name == "projects"));
        assert!(
            schemas[0]
                .tables
                .iter()
                .any(|t| t.name == "active_project_metrics" && t.kind == TableKind::View)
        );

        let result = driver
            .execute_query(
                "SELECT slug, language FROM projects ORDER BY id LIMIT 3;",
                100,
            )
            .await
            .unwrap();
        assert_eq!(result.columns.len(), 2);
        assert_eq!(result.rows.len(), 3);
        assert_eq!(result.rows[0][0].display_text(), "edge-gateway");
    }

    #[tokio::test]
    async fn sqlite_transaction_rolls_back_on_error_and_commits_on_success() {
        let driver = SqliteDriver::demo().unwrap();

        // Failing second statement must roll back the first update
        let bad = vec![
            "UPDATE organizations SET plan = 'broken' WHERE id = 1;".to_string(),
            "INSERT INTO nonexistent_table (x) VALUES (1);".to_string(),
        ];
        assert!(driver.execute_transaction(&bad).await.is_err());
        let check = driver
            .execute_query("SELECT plan FROM organizations WHERE id = 1;", 10)
            .await
            .unwrap();
        assert_eq!(check.rows[0][0].display_text(), "enterprise");

        // Valid batch commits atomically
        let good = vec!["UPDATE organizations SET seats = 64 WHERE id = 1;".to_string()];
        let affected = driver.execute_transaction(&good).await.unwrap();
        assert_eq!(affected, 1);
        let check2 = driver
            .execute_query("SELECT seats FROM organizations WHERE id = 1;", 10)
            .await
            .unwrap();
        assert_eq!(check2.rows[0][0].display_text(), "64");
    }

    #[tokio::test]
    async fn sqlite_manual_transaction_rollback_and_commit() {
        let driver = SqliteDriver::demo().unwrap();
        assert!(driver.supports_transactions());

        // Start manual tx, apply changes via savepoint, then rollback.
        driver.begin_transaction().await.unwrap();
        driver
            .execute_transaction(&[
                "UPDATE organizations SET plan = 'staged-plan' WHERE id = 1;".to_string(),
            ])
            .await
            .unwrap();
        let mid = driver
            .execute_query("SELECT plan FROM organizations WHERE id = 1;", 10)
            .await
            .unwrap();
        assert_eq!(mid.rows[0][0].display_text(), "staged-plan");

        driver.rollback_transaction().await.unwrap();
        let after_rb = driver
            .execute_query("SELECT plan FROM organizations WHERE id = 1;", 10)
            .await
            .unwrap();
        assert_eq!(after_rb.rows[0][0].display_text(), "enterprise");

        // Now start manual tx and commit.
        driver.begin_transaction().await.unwrap();
        driver
            .execute_transaction(&[
                "UPDATE organizations SET plan = 'committed-plan' WHERE id = 1;".to_string(),
            ])
            .await
            .unwrap();
        driver.commit_transaction().await.unwrap();
        let after_commit = driver
            .execute_query("SELECT plan FROM organizations WHERE id = 1;", 10)
            .await
            .unwrap();
        assert_eq!(after_commit.rows[0][0].display_text(), "committed-plan");
    }

    #[test]
    fn sqlite_helpers_quote_ident_and_parse_trigger_meta() {
        assert_eq!(quote_sqlite_ident("users"), "\"users\"");
        assert_eq!(quote_sqlite_ident("a\"b"), "\"a\"\"b\"");

        assert_eq!(
            parse_sqlite_trigger_meta("CREATE TRIGGER t BEFORE DELETE ON x BEGIN SELECT 1; END"),
            ("BEFORE".into(), "DELETE".into())
        );
        assert_eq!(
            parse_sqlite_trigger_meta("CREATE TRIGGER t BEFORE DELETE\nON x BEGIN SELECT 1; END"),
            ("BEFORE".into(), "DELETE".into())
        );
        assert_eq!(
            parse_sqlite_trigger_meta(
                "CREATE TRIGGER t INSTEAD OF UPDATE ON v BEGIN SELECT 1; END"
            ),
            ("INSTEAD OF".into(), "UPDATE".into())
        );
        assert_eq!(
            parse_sqlite_trigger_meta("CREATE TRIGGER t AFTER UPDATE\nON x BEGIN SELECT 1; END"),
            ("AFTER".into(), "UPDATE".into())
        );
        assert_eq!(
            parse_sqlite_trigger_meta("CREATE TRIGGER t AFTER INSERT ON x BEGIN SELECT 1; END"),
            ("AFTER".into(), "INSERT".into())
        );
    }

    #[tokio::test]
    async fn sqlite_wrong_target_and_file_backed_read_only() {
        let wrong = ConnectionConfig::postgres("pg", "localhost", 5432, "db", "u", "p");
        assert!(matches!(
            SqliteDriver::connect(&wrong),
            Err(DbError::InvalidConfig(_))
        ));

        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("test.sqlite");
        let rw_cfg = ConnectionConfig::sqlite_file("RW SQLite", &db_path);
        let rw = SqliteDriver::connect(&rw_cfg).unwrap();
        assert_eq!(rw.engine(), EngineKind::Sqlite);
        assert_eq!(rw.label(), "RW SQLite");
        assert!(!rw.is_read_only());

        rw.execute_transaction(&[
            "CREATE TABLE notes (id INTEGER PRIMARY KEY AUTOINCREMENT, body TEXT);".into(),
            "INSERT INTO notes (body) VALUES ('hello');".into(),
        ])
        .await
        .unwrap();
        drop(rw);

        let mut ro_cfg = ConnectionConfig::sqlite_file("RO SQLite", &db_path);
        ro_cfg.read_only = true;
        let ro = SqliteDriver::connect(&ro_cfg).unwrap();
        assert!(ro.is_read_only());

        let rows = ro
            .execute_query("SELECT body FROM notes;", 10)
            .await
            .unwrap();
        assert_eq!(rows.rows[0][0], CellValue::Text("hello".into()));

        assert!(matches!(
            ro.execute_query("INSERT INTO notes (body) VALUES ('blocked');", 10)
                .await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert!(matches!(
            ro.execute_transaction(&["DELETE FROM notes;".into()]).await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert_eq!(ro.execute_transaction(&[]).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn sqlite_ddl_preview_types_truncation_messages_and_savepoint_rollback() {
        let driver = SqliteDriver::demo().unwrap();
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

        // AUTOINCREMENT table -> populates sqlite_sequence
        let ddl_res = driver
            .execute_query(
                "CREATE TABLE \"odd\"\"tbl\" (id INTEGER PRIMARY KEY AUTOINCREMENT, b BLOB, r REAL, t TEXT);",
                10,
            )
            .await
            .unwrap();
        assert!(ddl_res.columns.is_empty());
        assert!(ddl_res.rows_affected.is_some());
        assert!(
            rx.try_recv()
                .unwrap()
                .contains("[SQLITE] Command completed")
        );

        let ins = driver
            .execute_query(
                "INSERT INTO \"odd\"\"tbl\" (b, r, t) VALUES (X'DEADBEEF', 3.5, 'ok'), (NULL, 1.25, NULL);",
                10,
            )
            .await
            .unwrap();
        assert_eq!(ins.rows_affected, Some(2));
        assert!(ins.messages[0].contains("last_insert_rowid="));
        assert_eq!(rx.try_recv().unwrap(), ins.messages[0]);

        // load_schema picks up sqlite_sequence
        let schemas = driver.load_schema().await.unwrap();
        assert!(schemas[0].sequences.iter().any(|s| s.name == "odd\"tbl"));

        // load_object_ddl for table, view, index, trigger, sequence, and missing object
        let tbl_ddl = driver
            .load_object_ddl("main", "users", "table")
            .await
            .unwrap();
        assert!(tbl_ddl.contains("CREATE TABLE users"));
        let view_ddl = driver
            .load_object_ddl("main", "active_project_metrics", "view")
            .await
            .unwrap();
        assert!(view_ddl.contains("CREATE VIEW active_project_metrics"));
        let idx_ddl = driver
            .load_object_ddl("main", "idx_users_org_id", "index")
            .await
            .unwrap();
        assert!(idx_ddl.contains("CREATE INDEX idx_users_org_id"));
        let trg_ddl = driver
            .load_object_ddl("main", "trg_deployments_audit", "trigger")
            .await
            .unwrap();
        assert!(trg_ddl.contains("CREATE TRIGGER trg_deployments_audit"));
        let seq_ddl = driver
            .load_object_ddl("main", "odd\"tbl", "sequence")
            .await
            .unwrap();
        assert!(seq_ddl.contains("Current value: 2"));
        let missing_ddl = driver
            .load_object_ddl("main", "does_not_exist", "table")
            .await
            .unwrap();
        assert!(missing_ddl.contains("No DDL stored"));

        // preview_table quotes identifier and decodes BLOB, REAL, NULL, INTEGER, TEXT
        let prev = driver.preview_table("main", "odd\"tbl", 10).await.unwrap();
        assert_eq!(prev.rows.len(), 2);
        assert_eq!(prev.rows[0][0], CellValue::Int(1));
        assert_eq!(
            prev.rows[0][1],
            CellValue::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF].into())
        );
        assert_eq!(prev.rows[0][2], CellValue::Float(3.5));
        assert_eq!(prev.rows[0][3], CellValue::Text("ok".into()));
        assert_eq!(prev.rows[1][1], CellValue::Null);
        assert_eq!(prev.rows[1][3], CellValue::Null);

        // max_rows truncation
        let trunc = driver
            .execute_query("SELECT id FROM deployments ORDER BY id;", 2)
            .await
            .unwrap();
        assert!(trunc.truncated);
        assert_eq!(trunc.rows.len(), 2);

        // Savepoint rollback inside manual transaction + idempotent begin_transaction
        driver.begin_transaction().await.unwrap();
        driver.begin_transaction().await.unwrap(); // idempotent
        let err = driver
            .execute_transaction(&[
                "UPDATE organizations SET plan = 'staged-bad' WHERE id = 1;".into(),
                "INSERT INTO missing_tbl VALUES (1);".into(),
            ])
            .await;
        assert!(err.is_err());
        let check = driver
            .execute_query("SELECT plan FROM organizations WHERE id = 1;", 5)
            .await
            .unwrap();
        assert_eq!(check.rows[0][0].display_text(), "enterprise");
        driver.rollback_transaction().await.unwrap();
    }

    #[tokio::test]
    async fn sqlite_cancel_handle_interrupts_running_query() {
        let driver = Arc::new(SqliteDriver::demo().unwrap());
        let cancel = driver.cancel_handle().unwrap();

        let drv_clone = Arc::clone(&driver);
        let query_task = tokio::spawn(async move {
            // Large recursive CTE that runs long enough to be interrupted cleanly.
            drv_clone
                .execute_query(
                    "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 50000000) SELECT SUM(x) FROM cnt;",
                    10,
                )
                .await
        });

        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        cancel.cancel();

        let res = query_task.await.unwrap();
        assert!(matches!(res, Err(DbError::Cancelled)));
    }

    #[tokio::test]
    async fn sqlite_open_session_isolates_file_db_transactions_and_skips_memory() {
        let mem = SqliteDriver::demo().unwrap();
        assert!(mem.open_session().await.unwrap().is_none());

        let tmp = std::env::temp_dir().join(format!(
            "opengrip_sqlite_session_{}.db",
            uuid::Uuid::new_v4()
        ));
        let path_str = tmp.to_string_lossy().to_string();
        let cfg = ConnectionConfig::sqlite_file("session-test", path_str.clone());
        let drv = SqliteDriver::connect(&cfg).unwrap();
        drv.execute_query(
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);",
            10,
        )
        .await
        .unwrap();
        let session = drv.open_session().await.unwrap().expect("file session");
        drv.begin_transaction().await.unwrap();
        drv.execute_query("INSERT INTO items VALUES (1, 'uncommitted');", 10)
            .await
            .unwrap();
        // Sibling session must not see uncommitted row from primary connection.
        let seen = session
            .execute_query("SELECT COUNT(*) FROM items;", 10)
            .await
            .unwrap();
        assert_eq!(seen.rows[0][0].display_text(), "0");
        drv.rollback_transaction().await.unwrap();
        let _ = std::fs::remove_file(tmp);
    }
}
