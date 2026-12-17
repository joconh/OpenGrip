use crate::ssh::SshTunnel;
use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use opengrip_core::{
    AuthType, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
    DatabaseDriver, DbError, EngineKind, ForeignKeyInfo, IndexInfo, OracleConnectionType,
    QueryResult, RoutineInfo, SchemaInfo, SequenceInfo, SessionInfo, TableInfo, TableKind,
    TriggerInfo, quote_ident, resolve_tns_alias,
};
use opengrip_sql::is_read_only_sql;
use oracledb::{Config as OracleConfig, Connection as OracleConnection, Row as OracleRow};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Easy Connect string; `tcps://` selects one-way TLS (system trust roots).
fn oracle_connect_string(host: &str, port: u16, service: &str, tls: bool) -> String {
    let prefix = if tls { "tcps://" } else { "" };
    format!("{prefix}{host}:{port}/{service}")
}

/// Build an Oracle connect string for any DataGrip-style Oracle connection type:
/// Service Name (Easy Connect), SID (TNS descriptor), TNS alias (`tnsnames.ora`), or raw URL Only.
fn oracle_connect_string_for(
    connection_type: OracleConnectionType,
    host: &str,
    port: u16,
    service: &str,
    tls: bool,
    tns_admin: Option<&Path>,
) -> Result<String, DbError> {
    match connection_type {
        OracleConnectionType::ServiceName => Ok(oracle_connect_string(host, port, service, tls)),
        OracleConnectionType::Sid => {
            let protocol = if tls { "TCPS" } else { "TCP" };
            Ok(format!(
                "(DESCRIPTION=(ADDRESS=(PROTOCOL={protocol})(HOST={host})(PORT={port}))(CONNECT_DATA=(SID={service})))"
            ))
        }
        OracleConnectionType::Tns => {
            resolve_tns_alias(service, tns_admin).map_err(DbError::ConnectionFailed)
        }
        OracleConnectionType::UrlOnly => {
            let trimmed = service.trim();
            if trimmed.is_empty() {
                return Err(DbError::InvalidConfig(
                    "Oracle URL Only connect string cannot be empty".to_string(),
                ));
            }
            if let Some(rest) = trimmed.strip_prefix("oracles://") {
                Ok(format!("tcps://{rest}"))
            } else if let Some(rest) = trimmed.strip_prefix("oracle://") {
                Ok(rest.to_string())
            } else {
                Ok(trimmed.to_string())
            }
        }
    }
}

/// Classify an Oracle connection error into expired password, authentication failure, or generic error.
pub(crate) fn classify_oracle_connect_error(msg: impl Into<String>) -> DbError {
    let msg = msg.into();
    let upper = msg.to_ascii_uppercase();
    if upper.contains("ORA-28001") {
        DbError::PasswordExpired {
            message: msg,
            can_change_in_band: true,
        }
    } else if upper.contains("ORA-01017") {
        DbError::AuthenticationFailed(msg)
    } else {
        DbError::ConnectionFailed(msg)
    }
}

pub struct OracleDriver {
    label: String,
    read_only: bool,
    schema_owner: String,
    conn: Arc<Mutex<OracleConnection>>,
    in_manual_tx: Arc<AtomicBool>,
    live_subscribers: LiveMessageSubscribers,
    _ssh_tunnel: Option<SshTunnel>,
}

impl OracleDriver {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self, DbError> {
        Self::connect_inner(config, None).await
    }

    /// Connect to Oracle while atomically updating an expired password (`ORA-28001`)
    /// using the native `oracledb` login password-change handshake.
    pub async fn connect_changing_password(
        config: &ConnectionConfig,
        new_password: &str,
    ) -> Result<Self, DbError> {
        Self::connect_inner(config, Some(new_password.to_string())).await
    }

    async fn connect_inner(
        config: &ConnectionConfig,
        new_password: Option<String>,
    ) -> Result<Self, DbError> {
        let (host, port, service, user, password, tls, connection_type, tns_admin) =
            match &config.target {
                ConnectionTarget::Oracle {
                    host,
                    port,
                    service,
                    user,
                    password,
                    tls,
                    connection_type,
                    tns_admin,
                } => (
                    host.clone(),
                    *port,
                    service.clone(),
                    user.clone(),
                    password.clone(),
                    *tls,
                    *connection_type,
                    tns_admin.clone(),
                ),
                _ => {
                    return Err(DbError::InvalidConfig(
                        "Expected Oracle connection config".to_string(),
                    ));
                }
            };

        let (connect_host, connect_port, ssh_tunnel) = match &config.ssh_tunnel {
            Some(ssh)
                if matches!(
                    connection_type,
                    OracleConnectionType::ServiceName | OracleConnectionType::Sid
                ) =>
            {
                let tunnel = SshTunnel::start(ssh, &host, port).await?;
                let local_port = tunnel.local_port();
                ("127.0.0.1".to_string(), local_port, Some(tunnel))
            }
            _ => (host, port, None),
        };

        let connect_str = oracle_connect_string_for(
            connection_type,
            &connect_host,
            connect_port,
            &service,
            tls,
            tns_admin.as_deref(),
        )?;
        let no_auth = config.effective_auth_type() == AuthType::NoAuth;
        let schema_owner = user.to_ascii_uppercase();
        let user_clone = user.clone();
        let pass_clone = password.clone();

        let conn = tokio::task::spawn_blocking(move || {
            let mut base = if no_auth {
                OracleConfig::default()
            } else {
                OracleConfig::default().set_credentials(&user_clone, &pass_clone)
            };
            if let Some(ref next_pw) = new_password {
                base = base.set_new_password(next_pw);
            }
            let cfg = base
                .set_connect_string(&connect_str)
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))?;
            let c =
                oracledb::connect(cfg).map_err(|e| classify_oracle_connect_error(e.to_string()))?;
            // Enable Oracle DBMS_OUTPUT buffer so PL/SQL `DBMS_OUTPUT.PUT_LINE(...)` logs are captured.
            let _ = c.execute("BEGIN DBMS_OUTPUT.ENABLE(NULL); END;", &[]);
            Ok::<_, DbError>(c)
        })
        .await
        .map_err(|e| DbError::ConnectionFailed(e.to_string()))??;

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            schema_owner,
            conn: Arc::new(Mutex::new(conn)),
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            live_subscribers: new_live_subscribers(),
            _ssh_tunnel: ssh_tunnel,
        })
    }
}

#[async_trait]
impl DatabaseDriver for OracleDriver {
    fn engine(&self) -> EngineKind {
        EngineKind::Oracle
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

    async fn change_password(&self, old_password: &str, new_password: &str) -> Result<(), DbError> {
        let conn = Arc::clone(&self.conn);
        let old_pw = old_password.to_string();
        let new_pw = new_password.to_string();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::ConnectionFailed("Oracle mutex poisoned".to_string()))?;
            guard
                .change_password(&old_pw, &new_pw)
                .map_err(|e| DbError::QueryFailed(e.to_string()))
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn test_connection(&self) -> Result<(), DbError> {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::ConnectionFailed("Oracle mutex poisoned".to_string()))?;
            guard
                .ping()
                .map_err(|e| DbError::ConnectionFailed(e.to_string()))
        })
        .await
        .map_err(|e| DbError::ConnectionFailed(e.to_string()))?
    }

    async fn load_schema(&self) -> Result<Vec<SchemaInfo>, DbError> {
        let conn = Arc::clone(&self.conn);
        let owner = self.schema_owner.clone();

        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;

            // Tables and views owned by the current user
            let mut objects: Vec<(String, TableKind, Option<i64>)> = Vec::new();
            let tbl_cursor = guard
                .query(
                    "SELECT table_name, num_rows FROM user_tables ORDER BY table_name",
                    &[],
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            for row_res in tbl_cursor {
                let row = row_res.map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let name: String = row
                    .get(0)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let num_rows: Option<i64> = row.get(1).ok().flatten();
                objects.push((name, TableKind::Table, num_rows));
            }

            if let Ok(view_cursor) =
                guard.query("SELECT view_name FROM user_views ORDER BY view_name", &[])
            {
                for row_res in view_cursor {
                    if let Ok(row) = row_res {
                        if let Ok(name) = row.get::<String>(0) {
                            objects.push((name, TableKind::View, None));
                        }
                    }
                }
            }

            // Primary keys
            let mut pk_cols: HashSet<(String, String)> = HashSet::new();
            if let Ok(pk_cursor) = guard.query(
                "SELECT cc.table_name, cc.column_name
                 FROM user_constraints c
                 JOIN user_cons_columns cc ON c.constraint_name = cc.constraint_name
                 WHERE c.constraint_type = 'P'",
                &[],
            ) {
                for row_res in pk_cursor {
                    if let Ok(row) = row_res {
                        if let (Ok(tbl), Ok(col)) = (row.get::<String>(0), row.get::<String>(1)) {
                            pk_cols.insert((tbl, col));
                        }
                    }
                }
            }

            // Foreign keys
            let mut fks_by_table: BTreeMap<String, Vec<ForeignKeyInfo>> = BTreeMap::new();
            if let Ok(fk_cursor) = guard.query(
                "SELECT a.table_name, a.column_name, c_pk.owner, c_pk.table_name, b.column_name
                 FROM user_cons_columns a
                 JOIN user_constraints c ON a.constraint_name = c.constraint_name
                 JOIN user_constraints c_pk ON c.r_constraint_name = c_pk.constraint_name
                 JOIN user_cons_columns b ON c_pk.constraint_name = b.constraint_name
                   AND a.position = b.position
                 WHERE c.constraint_type = 'R'",
                &[],
            ) {
                for row_res in fk_cursor {
                    if let Ok(row) = row_res {
                        if let (Ok(tbl), Ok(col), Ok(tgt_owner), Ok(tgt_tbl), Ok(tgt_col)) = (
                            row.get::<String>(0),
                            row.get::<String>(1),
                            row.get::<String>(2),
                            row.get::<String>(3),
                            row.get::<String>(4),
                        ) {
                            fks_by_table.entry(tbl).or_default().push(ForeignKeyInfo {
                                column: col,
                                target_schema: tgt_owner,
                                target_table: tgt_tbl,
                                target_column: tgt_col,
                            });
                        }
                    }
                }
            }

            // Comments
            let mut col_comments: std::collections::HashMap<(String, String), String> =
                std::collections::HashMap::new();
            if let Ok(cc_cursor) = guard.query(
                "SELECT table_name, column_name, comments FROM user_col_comments WHERE comments IS NOT NULL",
                &[],
            ) {
                for row_res in cc_cursor.flatten() {
                    if let (Ok(t), Ok(c), Ok(d)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                    ) {
                        col_comments.insert((t, c), d);
                    }
                }
            }
            let mut tbl_comments: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            if let Ok(tc_cursor) = guard.query(
                "SELECT table_name, comments FROM user_tab_comments WHERE comments IS NOT NULL",
                &[],
            ) {
                for row_res in tc_cursor.flatten() {
                    if let (Ok(t), Ok(d)) = (row_res.get::<String>(0), row_res.get::<String>(1)) {
                        tbl_comments.insert(t, d);
                    }
                }
            }

            // Columns
            let mut cols_by_table: BTreeMap<String, Vec<ColumnInfo>> = BTreeMap::new();
            let col_cursor = guard
                .query(
                    "SELECT table_name, column_name, data_type, nullable
                     FROM user_tab_columns
                     ORDER BY table_name, column_id",
                    &[],
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            for row_res in col_cursor {
                let row = row_res.map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let tbl: String = row
                    .get(0)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let col: String = row
                    .get(1)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let dtype: String = row
                    .get(2)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let nullable_str: String = row.get(3).unwrap_or_else(|_| "Y".to_string());
                let is_pk = pk_cols.contains(&(tbl.clone(), col.clone()));
                let comment = col_comments.get(&(tbl.clone(), col.clone())).cloned();
                cols_by_table.entry(tbl).or_default().push(ColumnInfo {
                    name: col,
                    data_type: dtype,
                    nullable: nullable_str.eq_ignore_ascii_case("Y"),
                    is_primary_key: is_pk,
                    default_value: None,
                    comment,
                });
            }

            // Indexes
            let mut idxs_by_table: BTreeMap<String, Vec<IndexInfo>> = BTreeMap::new();
            if let Ok(idx_cursor) = guard.query(
                "SELECT i.table_name, i.index_name, i.uniqueness, c.column_name
                 FROM user_indexes i
                 JOIN user_ind_columns c ON i.index_name = c.index_name
                 ORDER BY i.table_name, i.index_name, c.column_position",
                &[],
            ) {
                for row_res in idx_cursor {
                    if let Ok(row) = row_res {
                        if let (Ok(tbl), Ok(idx_name), Ok(uniq), Ok(col)) = (
                            row.get::<String>(0),
                            row.get::<String>(1),
                            row.get::<String>(2),
                            row.get::<String>(3),
                        ) {
                            let entry = idxs_by_table.entry(tbl).or_default();
                            if let Some(existing) = entry.iter_mut().find(|ix| ix.name == idx_name)
                            {
                                existing.columns.push(col);
                            } else {
                                entry.push(IndexInfo {
                                    is_primary: idx_name.to_ascii_uppercase().contains("PK"),
                                    is_unique: uniq.eq_ignore_ascii_case("UNIQUE"),
                                    name: idx_name,
                                    columns: vec![col],
                                });
                            }
                        }
                    }
                }
            }

            // Triggers
            let mut trgs_by_table: BTreeMap<String, Vec<TriggerInfo>> = BTreeMap::new();
            if let Ok(trg_cursor) = guard.query(
                "SELECT table_name, trigger_name, trigger_type, triggering_event
                 FROM user_triggers
                 ORDER BY table_name, trigger_name",
                &[],
            ) {
                for row_res in trg_cursor {
                    if let Ok(row) = row_res {
                        if let (Ok(tbl), Ok(name), Ok(timing), Ok(event)) = (
                            row.get::<String>(0),
                            row.get::<String>(1),
                            row.get::<String>(2),
                            row.get::<String>(3),
                        ) {
                            trgs_by_table.entry(tbl).or_default().push(TriggerInfo {
                                name,
                                timing,
                                event,
                            });
                        }
                    }
                }
            }

            // Functions & Procedures
            let mut routines: Vec<RoutineInfo> = Vec::new();
            if let Ok(r_cursor) = guard.query(
                "SELECT object_name, object_type
                 FROM user_objects
                 WHERE object_type IN ('FUNCTION', 'PROCEDURE')
                 ORDER BY object_type, object_name",
                &[],
            ) {
                for row_res in r_cursor {
                    if let Ok(row) = row_res {
                        if let (Ok(name), Ok(kind)) = (row.get::<String>(0), row.get::<String>(1)) {
                            routines.push(RoutineInfo {
                                name,
                                kind,
                                return_type: None,
                                arguments: String::new(),
                            });
                        }
                    }
                }
            }

            // Sequences
            let mut sequences: Vec<SequenceInfo> = Vec::new();
            if let Ok(seq_cursor) = guard.query(
                "SELECT sequence_name FROM user_sequences ORDER BY sequence_name",
                &[],
            ) {
                for row_res in seq_cursor {
                    if let Ok(row) = row_res {
                        if let Ok(name) = row.get::<String>(0) {
                            sequences.push(SequenceInfo { name });
                        }
                    }
                }
            }

            let tables: Vec<TableInfo> = objects
                .into_iter()
                .map(|(name, kind, row_estimate)| {
                    let columns = cols_by_table.remove(&name).unwrap_or_default();
                    let foreign_keys = fks_by_table.remove(&name).unwrap_or_default();
                    let indexes = idxs_by_table.remove(&name).unwrap_or_default();
                    let triggers = trgs_by_table.remove(&name).unwrap_or_default();
                    let comment = tbl_comments.get(&name).cloned();
                    TableInfo {
                        schema: owner.clone(),
                        name,
                        kind,
                        columns,
                        foreign_keys,
                        indexes,
                        triggers,
                        row_estimate,
                        comment,
                    }
                })
                .collect();

            Ok(vec![SchemaInfo {
                name: owner,
                tables: tables.into(),
                routines: routines.into(),
                sequences: sequences.into(),
            }])
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn set_active_schema(&self, schema: &str) -> Result<(), DbError> {
        let trimmed = schema.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "ALTER SESSION SET CURRENT_SCHEMA = {}",
            quote_ident(trimmed)
        );
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;
            guard
                .execute(&sql, &[])
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            Ok(())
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
        let obj_type = kind.to_ascii_uppercase();
        let obj_name = name.to_string();
        let obj_schema = schema.to_string();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;
            let sql = format!(
                "SELECT DBMS_METADATA.GET_DDL('{}', '{}') FROM dual",
                obj_type.replace('\'', "''"),
                obj_name.replace('\'', "''")
            );
            let ddl = guard
                .query(&sql, &[])
                .ok()
                .and_then(|mut cur| cur.next().and_then(|r| r.ok()))
                .and_then(|row| row.get::<String>(0).ok());
            Ok(ddl.unwrap_or_else(|| {
                format!(
                    "-- DDL unavailable via DBMS_METADATA for {obj_type} {obj_schema}.{obj_name}"
                )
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
            if !is_read_only_sql(trimmed, EngineKind::Oracle) {
                return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
            }
        }

        let cleaned = normalize_oracle_sql(trimmed);
        let conn = Arc::clone(&self.conn);
        let in_manual_tx = self.in_manual_tx.load(Ordering::SeqCst);
        let live_subscribers = Arc::clone(&self.live_subscribers);

        tokio::task::spawn_blocking(move || {
            let start = Instant::now();
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;

            let upper = cleaned.to_ascii_uppercase();
            if upper.starts_with("EXPLAIN PLAN") {
                guard
                    .execute(&cleaned, &[])
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let cursor = guard
                    .query(
                        "SELECT PLAN_TABLE_OUTPUT FROM TABLE(DBMS_XPLAN.DISPLAY())",
                        &[],
                    )
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                return collect_cursor(cursor, max_rows, start);
            }

            let is_query = upper.starts_with("SELECT") || upper.starts_with("WITH");
            if is_query {
                let cursor = guard
                    .query(&cleaned, &[])
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let mut res = collect_cursor(cursor, max_rows, start)?;
                res.messages = drain_oracle_dbms_output(&guard, &live_subscribers);
                Ok(res)
            } else {
                let exec_res = guard
                    .execute(&cleaned, &[])
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                if !in_manual_tx {
                    guard
                        .commit()
                        .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                }
                let messages = drain_oracle_dbms_output(&guard, &live_subscribers);
                Ok(QueryResult::command_ok(
                    exec_res.rows_affected(),
                    start.elapsed().as_millis() as u64,
                )
                .with_messages(messages))
            }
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
        let qname = if schema.is_empty() {
            quote_ident(table)
        } else {
            format!("{}.{}", quote_ident(schema), quote_ident(table))
        };
        let sql = format!("SELECT * FROM {qname} FETCH FIRST {limit} ROWS ONLY");
        self.execute_query(&sql, limit).await
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    async fn begin_transaction(&self) -> Result<(), DbError> {
        // Oracle starts a transaction implicitly on the first DML statement;
        // marking manual mode suppresses auto-commit until explicit commit/rollback.
        self.in_manual_tx.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn commit_transaction(&self) -> Result<(), DbError> {
        let conn = Arc::clone(&self.conn);
        let in_tx = Arc::clone(&self.in_manual_tx);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;
            let res = guard
                .commit()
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
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;
            let res = guard
                .rollback()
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
        let stmts: Vec<String> = statements.iter().map(|s| normalize_oracle_sql(s)).collect();
        let already_in_tx = self.in_manual_tx.load(Ordering::SeqCst);

        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;

            if already_in_tx {
                guard
                    .execute("SAVEPOINT opengrip_apply", &[])
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let mut total = 0u64;
                for sql in &stmts {
                    match guard.execute(sql, &[]) {
                        Ok(res) => total += res.rows_affected(),
                        Err(err) => {
                            let _ = guard.execute("ROLLBACK TO SAVEPOINT opengrip_apply", &[]);
                            return Err(DbError::QueryFailed(err.to_string()));
                        }
                    }
                }
                Ok(total)
            } else {
                let mut total = 0u64;
                for sql in &stmts {
                    match guard.execute(sql, &[]) {
                        Ok(res) => total += res.rows_affected(),
                        Err(err) => {
                            let _ = guard.rollback();
                            return Err(DbError::QueryFailed(err.to_string()));
                        }
                    }
                }
                guard
                    .commit()
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                Ok(total)
            }
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn load_sessions(&self) -> Result<Vec<SessionInfo>, DbError> {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;
            let sql = "SELECT TO_CHAR(s.SID) || ',' || TO_CHAR(s.SERIAL#), \
                       NVL(s.USERNAME, 'SYSTEM'), \
                       NVL(s.SCHEMANAME, ''), \
                       NVL(s.STATUS, ''), \
                       TO_CHAR(NVL(s.LAST_CALL_ET, 0)) || 's', \
                       NVL(SUBSTR(q.SQL_TEXT, 1, 240), NVL(s.PROGRAM, '')) \
                       FROM V$SESSION s LEFT JOIN V$SQL q ON s.SQL_ID = q.SQL_ID \
                       WHERE s.TYPE = 'USER' FETCH FIRST 100 ROWS ONLY";
            let cursor = guard
                .query(sql, &[])
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            let mut out = Vec::new();
            for row_res in cursor {
                if let Ok(row) = row_res {
                    out.push(SessionInfo {
                        pid: row.get::<String>(0).unwrap_or_default(),
                        user: row.get::<String>(1).unwrap_or_default(),
                        database: row.get::<String>(2).unwrap_or_default(),
                        state: row.get::<String>(3).unwrap_or_default(),
                        duration: row.get::<String>(4).unwrap_or_default(),
                        query: row.get::<String>(5).unwrap_or_default(),
                    });
                }
            }
            Ok(out)
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn kill_session(&self, pid: &str) -> Result<(), DbError> {
        if self.read_only {
            return Err(DbError::ReadOnlyViolation(format!(
                "ALTER SYSTEM KILL SESSION '{pid}'"
            )));
        }
        let cleaned: String = pid
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == ',')
            .collect();
        if !cleaned.contains(',') {
            return Err(DbError::InvalidConfig(format!(
                "Oracle session ID must be SID,SERIAL# (got '{pid}')"
            )));
        }
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;
            let sql = format!("ALTER SYSTEM KILL SESSION '{cleaned}' IMMEDIATE");
            guard
                .execute(&sql, &[])
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            Ok(())
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }
}

/// Drain Oracle `DBMS_OUTPUT` buffer lines (populated by `DBMS_OUTPUT.PUT_LINE(...)`).
fn drain_oracle_dbms_output(
    conn: &OracleConnection,
    live_subscribers: &LiveMessageSubscribers,
) -> Vec<String> {
    let mut messages = Vec::new();
    // Query buffered lines using standard SYS.DBMS_OUTPUT.GET_LINES via a pipelined/table helper if available,
    // or fallback to single-line anonymous cursor fetch.
    let fetch_sql = "SELECT COLUMN_VALUE FROM TABLE(SYS.DBMS_OUTPUT.GET_LINES_TABLE())";
    if let Ok(cursor) = conn.query(fetch_sql, &[]) {
        for row in cursor.flatten() {
            if let Ok(Some(line)) = row.get::<Option<String>>(0) {
                messages.push(emit_live_message(
                    live_subscribers,
                    format!("[DBMS_OUTPUT] {line}"),
                ));
            }
        }
    }
    messages
}

/// Strip trailing semicolons from single Oracle SQL statements while keeping PL/SQL blocks intact.
fn normalize_oracle_sql(sql: &str) -> String {
    let trimmed = sql.trim();
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("BEGIN") || upper.starts_with("DECLARE") {
        trimmed.to_string()
    } else {
        trimmed.trim_end_matches(';').trim().to_string()
    }
}

fn collect_cursor(
    cursor: oracledb::Cursor,
    max_rows: usize,
    start: Instant,
) -> Result<QueryResult, DbError> {
    let columns: Vec<ColumnMeta> = cursor
        .columns()
        .iter()
        .map(|col| ColumnMeta {
            name: col.name().to_string(),
            type_name: col.data_type(),
            nullable: Some(col.nullable()),
        })
        .collect();
    let col_count = columns.len();

    let mut rows = Vec::with_capacity(max_rows.min(1024));
    let mut truncated = false;

    for row_res in cursor {
        let row = row_res.map_err(|e| DbError::QueryFailed(e.to_string()))?;
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }
        let mut cells = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            cells.push(decode_oracle_cell(&row, idx));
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
}

fn decode_oracle_cell(row: &OracleRow, idx: usize) -> CellValue {
    let col_type = row
        .columns()
        .get(idx)
        .map(|c| c.data_type().to_ascii_uppercase())
        .unwrap_or_default();

    if col_type.contains("DATE") || col_type.contains("TIMESTAMP") {
        if let Ok(opt) = row.get::<Option<oracledb::OracleTimestamp>>(idx) {
            return match opt {
                Some(ts) => CellValue::Timestamp(Arc::from(ts.to_string())),
                None => CellValue::Null,
            };
        }
    }

    if col_type.contains("BOOL") {
        if let Ok(opt) = row.get::<Option<bool>>(idx) {
            return opt.map(CellValue::Bool).unwrap_or(CellValue::Null);
        }
    }

    if col_type.contains("BINARY_FLOAT") || col_type.contains("BINARY_DOUBLE") {
        if let Ok(opt) = row.get::<Option<f64>>(idx) {
            return opt.map(CellValue::Float).unwrap_or(CellValue::Null);
        }
    }

    if col_type.contains("NUMBER") || col_type.contains("INT") {
        if let Ok(opt) = row.get::<Option<i64>>(idx) {
            return opt.map(CellValue::Int).unwrap_or(CellValue::Null);
        }
        if let Ok(opt) = row.get::<Option<String>>(idx) {
            return match opt {
                Some(s) => CellValue::Decimal(Arc::from(s)),
                None => CellValue::Null,
            };
        }
    }

    if col_type.contains("JSON") {
        if let Ok(opt) = row.get::<Option<oracledb::JsonValue>>(idx) {
            return match opt {
                Some(jv) => CellValue::Json(Arc::from(format!("{jv:?}"))),
                None => CellValue::Null,
            };
        }
    }

    if col_type.contains("RAW") || col_type.contains("BLOB") {
        if let Ok(opt) = row.get::<Option<Vec<u8>>>(idx) {
            return match opt {
                Some(bytes) => CellValue::Bytes(Arc::from(bytes)),
                None => CellValue::Null,
            };
        }
    }

    if let Ok(opt) = row.get::<Option<String>>(idx) {
        return match opt {
            Some(s) => CellValue::Text(Arc::from(s)),
            None => CellValue::Null,
        };
    }

    if let Ok(opt) = row.get::<Option<f64>>(idx) {
        return opt.map(CellValue::Float).unwrap_or(CellValue::Null);
    }

    if let Ok(opt) = row.get::<Option<Vec<u8>>>(idx) {
        return match opt {
            Some(bytes) => CellValue::Bytes(Arc::from(bytes)),
            None => CellValue::Null,
        };
    }

    CellValue::Null
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_string_uses_tcps_only_when_tls_is_on() {
        assert_eq!(
            oracle_connect_string("db", 1521, "ORCL", false),
            "db:1521/ORCL"
        );
        assert_eq!(
            oracle_connect_string("db", 2484, "ORCL", true),
            "tcps://db:2484/ORCL"
        );
    }

    #[test]
    fn oracledb_accepts_service_sid_tns_and_url_only_connect_strings() {
        let svc = oracle_connect_string_for(
            OracleConnectionType::ServiceName,
            "db.example.com",
            2484,
            "ORCL",
            true,
            None,
        )
        .unwrap();
        OracleConfig::default()
            .set_credentials("u", "p")
            .set_connect_string(&svc)
            .expect("tcps easy connect string must parse");

        let sid = oracle_connect_string_for(
            OracleConnectionType::Sid,
            "db.example.com",
            1521,
            "XE",
            false,
            None,
        )
        .unwrap();
        assert!(sid.contains("(SID=XE)"));
        OracleConfig::default()
            .set_credentials("u", "p")
            .set_connect_string(&sid)
            .expect("SID connect descriptor must parse");

        let tns_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            tns_dir.path().join("tnsnames.ora"),
            "ERP_PROD = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=erp.internal)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=ERPDB)))\n",
        )
        .unwrap();
        let tns = oracle_connect_string_for(
            OracleConnectionType::Tns,
            "",
            1521,
            "ERP_PROD",
            false,
            Some(tns_dir.path()),
        )
        .unwrap();
        OracleConfig::default()
            .set_credentials("u", "p")
            .set_connect_string(&tns)
            .expect("TNS descriptor must parse");

        let raw = oracle_connect_string_for(
            OracleConnectionType::UrlOnly,
            "",
            1521,
            "oracles://db.example.com:2484/FREEPDB1",
            false,
            None,
        )
        .unwrap();
        assert_eq!(raw, "tcps://db.example.com:2484/FREEPDB1");
        OracleConfig::default()
            .set_credentials("u", "p")
            .set_connect_string(&raw)
            .expect("URL Only string must parse");

        assert!(
            oracle_connect_string_for(OracleConnectionType::UrlOnly, "", 1521, "  ", false, None)
                .is_err()
        );
    }

    #[test]
    fn normalize_oracle_sql_strips_semicolon_except_plsql_blocks() {
        assert_eq!(
            normalize_oracle_sql("  SELECT 1 FROM DUAL;  "),
            "SELECT 1 FROM DUAL"
        );
        assert_eq!(normalize_oracle_sql("SELECT 1;;;"), "SELECT 1");
        assert_eq!(
            normalize_oracle_sql("  BEGIN DBMS_OUTPUT.PUT_LINE('hi'); END;  "),
            "BEGIN DBMS_OUTPUT.PUT_LINE('hi'); END;"
        );
        assert_eq!(
            normalize_oracle_sql("declare x number := 1; begin null; end;"),
            "declare x number := 1; begin null; end;"
        );
    }

    #[test]
    fn classify_oracle_connect_errors_and_new_password_config() {
        assert!(matches!(
            classify_oracle_connect_error("ORA-28001: the password has expired"),
            DbError::PasswordExpired {
                can_change_in_band: true,
                ..
            }
        ));
        assert!(matches!(
            classify_oracle_connect_error("ora-01017: invalid username/password; logon denied"),
            DbError::AuthenticationFailed(_)
        ));
        assert!(matches!(
            classify_oracle_connect_error("ORA-12541: TNS:no listener"),
            DbError::ConnectionFailed(_)
        ));

        // Verify set_new_password builds cleanly with a connect string.
        OracleConfig::default()
            .set_credentials("app_user", "old_pw")
            .set_new_password("new_pw")
            .set_connect_string("localhost:1521/FREEPDB1")
            .expect("set_new_password config must parse");
    }

    #[tokio::test]
    async fn oracle_connect_rejects_wrong_target() {
        let wrong = ConnectionConfig::demo_sqlite();
        assert!(matches!(
            OracleDriver::connect(&wrong).await,
            Err(DbError::InvalidConfig(_))
        ));
        assert!(matches!(
            OracleDriver::connect_changing_password(&wrong, "new_pw").await,
            Err(DbError::InvalidConfig(_))
        ));
    }
}
