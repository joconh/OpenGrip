use crate::ssh::SshTunnel;
use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use mysql_async::prelude::*;
use mysql_async::{Conn, OptsBuilder, Pool, Row, SslOpts, TxOpts, Value};
use opengrip_core::{
    CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, ForeignKeyInfo, IndexInfo, LockInfo, QueryResult,
    RoleInfo, RoutineInfo, SchemaInfo, SessionInfo, SslMode, TableInfo, TableKind, TriggerInfo,
    quote_ident_for,
};
use opengrip_sql::is_read_only_sql;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tokio::sync::Mutex as AsyncMutex;

/// Classify a MySQL server error code during connect into expired password, auth failure, or generic error.
pub(crate) fn classify_mysql_server_code(code: u16, msg: String) -> DbError {
    match code {
        // ER_MUST_CHANGE_PASSWORD (sandbox mode, disconnect_on_expired_password=OFF)
        1820 => DbError::PasswordExpired {
            message: msg,
            can_change_in_band: true,
        },
        // ER_PASSWORD_EXPIRED (strict disconnect, disconnect_on_expired_password=ON)
        1862 => DbError::PasswordExpired {
            message: msg,
            can_change_in_band: false,
        },
        // ER_ACCESS_DENIED_ERROR / ER_ACCESS_DENIED_NO_PASSWORD_ERROR
        1045 | 1698 => DbError::AuthenticationFailed(msg),
        _ => DbError::ConnectionFailed(msg),
    }
}

fn classify_mysql_connect_error(err: mysql_async::Error) -> DbError {
    let msg = err.to_string();
    match &err {
        mysql_async::Error::Server(se) => classify_mysql_server_code(se.code, msg),
        _ => DbError::ConnectionFailed(msg),
    }
}

pub(crate) fn build_mysql_alter_user_password_sql(new_password: &str) -> String {
    let escaped = new_password.replace('\\', "\\\\").replace('\'', "''");
    format!("ALTER USER USER() IDENTIFIED BY '{escaped}'")
}

fn build_mysql_opts(
    connect_host: String,
    connect_port: u16,
    database: &str,
    user: &str,
    password: &str,
    ssl_mode: SslMode,
    read_only: bool,
) -> OptsBuilder {
    let mut opts = OptsBuilder::default()
        .ip_or_hostname(connect_host)
        .tcp_port(connect_port)
        .user(Some(user.to_string()))
        .pass((!password.is_empty()).then(|| password.to_string()))
        .db_name((!database.is_empty()).then(|| database.to_string()));

    match ssl_mode {
        SslMode::Disable | SslMode::Prefer => {}
        SslMode::Require => {
            opts = opts.ssl_opts(Some(
                SslOpts::default()
                    .with_danger_accept_invalid_certs(true)
                    .with_danger_skip_domain_validation(true),
            ));
        }
        SslMode::VerifyCa => {
            opts = opts.ssl_opts(Some(
                SslOpts::default().with_danger_skip_domain_validation(true),
            ));
        }
        SslMode::VerifyFull => {
            opts = opts.ssl_opts(Some(SslOpts::default()));
        }
    }

    if read_only {
        // The server enforces it too, including inside functions called from a `SELECT`.
        // `setup` runs again whenever the pool resets a connection.
        opts = opts.setup(vec!["SET SESSION TRANSACTION READ ONLY"]);
    }
    opts
}

pub struct MySqlDriver {
    label: String,
    read_only: bool,
    database: String,
    active_schema: RwLock<Option<String>>,
    pool: Pool,
    tx_conn: Arc<AsyncMutex<Option<Conn>>>,
    session_conn: Option<Arc<AsyncMutex<Conn>>>,
    in_session_tx: AtomicBool,
    active_conn_id: Arc<AtomicU64>,
    rt_handle: tokio::runtime::Handle,
    live_subscribers: LiveMessageSubscribers,
    _ssh_tunnel: Option<Arc<SshTunnel>>,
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

        let opts = build_mysql_opts(
            connect_host,
            connect_port,
            database,
            user,
            password,
            ssl_mode,
            config.read_only,
        );

        let pool = Pool::new(opts);
        // Verify connection immediately (bounded by CONNECT_TIMEOUT)
        let verify_fut = async {
            let mut conn = pool
                .get_conn()
                .await
                .map_err(classify_mysql_connect_error)?;
            let _: Option<i32> = conn
                .query_first("SELECT 1")
                .await
                .map_err(classify_mysql_connect_error)?;
            drop(conn);
            Ok::<(), DbError>(())
        };
        tokio::time::timeout(crate::CONNECT_TIMEOUT, verify_fut)
            .await
            .map_err(|_| {
                DbError::ConnectionFailed(format!(
                    "MySQL connection timed out after {:.1}s",
                    crate::CONNECT_TIMEOUT.as_secs_f64()
                ))
            })??;

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            database: database.clone(),
            active_schema: RwLock::new((!database.is_empty()).then(|| database.clone())),
            pool,
            tx_conn: Arc::new(AsyncMutex::new(None)),
            session_conn: None,
            in_session_tx: AtomicBool::new(false),
            active_conn_id: Arc::new(AtomicU64::new(0)),
            rt_handle: tokio::runtime::Handle::current(),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: ssh_tunnel.map(Arc::new),
        })
    }

    /// Connect to a MySQL/MariaDB server whose password is expired in sandbox mode (`1820`),
    /// execute `ALTER USER USER() IDENTIFIED BY ...`, and then open a normal pooled driver
    /// using the new password.
    pub async fn connect_changing_password(
        config: &ConnectionConfig,
        new_password: &str,
    ) -> Result<Self, DbError> {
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

        // Open a direct sandbox connection (no `SET SESSION TRANSACTION READ ONLY`, no `SELECT 1`).
        let sandbox_opts = build_mysql_opts(
            connect_host.clone(),
            connect_port,
            database,
            user,
            password,
            ssl_mode,
            false,
        );
        let mut conn = tokio::time::timeout(crate::CONNECT_TIMEOUT, Conn::new(sandbox_opts))
            .await
            .map_err(|_| DbError::ConnectionFailed("MySQL sandbox connect timed out".into()))?
            .map_err(classify_mysql_connect_error)?;
        let alter_sql = build_mysql_alter_user_password_sql(new_password);
        conn.query_drop(alter_sql)
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let _ = conn.disconnect().await;

        // Now establish the regular pool using the new password (reusing the same SSH tunnel).
        let fresh_opts = build_mysql_opts(
            connect_host,
            connect_port,
            database,
            user,
            new_password,
            ssl_mode,
            config.read_only,
        );
        let pool = Pool::new(fresh_opts);
        let verify_fut = async {
            let mut verify_conn = pool
                .get_conn()
                .await
                .map_err(classify_mysql_connect_error)?;
            let _: Option<i32> = verify_conn
                .query_first("SELECT 1")
                .await
                .map_err(classify_mysql_connect_error)?;
            drop(verify_conn);
            Ok::<(), DbError>(())
        };
        tokio::time::timeout(crate::CONNECT_TIMEOUT, verify_fut)
            .await
            .map_err(|_| DbError::ConnectionFailed("MySQL verify connect timed out".into()))??;

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            database: database.clone(),
            active_schema: RwLock::new((!database.is_empty()).then(|| database.clone())),
            pool,
            tx_conn: Arc::new(AsyncMutex::new(None)),
            session_conn: None,
            in_session_tx: AtomicBool::new(false),
            active_conn_id: Arc::new(AtomicU64::new(0)),
            rt_handle: tokio::runtime::Handle::current(),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: ssh_tunnel.map(Arc::new),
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

    fn supports_password_change(&self) -> bool {
        true
    }

    async fn change_password(
        &self,
        _old_password: &str,
        new_password: &str,
    ) -> Result<(), DbError> {
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let sql = build_mysql_alter_user_password_sql(new_password);
        conn.query_drop(sql)
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(())
    }

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let active_conn_id = Arc::clone(&self.active_conn_id);
        let pool = self.pool.clone();
        let rt_handle = self.rt_handle.clone();
        Some(CancelHandle::new(move || {
            let cid = active_conn_id.load(Ordering::SeqCst);
            if cid == 0 {
                return;
            }
            let pool = pool.clone();
            rt_handle.spawn(async move {
                if let Ok(mut conn) = pool.get_conn().await {
                    let _ = conn.query_drop(format!("KILL QUERY {cid}")).await;
                }
            });
        }))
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
            let enum_values =
                opengrip_core::parse_enum_values_from_type(&data_type).unwrap_or_default();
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
                    enum_values,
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

        let param_filter = if self.database.is_empty() {
            "SPECIFIC_SCHEMA NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys')"
                .to_string()
        } else {
            format!("SPECIFIC_SCHEMA = '{}'", self.database.replace('\'', "''"))
        };
        let param_rows: Vec<(String, String, Option<String>, Option<String>, String)> = conn
            .query(format!(
                "SELECT SPECIFIC_SCHEMA, SPECIFIC_NAME, PARAMETER_MODE, PARAMETER_NAME, DTD_IDENTIFIER
                 FROM information_schema.parameters
                 WHERE {param_filter} AND ORDINAL_POSITION > 0
                 ORDER BY SPECIFIC_SCHEMA, SPECIFIC_NAME, ORDINAL_POSITION"
            ))
            .await
            .unwrap_or_default();
        let mut params_by_routine: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for (schema, name, mode, param_name, dtd) in param_rows {
            let mut parts = Vec::new();
            if let Some(m) = mode.filter(|s| !s.trim().is_empty()) {
                parts.push(m);
            }
            if let Some(pn) = param_name.filter(|s| !s.trim().is_empty()) {
                parts.push(pn);
            }
            parts.push(dtd);
            params_by_routine
                .entry((schema, name))
                .or_default()
                .push(parts.join(" "));
        }

        let mut routines_by_schema: BTreeMap<String, Vec<RoutineInfo>> = BTreeMap::new();
        for (schema, name, kind, return_type) in routine_rows {
            let arguments = params_by_routine
                .remove(&(schema.clone(), name.clone()))
                .map(|p| p.join(", "))
                .unwrap_or_default();
            routines_by_schema
                .entry(schema)
                .or_default()
                .push(RoutineInfo {
                    name,
                    kind,
                    return_type,
                    arguments,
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
                check_constraints: Vec::new(),
            });
        }

        for schema_name in routines_by_schema.keys().cloned().collect::<Vec<_>>() {
            schemas.entry(schema_name).or_default();
        }

        Ok(schemas
            .into_iter()
            .map(|(name, tables)| SchemaInfo {
                routines: routines_by_schema.remove(&name).unwrap_or_default().into(),
                sequences: Vec::new().into(),
                name,
                tables: tables.into(),
            })
            .collect())
    }

    async fn set_active_schema(&self, schema: &str) -> Result<(), DbError> {
        let trimmed = schema.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let use_sql = format!("USE {}", quote_ident_for(trimmed, EngineKind::MySql));
        if let Some(ref pinned) = self.session_conn {
            let mut conn = pinned.lock().await;
            conn.query_drop(&use_sql)
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        } else {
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
        let candidates: &[&str] = match upper.as_str() {
            "VIEW" => &["VIEW"],
            "TRIGGER" => &["TRIGGER"],
            "FUNCTION" => &["FUNCTION"],
            "PROCEDURE" => &["PROCEDURE"],
            "ROUTINE" => &["FUNCTION", "PROCEDURE"],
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
        for cand in candidates {
            let show_sql = format!("SHOW CREATE {cand} {qobj}");
            let rows: Vec<Row> = conn.query(&show_sql).await.unwrap_or_default();
            if let Some(row) = rows.first() {
                let col_idx = if *cand == "VIEW" { 1 } else { 2 };
                if let Some(ddl) = row.get::<String, usize>(col_idx) {
                    return Ok(format!("{ddl};"));
                }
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

        if self.read_only && !is_read_only_sql(trimmed, EngineKind::MySql) {
            return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
        }

        let start = Instant::now();
        if let Some(ref pinned) = self.session_conn {
            let mut conn = pinned.lock().await;
            self.active_conn_id
                .store(u64::from(conn.id()), Ordering::SeqCst);
            let res =
                run_mysql_query(&mut conn, trimmed, max_rows, start, &self.live_subscribers).await;
            self.active_conn_id.store(0, Ordering::SeqCst);
            return res;
        }
        let mut tx_guard = self.tx_conn.lock().await;
        if let Some(conn) = tx_guard.as_mut() {
            self.active_conn_id
                .store(u64::from(conn.id()), Ordering::SeqCst);
            let res = run_mysql_query(conn, trimmed, max_rows, start, &self.live_subscribers).await;
            self.active_conn_id.store(0, Ordering::SeqCst);
            return res;
        }
        drop(tx_guard);

        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        self.active_conn_id
            .store(u64::from(conn.id()), Ordering::SeqCst);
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

    async fn execute_batch_results(
        &self,
        statements: &[String],
        max_rows: usize,
    ) -> Result<Vec<QueryResult>, DbError> {
        let mut all = Vec::new();
        for sql in statements {
            let trimmed = sql.trim();
            if trimmed.is_empty() {
                continue;
            }
            if self.read_only && !is_read_only_sql(trimmed, EngineKind::MySql) {
                return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
            }
            let start = Instant::now();
            if let Some(ref pinned) = self.session_conn {
                let mut conn = pinned.lock().await;
                all.extend(
                    run_mysql_query_multi(
                        &mut conn,
                        trimmed,
                        max_rows,
                        start,
                        &self.live_subscribers,
                    )
                    .await?,
                );
                continue;
            }
            let mut tx_guard = self.tx_conn.lock().await;
            if let Some(conn) = tx_guard.as_mut() {
                all.extend(
                    run_mysql_query_multi(conn, trimmed, max_rows, start, &self.live_subscribers)
                        .await?,
                );
                continue;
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
            all.extend(
                run_mysql_query_multi(&mut conn, trimmed, max_rows, start, &self.live_subscribers)
                    .await?,
            );
        }
        Ok(all)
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

    async fn open_session(&self) -> Result<Option<Arc<dyn DatabaseDriver>>, DbError> {
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        let active_schema = self.active_schema.read().ok().and_then(|g| g.clone());
        if let Some(ref schema) = active_schema {
            let use_sql = format!("USE {}", quote_ident_for(schema, EngineKind::MySql));
            conn.query_drop(&use_sql)
                .await
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
        }
        Ok(Some(Arc::new(Self {
            label: self.label.clone(),
            read_only: self.read_only,
            database: self.database.clone(),
            active_schema: RwLock::new(active_schema),
            pool: self.pool.clone(),
            tx_conn: Arc::new(AsyncMutex::new(None)),
            session_conn: Some(Arc::new(AsyncMutex::new(conn))),
            in_session_tx: AtomicBool::new(false),
            active_conn_id: Arc::new(AtomicU64::new(0)),
            rt_handle: self.rt_handle.clone(),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: self._ssh_tunnel.clone(),
        })))
    }

    async fn begin_transaction(&self) -> Result<(), DbError> {
        if let Some(ref pinned) = self.session_conn {
            if self.in_session_tx.load(Ordering::SeqCst) {
                return Ok(());
            }
            let mut conn = pinned.lock().await;
            conn.query_drop("START TRANSACTION")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            self.in_session_tx.store(true, Ordering::SeqCst);
            return Ok(());
        }
        let mut guard = self.tx_conn.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let active_schema = self.active_schema.read().ok().and_then(|g| g.clone());
        if let Some(ref schema) = active_schema {
            let use_sql = format!("USE {}", quote_ident_for(schema, EngineKind::MySql));
            conn.query_drop(&use_sql)
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        }
        conn.query_drop("START TRANSACTION")
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        *guard = Some(conn);
        Ok(())
    }

    async fn commit_transaction(&self) -> Result<(), DbError> {
        if let Some(ref pinned) = self.session_conn {
            let mut conn = pinned.lock().await;
            let res = conn
                .query_drop("COMMIT")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()));
            self.in_session_tx.store(false, Ordering::SeqCst);
            return res;
        }
        let mut guard = self.tx_conn.lock().await;
        if let Some(mut conn) = guard.take() {
            conn.query_drop("COMMIT")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        }
        Ok(())
    }

    async fn rollback_transaction(&self) -> Result<(), DbError> {
        if let Some(ref pinned) = self.session_conn {
            let mut conn = pinned.lock().await;
            let res = conn
                .query_drop("ROLLBACK")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()));
            self.in_session_tx.store(false, Ordering::SeqCst);
            return res;
        }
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

        if let Some(ref pinned) = self.session_conn {
            let mut conn = pinned.lock().await;
            if self.in_session_tx.load(Ordering::SeqCst) {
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
            conn.query_drop("START TRANSACTION")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            let mut total = 0u64;
            for sql in statements {
                if let Err(err) = conn.query_drop(sql.as_str()).await {
                    let _ = conn.query_drop("ROLLBACK").await;
                    return Err(DbError::QueryFailed(err.to_string()));
                }
                total += conn.affected_rows();
            }
            conn.query_drop("COMMIT")
                .await
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            return Ok(total);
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

    async fn load_locks(&self) -> Result<Vec<LockInfo>, DbError> {
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        // MySQL 8+: performance_schema.data_locks. MariaDB has no such table and only reports
        // waiting locks through information_schema.INNODB_LOCK_WAITS.
        let rows: Vec<Row> = match conn.query(MYSQL_LOCKS_SQL).await {
            Ok(rows) => rows,
            Err(_) => conn
                .query(MARIADB_LOCKS_SQL)
                .await
                .map_err(|e| DbError::QueryFailed(format!("Cannot read InnoDB locks: {e}")))?,
        };
        Ok(rows
            .iter()
            .map(|row| LockInfo {
                pid: row_string(row, 0),
                blocked_by_pid: Some(row_string(row, 1)).filter(|s| !s.trim().is_empty()),
                relation: row_string(row, 2),
                mode: row_string(row, 3),
                granted: row.get_opt::<i64, _>(4).and_then(|r| r.ok()).unwrap_or(0) != 0,
                query: row_string(row, 5),
            })
            .collect())
    }

    async fn load_roles(&self) -> Result<Vec<RoleInfo>, DbError> {
        let mut conn = self
            .pool
            .get_conn()
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        // MySQL 8+ (account_locked, role_edges) first, then MariaDB (is_role, roles_mapping).
        let rows: Vec<Row> = match conn.query(MYSQL_ROLES_SQL).await {
            Ok(rows) => rows,
            Err(_) => conn
                .query(MARIADB_ROLES_SQL)
                .await
                .map_err(|e| DbError::QueryFailed(format!("Cannot read mysql.user: {e}")))?,
        };
        Ok(rows
            .iter()
            .map(|row| RoleInfo {
                name: row_string(row, 0),
                is_superuser: row.get_opt::<i64, _>(1).and_then(|r| r.ok()).unwrap_or(0) != 0,
                can_login: row.get_opt::<i64, _>(2).and_then(|r| r.ok()).unwrap_or(0) != 0,
                member_of: row_string(row, 3)
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect(),
            })
            .collect())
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

async fn run_mysql_query_multi(
    conn: &mut Conn,
    trimmed: &str,
    max_rows: usize,
    start: Instant,
    live_subscribers: &LiveMessageSubscribers,
) -> Result<Vec<QueryResult>, DbError> {
    let mut result = conn
        .query_iter(trimmed)
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let mut out = Vec::new();
    let mut total_warnings = 0u16;
    let mut last_affected = 0u64;
    let mut last_info = String::new();

    while !result.is_empty() {
        let info_line = result.info().into_owned();
        if !info_line.trim().is_empty() {
            last_info = info_line.clone();
        }
        total_warnings = total_warnings.saturating_add(result.warnings());
        let cols = result.columns_ref();
        if cols.is_empty() {
            last_affected = result.affected_rows();
            // Advance past empty/OK set boundary.
            let _ = result.for_each(|_| {}).await;
            continue;
        }
        let columns: Vec<ColumnMeta> = cols
            .iter()
            .map(|col| ColumnMeta {
                name: col.name_str().into_owned(),
                type_name: format!("{:?}", col.column_type()),
                nullable: None,
            })
            .collect();
        let mut rows: Vec<Vec<CellValue>> = Vec::new();
        let mut truncated = false;
        result
            .for_each(|row: Row| {
                if rows.len() < max_rows {
                    rows.push(
                        row.unwrap_raw()
                            .into_iter()
                            .map(|v| v.map(decode_mysql_value).unwrap_or(CellValue::Null))
                            .collect(),
                    );
                } else {
                    truncated = true;
                }
            })
            .await
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let mut messages = Vec::new();
        if !info_line.trim().is_empty() {
            messages.push(emit_live_message(
                live_subscribers,
                format!("[MYSQL] {}", info_line.trim()),
            ));
        }
        out.push(QueryResult {
            columns,
            rows,
            rows_affected: None,
            elapsed_ms: start.elapsed().as_millis() as u64,
            truncated,
            messages,
        });
    }
    let final_affected = if out.is_empty() {
        result.affected_rows().max(last_affected)
    } else {
        last_affected
    };
    total_warnings = total_warnings.saturating_add(result.warnings());
    let final_info = result.info().into_owned();
    if last_info.trim().is_empty() && !final_info.trim().is_empty() {
        last_info = final_info;
    }
    drop(result);

    let mut extra_messages = Vec::new();
    if out.is_empty() && !last_info.trim().is_empty() {
        extra_messages.push(emit_live_message(
            live_subscribers,
            format!("[MYSQL] {}", last_info.trim()),
        ));
    }
    if total_warnings > 0 && !trimmed.to_ascii_uppercase().starts_with("SHOW WARNINGS") {
        extra_messages.extend(collect_mysql_warnings(conn, live_subscribers).await);
    }

    if out.is_empty() {
        out.push(
            QueryResult::command_ok(final_affected, start.elapsed().as_millis() as u64)
                .with_messages(extra_messages),
        );
    } else if !extra_messages.is_empty()
        && let Some(last) = out.last_mut()
    {
        last.messages.extend(extra_messages);
    }
    Ok(out)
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

    // Decode row by row so memory is bounded by `max_rows`, not by the size of the result.
    let mut rows: Vec<Vec<CellValue>> = Vec::new();
    let mut truncated = false;
    result
        .for_each(|row: Row| {
            if rows.len() < max_rows {
                rows.push(
                    row.unwrap_raw()
                        .into_iter()
                        .map(|v| v.map(decode_mysql_value).unwrap_or(CellValue::Null))
                        .collect(),
                );
            } else {
                truncated = true;
            }
        })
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

fn row_string(row: &Row, idx: usize) -> String {
    row.get_opt::<Option<String>, _>(idx)
        .and_then(|r| r.ok())
        .flatten()
        .unwrap_or_default()
}

const MYSQL_LOCKS_SQL: &str = "\
SELECT CAST(t.PROCESSLIST_ID AS CHAR),
       (SELECT GROUP_CONCAT(DISTINCT CAST(bt.PROCESSLIST_ID AS CHAR) SEPARATOR ', ')
          FROM performance_schema.data_lock_waits w
          JOIN performance_schema.threads bt ON bt.THREAD_ID = w.BLOCKING_THREAD_ID
         WHERE l.LOCK_STATUS = 'WAITING' AND w.REQUESTING_THREAD_ID = l.THREAD_ID),
       CONCAT_WS('.', l.OBJECT_SCHEMA, l.OBJECT_NAME),
       l.LOCK_MODE,
       l.LOCK_STATUS = 'GRANTED',
       COALESCE(t.PROCESSLIST_INFO, '')
  FROM performance_schema.data_locks l
  JOIN performance_schema.threads t ON t.THREAD_ID = l.THREAD_ID
 WHERE t.PROCESSLIST_ID <> CONNECTION_ID()
 ORDER BY 5, 1
 LIMIT 200";

const MARIADB_LOCKS_SQL: &str = "\
SELECT CAST(r.trx_mysql_thread_id AS CHAR),
       CAST(b.trx_mysql_thread_id AS CHAR),
       l.lock_table,
       l.lock_mode,
       0,
       COALESCE(r.trx_query, '')
  FROM information_schema.INNODB_LOCK_WAITS w
  JOIN information_schema.INNODB_TRX r ON r.trx_id = w.requesting_trx_id
  JOIN information_schema.INNODB_TRX b ON b.trx_id = w.blocking_trx_id
  JOIN information_schema.INNODB_LOCKS l ON l.lock_id = w.requested_lock_id
 WHERE r.trx_mysql_thread_id <> CONNECTION_ID()
 LIMIT 200";

const MYSQL_ROLES_SQL: &str = "\
SELECT CONCAT(u.User, '@', u.Host),
       u.Super_priv = 'Y',
       u.account_locked = 'N',
       COALESCE((SELECT GROUP_CONCAT(CONCAT(e.FROM_USER, '@', e.FROM_HOST) SEPARATOR ',')
                   FROM mysql.role_edges e
                  WHERE e.TO_USER = u.User AND e.TO_HOST = u.Host), '')
  FROM mysql.user u
 ORDER BY u.User, u.Host";

const MARIADB_ROLES_SQL: &str = "\
SELECT IF(u.is_role = 'Y', u.User, CONCAT(u.User, '@', u.Host)),
       u.Super_priv = 'Y',
       u.is_role = 'N',
       COALESCE((SELECT GROUP_CONCAT(m.Role SEPARATOR ',')
                   FROM mysql.roles_mapping m
                  WHERE m.User = u.User AND m.Host = u.Host), '')
  FROM mysql.user u
 ORDER BY u.User, u.Host";

#[cfg(test)]
mod lock_role_tests {
    use super::*;
    use std::time::Duration;

    /// Needs a MySQL 8 or MariaDB server with an admin user:
    /// `OPENGRIP_TEST_MYSQL=mysql://root:pw@127.0.0.1:3390/mysql cargo test -p opengrip-drivers -- --ignored mysql_`
    /// Creates and drops the database `og_lock_test` and the account `og_u2`/role `og_r2`.
    async fn connect() -> MySqlDriver {
        let url = std::env::var("OPENGRIP_TEST_MYSQL").expect("OPENGRIP_TEST_MYSQL not set");
        let cfg = ConnectionConfig::from_mysql_uri("test", &url).unwrap();
        MySqlDriver::connect(&cfg).await.unwrap()
    }

    /// The server must refuse writes even if the client-side check is bypassed.
    #[tokio::test]
    #[ignore]
    async fn mysql_read_only_is_enforced_by_the_server() {
        let url = std::env::var("OPENGRIP_TEST_MYSQL").expect("OPENGRIP_TEST_MYSQL not set");
        let mut cfg = ConnectionConfig::from_mysql_uri("test", &url).unwrap();
        cfg.read_only = true;
        let drv = MySqlDriver::connect(&cfg).await.unwrap();
        // Twice, so the second use gets a connection the pool has reset.
        for _ in 0..2 {
            let mut conn = drv.pool.get_conn().await.unwrap();
            let write = conn.query_drop("CREATE DATABASE og_read_only_test").await;
            let error = write.unwrap_err().to_string();
            assert!(error.to_ascii_uppercase().contains("READ ONLY"), "{error}");
        }
        assert!(drv.execute_query("SELECT 1", 1).await.is_ok());
        assert!(drv.execute_query("SHOW DATABASES", 100).await.is_ok());
        assert!(matches!(
            drv.execute_query("SET SESSION TRANSACTION READ WRITE", 1)
                .await,
            Err(DbError::ReadOnlyViolation(_))
        ));
        assert!(drv.load_schema().await.is_ok());
    }

    #[tokio::test]
    #[ignore]
    async fn mysql_load_locks_reports_waiter_and_blocker() {
        let drv = connect().await;
        let mut holder = drv.pool.get_conn().await.unwrap();
        holder
            .query_drop("CREATE DATABASE IF NOT EXISTS og_lock_test")
            .await
            .unwrap();
        holder
            .query_drop("CREATE TABLE IF NOT EXISTS og_lock_test.t (id INT PRIMARY KEY, v INT)")
            .await
            .unwrap();
        holder
            .query_drop("REPLACE INTO og_lock_test.t VALUES (1, 1)")
            .await
            .unwrap();
        holder.query_drop("START TRANSACTION").await.unwrap();
        holder
            .query_drop("SELECT * FROM og_lock_test.t WHERE id = 1 FOR UPDATE")
            .await
            .unwrap();
        let holder_id: u64 = holder
            .query_first("SELECT CONNECTION_ID()")
            .await
            .unwrap()
            .unwrap();

        let mut waiter = drv.pool.get_conn().await.unwrap();
        let waiting = tokio::spawn(async move {
            let _ = waiter
                .query_drop("UPDATE og_lock_test.t SET v = 2 WHERE id = 1")
                .await;
        });
        tokio::time::sleep(Duration::from_millis(800)).await;

        let locks = drv.load_locks().await.unwrap();
        holder.query_drop("ROLLBACK").await.unwrap();
        let _ = waiting.await;
        holder
            .query_drop("DROP DATABASE og_lock_test")
            .await
            .unwrap();

        let blocked = locks
            .iter()
            .find(|l| !l.granted && l.blocked_by_pid.is_some())
            .unwrap_or_else(|| panic!("no waiting lock in {locks:?}"));
        assert!(
            blocked
                .blocked_by_pid
                .as_deref()
                .unwrap()
                .contains(&holder_id.to_string())
        );
        assert!(blocked.relation.contains("t"), "{blocked:?}");
    }

    #[tokio::test]
    #[ignore]
    async fn mysql_load_roles_reports_accounts_roles_and_membership() {
        let drv = connect().await;
        let mut conn = drv.pool.get_conn().await.unwrap();
        for sql in [
            "DROP USER IF EXISTS og_u2",
            "DROP ROLE IF EXISTS og_r2",
            "CREATE ROLE og_r2",
            "CREATE USER og_u2 IDENTIFIED BY 'x'",
            "GRANT og_r2 TO og_u2",
        ] {
            conn.query_drop(sql).await.unwrap();
        }
        let roles = drv.load_roles().await.unwrap();
        let _ = conn.query_drop("DROP USER IF EXISTS og_u2").await;
        let _ = conn.query_drop("DROP ROLE IF EXISTS og_r2").await;

        let user = roles
            .iter()
            .find(|r| r.name.starts_with("og_u2"))
            .expect("og_u2 missing");
        assert!(user.can_login);
        assert!(!user.is_superuser);
        assert!(
            user.member_of.iter().any(|m| m.starts_with("og_r2")),
            "{user:?}"
        );
        let role = roles
            .iter()
            .find(|r| r.name.starts_with("og_r2"))
            .expect("og_r2 missing");
        assert!(!role.can_login, "{role:?}");
        assert!(
            roles
                .iter()
                .any(|r| r.name.starts_with("root") && r.is_superuser)
        );
    }

    #[test]
    fn decode_mysql_value_covers_all_variants() {
        assert_eq!(decode_mysql_value(Value::NULL), CellValue::Null);
        assert_eq!(decode_mysql_value(Value::Int(-42)), CellValue::Int(-42));
        assert_eq!(decode_mysql_value(Value::UInt(99)), CellValue::Int(99));
        assert_eq!(
            decode_mysql_value(Value::UInt(u64::MAX)),
            CellValue::Decimal(u64::MAX.to_string().into())
        );
        assert_eq!(
            decode_mysql_value(Value::Float(1.5_f32)),
            CellValue::Float(1.5)
        );
        assert_eq!(
            decode_mysql_value(Value::Double(2.75)),
            CellValue::Float(2.75)
        );
        assert_eq!(
            decode_mysql_value(Value::Date(2026, 12, 6, 0, 0, 0, 0)),
            CellValue::Timestamp("2026-12-06".into())
        );
        assert_eq!(
            decode_mysql_value(Value::Date(2026, 12, 6, 9, 5, 3, 123)),
            CellValue::Timestamp("2026-12-06 09:05:03".into())
        );
        assert_eq!(
            decode_mysql_value(Value::Time(false, 0, 4, 5, 6, 0)),
            CellValue::Timestamp("04:05:06".into())
        );
        assert_eq!(
            decode_mysql_value(Value::Time(true, 2, 3, 15, 30, 0)),
            CellValue::Timestamp("-51:15:30".into())
        );
        assert_eq!(
            decode_mysql_value(Value::Bytes(b"hello".to_vec())),
            CellValue::Text("hello".into())
        );
        assert_eq!(
            decode_mysql_value(Value::Bytes(vec![0xff, 0xfe])),
            CellValue::Bytes(vec![0xff, 0xfe].into())
        );
    }

    #[test]
    fn mysql_error_classification_and_alter_user_sql() {
        assert!(matches!(
            classify_mysql_server_code(1820, "You must reset your password".into()),
            DbError::PasswordExpired {
                can_change_in_band: true,
                ..
            }
        ));
        assert!(matches!(
            classify_mysql_server_code(1862, "Your password has expired".into()),
            DbError::PasswordExpired {
                can_change_in_band: false,
                ..
            }
        ));
        assert!(matches!(
            classify_mysql_server_code(1045, "Access denied for user".into()),
            DbError::AuthenticationFailed(_)
        ));
        assert!(matches!(
            classify_mysql_server_code(1698, "Access denied".into()),
            DbError::AuthenticationFailed(_)
        ));
        assert!(matches!(
            classify_mysql_server_code(1049, "Unknown database".into()),
            DbError::ConnectionFailed(_)
        ));
        assert_eq!(
            build_mysql_alter_user_password_sql("p'a\\ss"),
            "ALTER USER USER() IDENTIFIED BY 'p''a\\\\ss'"
        );
    }

    #[tokio::test]
    async fn mysql_connect_rejects_wrong_target() {
        let wrong = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            MySqlDriver::connect(&wrong).await,
            Err(DbError::InvalidConfig(_))
        ));
        assert!(matches!(
            MySqlDriver::connect_changing_password(&wrong, "new_pw").await,
            Err(DbError::InvalidConfig(_))
        ));
    }
}
