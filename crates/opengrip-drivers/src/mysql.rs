use crate::ssh::SshTunnel;
use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use mysql_async::prelude::*;
use mysql_async::{Conn, OptsBuilder, Pool, Row, SslOpts, TxOpts, Value};
use opengrip_core::{
    CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget, DatabaseDriver, DbError,
    EngineKind, ForeignKeyInfo, IndexInfo, QueryResult, RoutineInfo, SchemaInfo, SessionInfo,
    SslMode, TableInfo, TableKind, TriggerInfo, quote_ident_for,
};
use opengrip_sql::analyze_sql;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tokio::sync::Mutex as AsyncMutex;

pub struct MySqlDriver {
    label: String,
    read_only: bool,
    database: String,
    active_schema: RwLock<Option<String>>,
    pool: Pool,
    tx_conn: Arc<AsyncMutex<Option<Conn>>>,
    live_subscribers: LiveMessageSubscribers,
    _ssh_tunnel: Option<SshTunnel>,
}

impl MySqlDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        let (host, port, database, user, password, ssl_mode) = match &config.target {
            ConnectionTarget::MySql {
                host,
                port,
                database,
                user,
                password,
                ssl_mode,
            } => (host, *port, database, user, password, *ssl_mode),
            _ => {
                return Err(DbError::InvalidConfig(
                    "Expected MySQL connection config".to_string(),
                ));
            }
        };

        let (connect_host, connect_port, ssh_tunnel) = match &config.ssh_tunnel {
            Some(ssh) => {
                let tunnel = SshTunnel::start(ssh, host, port).await?;
                let local_port = tunnel.local_port();
                ("127.0.0.1".to_string(), local_port, Some(tunnel))
            }
            None => (host.clone(), port, None),
        };

        let mut opts = OptsBuilder::default()
            .ip_or_hostname(connect_host)
            .tcp_port(connect_port)
            .user(Some(user.clone()))
            .pass((!password.is_empty()).then(|| password.clone()))
            .db_name((!database.is_empty()).then(|| database.clone()));

        if ssl_mode == SslMode::Require {
            opts = opts.ssl_opts(Some(SslOpts::default()));
        }

        let pool = Pool::new(opts);
        // Verify connection immediately
        let mut conn = pool
            .get_conn()
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        let _: Option<i32> = conn
            .query_first("SELECT 1")
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        drop(conn);

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            database: database.clone(),
            active_schema: RwLock::new((!database.is_empty()).then(|| database.clone())),
            pool,
            tx_conn: Arc::new(AsyncMutex::new(None)),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: ssh_tunnel,
        })
    }
}

#[async_trait]
impl DatabaseDriver for MySqlDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::MySql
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
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        let _: Option<i32> = conn
            .query_first("SELECT 1")
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        Ok(())
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let db_filter = if self.database.is_empty() {
            "TABLE_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')"
                .to_string()
        } else {
            format!("TABLE_SCHEMA = '{}'", self.database.replace('\'', "''"))
        };

        let table_rows: Vec<(String, String, String, Option<i64>, Option<String>)> = conn
            .query(format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE, TABLE_ROWS, TABLE_COMMENT
                 FROM information_schema.tables
                 WHERE {db_filter}
                 ORDER BY TABLE_SCHEMA, TABLE_TYPE, TABLE_NAME"
            ))
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let col_rows: Vec<(
            String,
            String,
            String,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
        )> = conn
            .query(format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, COLUMN_COMMENT
                 FROM information_schema.columns
                 WHERE {db_filter}
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"
            ))
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let fk_rows: Vec<(String, String, String, String, String, String)> = conn
            .query(format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, REFERENCED_TABLE_SCHEMA, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME
                 FROM information_schema.KEY_COLUMN_USAGE
                 WHERE {db_filter} AND REFERENCED_TABLE_NAME IS NOT NULL"
            ))
            .await
            .unwrap_or_default();

        let mut cols_by_table: BTreeMap<(String, String), Vec<ColumnInfo>> = BTreeMap::new();
        for (schema, table, name, data_type, is_nullable, col_key, default_value, col_comment) in
            col_rows
        {
            cols_by_table
                .entry((schema, table))
                .or_default()
                .push(ColumnInfo {
                    name,
                    data_type,
                    nullable: is_nullable.eq_ignore_ascii_case("YES"),
                    is_primary_key: col_key.eq_ignore_ascii_case("PRI"),
                    default_value,
                    comment: col_comment.filter(|c| !c.trim().is_empty()),
                });
        }

        let mut fks_by_table: BTreeMap<(String, String), Vec<ForeignKeyInfo>> = BTreeMap::new();
        for (schema, table, column, target_schema, target_table, target_column) in fk_rows {
            fks_by_table
                .entry((schema, table))
                .or_default()
                .push(ForeignKeyInfo {
                    column,
                    target_schema,
                    target_table,
                    target_column,
                });
        }

        let idx_rows: Vec<(String, String, String, i64, String)> = conn
            .query(format!(
                "SELECT TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, NON_UNIQUE, COLUMN_NAME
                 FROM information_schema.statistics
                 WHERE {db_filter}
                 ORDER BY TABLE_SCHEMA, TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX"
            ))
            .await
            .unwrap_or_default();

        let mut idxs_by_table: BTreeMap<(String, String), Vec<IndexInfo>> = BTreeMap::new();
        for (schema, table, idx_name, non_unique, col_name) in idx_rows {
            let entry = idxs_by_table.entry((schema, table)).or_default();
            if let Some(existing) = entry.iter_mut().find(|ix| ix.name == idx_name) {
                existing.columns.push(col_name);
            } else {
                entry.push(IndexInfo {
                    is_primary: idx_name.eq_ignore_ascii_case("PRIMARY"),
                    is_unique: non_unique == 0,
                    name: idx_name,
                    columns: vec![col_name],
                });
            }
        }

        let trg_filter = if self.database.is_empty() {
            "TRIGGER_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')"
                .to_string()
        } else {
            format!("TRIGGER_SCHEMA = '{}'", self.database.replace('\'', "''"))
        };
        let trg_rows: Vec<(String, String, String, String, String)> = conn
            .query(format!(
                "SELECT TRIGGER_SCHEMA, EVENT_OBJECT_TABLE, TRIGGER_NAME, ACTION_TIMING, EVENT_MANIPULATION
                 FROM information_schema.triggers
                 WHERE {trg_filter}
                 ORDER BY TRIGGER_SCHEMA, EVENT_OBJECT_TABLE, TRIGGER_NAME"
            ))
            .await
            .unwrap_or_default();

        let mut trgs_by_table: BTreeMap<(String, String), Vec<TriggerInfo>> = BTreeMap::new();
        for (schema, table, name, timing, event) in trg_rows {
            trgs_by_table
                .entry((schema, table))
                .or_default()
                .push(TriggerInfo {
                    name,
                    timing,
                    event,
                });
        }

        let routine_filter = if self.database.is_empty() {
            "ROUTINE_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')"
                .to_string()
        } else {
            format!("ROUTINE_SCHEMA = '{}'", self.database.replace('\'', "''"))
        };
        let routine_rows: Vec<(String, String, String, Option<String>)> = conn
            .query(format!(
                "SELECT ROUTINE_SCHEMA, ROUTINE_NAME, ROUTINE_TYPE, DTD_IDENTIFIER
                 FROM information_schema.routines
                 WHERE {routine_filter}
                 ORDER BY ROUTINE_SCHEMA, ROUTINE_NAME"
            ))
            .await
            .unwrap_or_default();

        let mut routines_by_schema: BTreeMap<String, Vec<RoutineInfo>> = BTreeMap::new();
        for (schema, name, kind, return_type) in routine_rows {
            routines_by_schema
                .entry(schema)
                .or_default()
                .push(RoutineInfo {
                    name,
                    kind,
                    return_type,
                    arguments: String::new(),
                });
        }

        let mut schemas: BTreeMap<String, Vec<TableInfo>> = BTreeMap::new();
        for (schema, name, table_type, row_estimate, table_comment) in table_rows {
            let kind = if table_type.to_uppercase().contains("VIEW") {
                TableKind::View
            } else {
                TableKind::Table
            };
            let columns = cols_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            let foreign_keys = fks_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            let indexes = idxs_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();
            let triggers = trgs_by_table
                .remove(&(schema.clone(), name.clone()))
                .unwrap_or_default();

            schemas.entry(schema.clone()).or_default().push(TableInfo {
                schema,
                name,
                kind,
                columns,
                foreign_keys,
                indexes,
                triggers,
                row_estimate,
                comment: table_comment.filter(|c| !c.trim().is_empty() && c != "VIEW"),
            });
        }

        for schema_name in routines_by_schema.keys().cloned().collect::<Vec<_>>() {
            schemas.entry(schema_name).or_default();
        }

        Ok(schemas
            .into_iter()
            .map(|(name, tables)| SchemaInfo {
                routines: routines_by_schema.remove(&name).unwrap_or_default(),
                sequences: Vec::new(),
                name,
                tables,
            })
            .collect())
    }

    async fn set_active_schema(&self, schema: &str) -> Result<(), DbError> {
        let trimmed = schema.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let use_sql = format!("USE {}", quote_ident_for(trimmed, EngineKind::MySql));
        let mut tx_guard = self.tx_conn.lock().await;
        if let Some(conn) = tx_guard.as_mut() {
            conn.query_drop(&use_sql)
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        } else {
            drop(tx_guard);
            let mut conn = self
                .pool
                .get_conn()
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            conn.query_drop(&use_sql)
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        }
        if let Ok(mut guard) = self.active_schema.write() {
            *guard = Some(trimmed.to_string());
        }
        Ok(())
    }

    async fn load_object_ddl(
        &self,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> Result<String, DbError> {
        let upper = kind.to_ascii_uppercase();
        let qobj = if schema.is_empty() {
            quote_ident_for(name, EngineKind::MySql)
        } else {
            format!(
                "{}.{}",
                quote_ident_for(schema, EngineKind::MySql),
                quote_ident_for(name, EngineKind::MySql)
            )
        };
        let show_sql = match upper.as_str() {
            "VIEW" => format!("SHOW CREATE VIEW {qobj}"),
            "TRIGGER" => format!("SHOW CREATE TRIGGER {qobj}"),
            "FUNCTION" => format!("SHOW CREATE FUNCTION {qobj}"),
            "PROCEDURE" => format!("SHOW CREATE PROCEDURE {qobj}"),
            _ => {
                return Ok(format!(
                    "-- Use table DDL inspector for {upper} {schema}.{name}"
                ));
            }
        };
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let rows: Vec<Row> = conn.query(&show_sql).await.unwrap_or_default();
        if let Some(row) = rows.first() {
            let col_idx = if upper == "VIEW" { 1 } else { 2 };
            if let Some(ddl) = row.get::<String, usize>(col_idx) {
                return Ok(format!("{ddl};"));
            }
        }
        Ok(format!(
            "-- Could not retrieve DDL for {upper} {schema}.{name}"
        ))
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(QueryResult::empty(0));
        }

        if self.read_only {
            let analysis = analyze_sql(trimmed, EngineKind::MySql);
            if analysis.is_write {
                return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
            }
        }

        let start = Instant::now();
        let mut tx_guard = self.tx_conn.lock().await;
        if let Some(conn) = tx_guard.as_mut() {
            return run_mysql_query(conn, trimmed, max_rows, start, &self.live_subscribers).await;
        }
        drop(tx_guard);

        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let active_schema = self
            .active_schema
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(schema) = active_schema {
            let use_sql = format!("USE {}", quote_ident_for(&schema, EngineKind::MySql));
            let _ = conn.query_drop(&use_sql).await;
        }
        run_mysql_query(&mut conn, trimmed, max_rows, start, &self.live_subscribers).await
    }

    async fn preview_table(
        &self,
        schema: &str,
        table: &str,
        limit: usize,
    ) -> Result<QueryResult, DbError> {
        let qname = if schema.is_empty() {
            quote_ident_for(table, EngineKind::MySql)
        } else {
            format!(
                "{}.{}",
                quote_ident_for(schema, EngineKind::MySql),
                quote_ident_for(table, EngineKind::MySql)
            )
        };
        let sql = format!("SELECT * FROM {qname} LIMIT {limit};");
        self.execute_query(&sql, limit).await
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    async fn begin_transaction(&self) -> Result<(), DbError> {
        let mut guard = self.tx_conn.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        conn.query_drop("START TRANSACTION")
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        *guard = Some(conn);
        Ok(())
    }

    async fn commit_transaction(&self) -> Result<(), DbError> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(mut conn) = guard.take() {
            conn.query_drop("COMMIT")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        }
        Ok(())
    }

    async fn rollback_transaction(&self) -> Result<(), DbError> {
        let mut guard = self.tx_conn.lock().await;
        if let Some(mut conn) = guard.take() {
            conn.query_drop("ROLLBACK")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        }
        Ok(())
    }

    async fn execute_transaction(&self, statements: &[String]) -> Result<u64, DbError> {
        if statements.is_empty() {
            return Ok(0);
        }
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(statements[0].clone()));
        }

        let mut tx_guard = self.tx_conn.lock().await;
        if let Some(conn) = tx_guard.as_mut() {
            conn.query_drop("SAVEPOINT opengrip_apply")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            let mut total = 0u64;
            for sql in statements {
                if let Err(err) = conn.query_drop(sql.as_str()).await {
                    let _ = conn
                        .query_drop("ROLLBACK TO SAVEPOINT opengrip_apply")
                        .await;
                    let _ = conn.query_drop("RELEASE SAVEPOINT opengrip_apply").await;
                    return Err(DbError::QueryFailed(err.to_string()));
                }
                total += conn.affected_rows();
            }
            conn.query_drop("RELEASE SAVEPOINT opengrip_apply")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            return Ok(total);
        }
        drop(tx_guard);

        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let mut tx = conn
            .start_transaction(TxOpts::default())
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut total = 0u64;
        for sql in statements {
            tx.query_drop(sql.as_str())
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            total += tx.affected_rows();
        }
        tx.commit()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(total)
    }

    async fn load_sessions(&self) -> Result<Vec<SessionInfo>, DbError> {
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let rows: Vec<Row> = conn
            .query("SHOW FULL PROCESSLIST")
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let mut sessions = Vec::with_capacity(rows.len());
        for row in rows {
            let pid = row
                .get_opt::<u64, _>(0)
                .and_then(|r| r.ok())
                .map(|v| v.to_string())
                .unwrap_or_default();
            let user: String = row.get_opt(1).and_then(|r| r.ok()).unwrap_or_default();
            let database: String = row.get_opt(3).and_then(|r| r.ok()).unwrap_or_default();
            let cmd: String = row.get_opt(4).and_then(|r| r.ok()).unwrap_or_default();
            let time_s = row
                .get_opt::<i64, _>(5)
                .and_then(|r| r.ok())
                .map(|t| format!("{t}s"))
                .unwrap_or_else(|| "0s".to_string());
            let state: String = row.get_opt(6).and_then(|r| r.ok()).unwrap_or(cmd);
            let query: String = row.get_opt(7).and_then(|r| r.ok()).unwrap_or_default();
            sessions.push(SessionInfo {
                pid,
                user,
                database,
                state,
                duration: time_s,
                query: query.chars().take(240).collect(),
            });
        }
        Ok(sessions)
    }

    async fn kill_session(&self, pid: &str) -> Result<(), DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(format!("KILL {pid}")));
        }
        let pid_num: u64 = pid
            .trim()
            .parse()
            .map_err(|_| DbError::InvalidConfig(format!("Invalid MySQL process ID: {pid}")))?;
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        conn.query_drop(format!("KILL {pid_num}"))
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(())
    }
}

async fn collect_mysql_warnings(
    conn: &mut Conn,
    live_subscribers: &LiveMessageSubscribers,
) -> Vec<String> {
    let mut messages = Vec::new();
    if let Ok(rows) = conn
        .query::<(String, u32, String), _>("SHOW WARNINGS")
        .await
    {
        for (level, code, msg) in rows {
            let tag = level.to_ascii_uppercase();
            messages.push(emit_live_message(
                live_subscribers,
                format!("[{tag} {code}] {msg}"),
            ));
        }
    }
    messages
}

async fn run_mysql_query(
    conn: &mut Conn,
    trimmed: &str,
    max_rows: usize,
    start: Instant,
    live_subscribers: &LiveMessageSubscribers,
) -> Result<QueryResult, DbError> {
    let mut result = conn
        .query_iter(trimmed)
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let info_line = result.info().into_owned();
    let warn_count = result.warnings();
    let cols = result.columns_ref();
    if cols.is_empty() {
        let affected = result.affected_rows();
        drop(result);
        let mut messages = Vec::new();
        if !info_line.trim().is_empty() {
            messages.push(emit_live_message(
                live_subscribers,
                format!("[MYSQL] {}", info_line.trim()),
            ));
        }
        if warn_count > 0 && !trimmed.to_ascii_uppercase().starts_with("SHOW WARNINGS") {
            messages.extend(collect_mysql_warnings(conn, live_subscribers).await);
        }
        return Ok(
            QueryResult::command_ok(affected, start.elapsed().as_millis() as u64)
                .with_messages(messages),
        );
    }

    let columns: Vec<ColumnMeta> = cols
        .iter()
        .map(|col| ColumnMeta {
            name: col.name_str().into_owned(),
            type_name: format!("{:?}", col.column_type()),
            nullable: None,
        })
        .collect();

    let raw_rows: Vec<Row> = result
        .collect()
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let mut messages = Vec::new();
    if !info_line.trim().is_empty() {
        messages.push(emit_live_message(
            live_subscribers,
            format!("[MYSQL] {}", info_line.trim()),
        ));
    }
    if warn_count > 0 && !trimmed.to_ascii_uppercase().starts_with("SHOW WARNINGS") {
        messages.extend(collect_mysql_warnings(conn, live_subscribers).await);
    }

    let truncated = raw_rows.len() > max_rows;
    let rows: Vec<Vec<CellValue>> = raw_rows
        .into_iter()
        .take(max_rows)
        .map(|row| {
            let vals = row.unwrap_raw();
            vals.into_iter()
                .map(|v| v.map(decode_mysql_value).unwrap_or(CellValue::Null))
                .collect()
        })
        .collect();

    Ok(QueryResult {
        columns,
        rows,
        rows_affected: None,
        elapsed_ms: start.elapsed().as_millis() as u64,
        truncated,
        messages,
    })
}

fn decode_mysql_value(val: Value) -> CellValue {
    match val {
        Value::NULL => CellValue::Null,
        Value::Int(i) => CellValue::Int(i),
        Value::UInt(u) => match i64::try_from(u) {
            Ok(i) => CellValue::Int(i),
            Err(_) => CellValue::Decimal(Arc::from(u.to_string())),
        },
        Value::Float(f) => CellValue::Float(f64::from(f)),
        Value::Double(d) => CellValue::Float(d),
        Value::Date(y, m, d, h, min, s, us) => {
            if h == 0 && min == 0 && s == 0 && us == 0 {
                CellValue::Timestamp(Arc::from(format!("{y:04}-{m:02}-{d:02}")))
            } else {
                CellValue::Timestamp(Arc::from(format!(
                    "{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}"
                )))
            }
        }
        Value::Time(neg, days, h, m, s, _us) => {
            let sign = if neg { "-" } else { "" };
            let total_h = days * 24 + u32::from(h);
            CellValue::Timestamp(Arc::from(format!("{sign}{total_h:02}:{m:02}:{s:02}")))
        }
        Value::Bytes(bytes) => match String::from_utf8(bytes) {
            Ok(s) => CellValue::Text(Arc::from(s)),
            Err(err) => CellValue::Bytes(Arc::from(err.into_bytes())),
        },
    }
}
