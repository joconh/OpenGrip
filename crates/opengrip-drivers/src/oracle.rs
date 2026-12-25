use crate::ssh::SshTunnel;
use crate::{LiveMessageSubscribers, emit_live_message, new_live_subscribers, subscribe_live};
use async_trait::async_trait;
use opengrip_core::{
    AuthType, CancelHandle, CellValue, ColumnInfo, ColumnMeta, ConnectionConfig, ConnectionTarget,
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

/// Built-in Oracle internal schemas excluded from bulk `ALL_*` metadata queries
/// (unless explicitly matching the connected user's own schema).
const ORACLE_BUILTIN_SCHEMAS: &[&str] = &[
    "ANONYMOUS",
    "APPQOSSYS",
    "AUDSYS",
    "CTXSYS",
    "DBSFWUSER",
    "DBSNMP",
    "DIP",
    "DVF",
    "DVSYS",
    "EXFSYS",
    "FLOWS_FILES",
    "GGSYS",
    "GSMADMIN_INTERNAL",
    "GSMCATUSER",
    "GSMUSER",
    "LBACSYS",
    "MDDATA",
    "MDSYS",
    "MGMT_VIEW",
    "OJVMSYS",
    "OLAPSYS",
    "ORACLE_OCM",
    "ORDDATA",
    "ORDPLUGINS",
    "ORDSYS",
    "OUTLN",
    "OWBSYS",
    "OWBSYS_AUDIT",
    "PUBLIC",
    "REMOTE_SCHEDULER_AGENT",
    "SI_INFORMTN_SCHEMA",
    "SPATIAL_CSW_ADMIN_USR",
    "SPATIAL_WFS_ADMIN_USR",
    "SYS",
    "SYS$UMF",
    "SYSBACKUP",
    "SYSDG",
    "SYSKM",
    "SYSRAC",
    "SYSTEM",
    "WMSYS",
    "XDB",
    "XS$NULL",
];

pub(crate) fn is_oracle_builtin_schema(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    ORACLE_BUILTIN_SCHEMAS.contains(&upper.as_str())
        || upper.starts_with("APEX_")
        || upper.starts_with("FLOWS_")
}

/// Build an Oracle SQL `WHERE` predicate (for the given `owner_col`, e.g. `owner` or `c.owner`)
/// that selects all accessible user schemas plus the connected user's own schema.
///
/// On Oracle 12c+ (`has_oracle_maintained == true`), uses `ALL_USERS.ORACLE_MAINTAINED = 'N'`;
/// on Oracle 11g, falls back to excluding [`ORACLE_BUILTIN_SCHEMAS`].
pub(crate) fn oracle_owner_filter_sql(
    owner_col: &str,
    current_owner: &str,
    has_oracle_maintained: bool,
) -> String {
    let escaped_owner = current_owner.replace('\'', "''");
    if has_oracle_maintained {
        format!(
            "({owner_col} = '{escaped_owner}' OR {owner_col} IN (SELECT username FROM all_users WHERE oracle_maintained = 'N'))"
        )
    } else {
        let excluded: Vec<String> = ORACLE_BUILTIN_SCHEMAS
            .iter()
            .filter(|s| !s.eq_ignore_ascii_case(current_owner))
            .map(|s| format!("'{s}'"))
            .collect();
        format!(
            "({owner_col} = '{escaped_owner}' OR ({owner_col} NOT IN ({}) AND {owner_col} NOT LIKE 'APEX_%' AND {owner_col} NOT LIKE 'FLOWS_%'))",
            excluded.join(", ")
        )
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
    cancel: tokio::sync::watch::Sender<u64>,
    cancel_meta: Option<(usize, usize, String, String, String, bool)>,
    rt_handle: tokio::runtime::Handle,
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

        let cs_for_cancel = connect_str.clone();
        let user_for_cancel = user.clone();
        let pass_for_cancel = password.clone();
        let (conn, sid_serial) = tokio::time::timeout(
            crate::CONNECT_TIMEOUT,
            tokio::task::spawn_blocking(move || {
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
                let c = oracledb::connect(cfg)
                    .map_err(|e| classify_oracle_connect_error(e.to_string()))?;
                // Enable Oracle DBMS_OUTPUT buffer so PL/SQL `DBMS_OUTPUT.PUT_LINE(...)` logs are captured.
                let _ = c.execute("BEGIN DBMS_OUTPUT.ENABLE(NULL); END;", &[]);
                let sid_serial = match (c.session_id(), c.serial_num()) {
                    (Ok(sid), Ok(serial)) => Some((sid, serial)),
                    _ => None,
                };
                Ok::<_, DbError>((c, sid_serial))
            }),
        )
        .await
        .map_err(|_| {
            DbError::ConnectionFailed(format!(
                "Oracle connection timed out after {:.1}s",
                crate::CONNECT_TIMEOUT.as_secs_f64()
            ))
        })?
        .map_err(|e| DbError::ConnectionFailed(e.to_string()))??;

        let cancel_meta = sid_serial.map(|(sid, serial)| {
            (
                sid,
                serial,
                cs_for_cancel,
                user_for_cancel,
                pass_for_cancel,
                no_auth,
            )
        });

        Ok(Self {
            label: config.name.clone(),
            read_only: config.read_only,
            schema_owner,
            conn: Arc::new(Mutex::new(conn)),
            in_manual_tx: Arc::new(AtomicBool::new(false)),
            cancel: tokio::sync::watch::Sender::new(0),
            cancel_meta,
            rt_handle: tokio::runtime::Handle::current(),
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

    fn cancel_handle(&self) -> Option<CancelHandle> {
        let cancel = self.cancel.clone();
        let meta = self.cancel_meta.clone();
        let rt_handle = self.rt_handle.clone();
        Some(CancelHandle::new(move || {
            cancel.send_modify(|n| *n += 1);
            if let Some((sid, serial, cs, user, pass, no_auth)) = meta.clone() {
                rt_handle.spawn_blocking(move || {
                    let base = if no_auth {
                        OracleConfig::default()
                    } else {
                        OracleConfig::default().set_credentials(&user, &pass)
                    };
                    if let Ok(cfg) = base.set_connect_string(&cs)
                        && let Ok(ctrl) = oracledb::connect(cfg)
                    {
                        let _ = ctrl
                            .execute(&format!("ALTER SYSTEM CANCEL SQL '{sid}, {serial}'"), &[]);
                    }
                });
            }
        }))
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

            // 1. Discover all accessible schemas from ALL_USERS (Oracle 12c+ has ORACLE_MAINTAINED).
            let mut schema_names: BTreeMap<String, ()> = BTreeMap::new();
            let has_oracle_maintained = match guard.query(
                "SELECT username, oracle_maintained FROM all_users ORDER BY username",
                &[],
            ) {
                Ok(cursor) => {
                    for row_res in cursor.flatten() {
                        if let Ok(uname) = row_res.get::<String>(0) {
                            let maintained = row_res
                                .get::<String>(1)
                                .map(|v| v.eq_ignore_ascii_case("Y"))
                                .unwrap_or(false);
                            if !maintained || uname.eq_ignore_ascii_case(&owner) {
                                schema_names.insert(uname, ());
                            }
                        }
                    }
                    true
                }
                Err(_) => {
                    if let Ok(cursor) =
                        guard.query("SELECT username FROM all_users ORDER BY username", &[])
                    {
                        for row_res in cursor.flatten() {
                            if let Ok(uname) = row_res.get::<String>(0)
                                && (!is_oracle_builtin_schema(&uname)
                                    || uname.eq_ignore_ascii_case(&owner))
                                {
                                    schema_names.insert(uname, ());
                                }
                        }
                    }
                    false
                }
            };
            if !owner.is_empty() {
                schema_names.insert(owner.clone(), ());
            }

            let filter_owner = oracle_owner_filter_sql("owner", &owner, has_oracle_maintained);
            let filter_c_owner = oracle_owner_filter_sql("c.owner", &owner, has_oracle_maintained);
            let filter_i_owner = oracle_owner_filter_sql("i.owner", &owner, has_oracle_maintained);

            // 2. Tables and views across all accessible schemas
            let mut objects: Vec<(String, String, TableKind, Option<i64>)> = Vec::new();
            let tbl_sql = format!(
                "SELECT owner, table_name, num_rows FROM all_tables WHERE {filter_owner} ORDER BY owner, table_name"
            );
            let tbl_cursor = guard
                .query(&tbl_sql, &[])
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            for row_res in tbl_cursor {
                let row = row_res.map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let sch: String = row
                    .get(0)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let name: String = row
                    .get(1)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let num_rows: Option<i64> = row.get(2).ok().flatten();
                schema_names.insert(sch.clone(), ());
                objects.push((sch, name, TableKind::Table, num_rows));
            }

            let view_sql = format!(
                "SELECT owner, view_name FROM all_views WHERE {filter_owner} ORDER BY owner, view_name"
            );
            if let Ok(view_cursor) = guard.query(&view_sql, &[]) {
                for row_res in view_cursor.flatten() {
                    if let (Ok(sch), Ok(name)) =
                        (row_res.get::<String>(0), row_res.get::<String>(1))
                    {
                        schema_names.insert(sch.clone(), ());
                        objects.push((sch, name, TableKind::View, None));
                    }
                }
            }

            // 3. Primary keys keyed by (owner, table_name, column_name)
            let mut pk_cols: HashSet<(String, String, String)> = HashSet::new();
            let pk_sql = format!(
                "SELECT c.owner, cc.table_name, cc.column_name
                 FROM all_constraints c
                 JOIN all_cons_columns cc
                   ON c.owner = cc.owner AND c.constraint_name = cc.constraint_name
                 WHERE c.constraint_type = 'P' AND {filter_c_owner}"
            );
            if let Ok(pk_cursor) = guard.query(&pk_sql, &[]) {
                for row_res in pk_cursor.flatten() {
                    if let (Ok(sch), Ok(tbl), Ok(col)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                    ) {
                        pk_cols.insert((sch, tbl, col));
                    }
                }
            }

            // 4. Foreign keys keyed by (owner, table_name)
            let mut fks_by_table: BTreeMap<(String, String), Vec<ForeignKeyInfo>> = BTreeMap::new();
            let fk_sql = format!(
                "SELECT c.owner, a.table_name, a.column_name, c_pk.owner, c_pk.table_name, b.column_name
                 FROM all_cons_columns a
                 JOIN all_constraints c
                   ON a.owner = c.owner AND a.constraint_name = c.constraint_name
                 JOIN all_constraints c_pk
                   ON c.r_owner = c_pk.owner AND c.r_constraint_name = c_pk.constraint_name
                 JOIN all_cons_columns b
                   ON c_pk.owner = b.owner AND c_pk.constraint_name = b.constraint_name
                  AND a.position = b.position
                 WHERE c.constraint_type = 'R' AND {filter_c_owner}"
            );
            if let Ok(fk_cursor) = guard.query(&fk_sql, &[]) {
                for row_res in fk_cursor.flatten() {
                    if let (Ok(sch), Ok(tbl), Ok(col), Ok(tgt_owner), Ok(tgt_tbl), Ok(tgt_col)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                        row_res.get::<String>(3),
                        row_res.get::<String>(4),
                        row_res.get::<String>(5),
                    ) {
                        fks_by_table
                            .entry((sch, tbl))
                            .or_default()
                            .push(ForeignKeyInfo {
                                column: col,
                                target_schema: tgt_owner,
                                target_table: tgt_tbl,
                                target_column: tgt_col,
                            });
                    }
                }
            }

            // 5. Comments keyed by (owner, table_name[, column_name])
            let mut col_comments: std::collections::HashMap<(String, String, String), String> =
                std::collections::HashMap::new();
            let cc_sql = format!(
                "SELECT owner, table_name, column_name, comments
                 FROM all_col_comments
                 WHERE comments IS NOT NULL AND {filter_owner}"
            );
            if let Ok(cc_cursor) = guard.query(&cc_sql, &[]) {
                for row_res in cc_cursor.flatten() {
                    if let (Ok(sch), Ok(t), Ok(c), Ok(d)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                        row_res.get::<String>(3),
                    ) {
                        col_comments.insert((sch, t, c), d);
                    }
                }
            }
            let mut tbl_comments: std::collections::HashMap<(String, String), String> =
                std::collections::HashMap::new();
            let tc_sql = format!(
                "SELECT owner, table_name, comments
                 FROM all_tab_comments
                 WHERE comments IS NOT NULL AND {filter_owner}"
            );
            if let Ok(tc_cursor) = guard.query(&tc_sql, &[]) {
                for row_res in tc_cursor.flatten() {
                    if let (Ok(sch), Ok(t), Ok(d)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                    ) {
                        tbl_comments.insert((sch, t), d);
                    }
                }
            }

            // 6. Columns keyed by (owner, table_name)
            let mut cols_by_table: BTreeMap<(String, String), Vec<ColumnInfo>> = BTreeMap::new();
            let col_sql = format!(
                "SELECT owner, table_name, column_name, data_type, nullable
                 FROM all_tab_columns
                 WHERE {filter_owner}
                 ORDER BY owner, table_name, column_id"
            );
            let col_cursor = guard
                .query(&col_sql, &[])
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            for row_res in col_cursor {
                let row = row_res.map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let sch: String = row
                    .get(0)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let tbl: String = row
                    .get(1)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let col: String = row
                    .get(2)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let dtype: String = row
                    .get(3)
                    .map_err(|e| DbError::QueryFailed(e.to_string()))?;
                let nullable_str: String = row.get(4).unwrap_or_else(|_| "Y".to_string());
                let is_pk = pk_cols.contains(&(sch.clone(), tbl.clone(), col.clone()));
                let comment = col_comments
                    .get(&(sch.clone(), tbl.clone(), col.clone()))
                    .cloned();
                cols_by_table.entry((sch, tbl)).or_default().push(ColumnInfo {
                    name: col,
                    data_type: dtype,
                    nullable: nullable_str.eq_ignore_ascii_case("Y"),
                    is_primary_key: is_pk,
                    default_value: None,
                    comment,
                    enum_values: Vec::new(),
                });
            }

            // 7. Indexes keyed by (owner, table_name)
            let mut idxs_by_table: BTreeMap<(String, String), Vec<IndexInfo>> = BTreeMap::new();
            let idx_sql = format!(
                "SELECT i.table_owner, i.table_name, i.index_name, i.uniqueness, c.column_name
                 FROM all_indexes i
                 JOIN all_ind_columns c
                   ON i.owner = c.index_owner AND i.index_name = c.index_name
                 WHERE {filter_i_owner}
                 ORDER BY i.table_owner, i.table_name, i.index_name, c.column_position"
            );
            if let Ok(idx_cursor) = guard.query(&idx_sql, &[]) {
                for row_res in idx_cursor.flatten() {
                    if let (Ok(sch), Ok(tbl), Ok(idx_name), Ok(uniq), Ok(col)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                        row_res.get::<String>(3),
                        row_res.get::<String>(4),
                    ) {
                        let entry = idxs_by_table.entry((sch, tbl)).or_default();
                        if let Some(existing) = entry.iter_mut().find(|ix| ix.name == idx_name) {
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

            // 8. Triggers keyed by (table_owner, table_name)
            let mut trgs_by_table: BTreeMap<(String, String), Vec<TriggerInfo>> = BTreeMap::new();
            let trg_sql = format!(
                "SELECT table_owner, table_name, trigger_name, trigger_type, triggering_event
                 FROM all_triggers
                 WHERE {filter_owner}
                 ORDER BY table_owner, table_name, trigger_name"
            );
            if let Ok(trg_cursor) = guard.query(&trg_sql, &[]) {
                for row_res in trg_cursor.flatten() {
                    if let (Ok(sch), Ok(tbl), Ok(name), Ok(timing), Ok(event)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                        row_res.get::<String>(3),
                        row_res.get::<String>(4),
                    ) {
                        trgs_by_table
                            .entry((sch, tbl))
                            .or_default()
                            .push(TriggerInfo {
                                name,
                                timing,
                                event,
                            });
                    }
                }
            }

            // 9. Functions, Procedures & Packages keyed by owner
            let mut routines_by_schema: BTreeMap<String, Vec<RoutineInfo>> = BTreeMap::new();
            let r_sql = format!(
                "SELECT owner, object_name, object_type
                 FROM all_objects
                 WHERE object_type IN ('FUNCTION', 'PROCEDURE', 'PACKAGE') AND {filter_owner}
                 ORDER BY owner, object_type, object_name"
            );
            if let Ok(r_cursor) = guard.query(&r_sql, &[]) {
                for row_res in r_cursor.flatten() {
                    if let (Ok(sch), Ok(name), Ok(kind)) = (
                        row_res.get::<String>(0),
                        row_res.get::<String>(1),
                        row_res.get::<String>(2),
                    ) {
                        schema_names.insert(sch.clone(), ());
                        routines_by_schema
                            .entry(sch)
                            .or_default()
                            .push(RoutineInfo {
                                name,
                                kind,
                                return_type: None,
                                arguments: String::new(),
                            });
                    }
                }
            }

            // 10. Sequences keyed by sequence_owner
            let mut sequences_by_schema: BTreeMap<String, Vec<SequenceInfo>> = BTreeMap::new();
            let filter_seq_owner =
                oracle_owner_filter_sql("sequence_owner", &owner, has_oracle_maintained);
            let seq_sql = format!(
                "SELECT sequence_owner, sequence_name
                 FROM all_sequences
                 WHERE {filter_seq_owner}
                 ORDER BY sequence_owner, sequence_name"
            );
            if let Ok(seq_cursor) = guard.query(&seq_sql, &[]) {
                for row_res in seq_cursor.flatten() {
                    if let (Ok(sch), Ok(name)) =
                        (row_res.get::<String>(0), row_res.get::<String>(1))
                    {
                        schema_names.insert(sch.clone(), ());
                        sequences_by_schema
                            .entry(sch)
                            .or_default()
                            .push(SequenceInfo { name });
                    }
                }
            }

            // 11. Group tables by schema and order with the connected user's schema first
            let mut tables_by_schema: BTreeMap<String, Vec<TableInfo>> = BTreeMap::new();
            for (sch, name, kind, row_estimate) in objects {
                let key = (sch.clone(), name.clone());
                let columns = cols_by_table.remove(&key).unwrap_or_default();
                let foreign_keys = fks_by_table.remove(&key).unwrap_or_default();
                let indexes = idxs_by_table.remove(&key).unwrap_or_default();
                let triggers = trgs_by_table.remove(&key).unwrap_or_default();
                let comment = tbl_comments.get(&key).cloned();
                tables_by_schema.entry(sch.clone()).or_default().push(TableInfo {
                    schema: sch,
                    name,
                    kind,
                    columns,
                    foreign_keys,
                    indexes,
                    triggers,
                    row_estimate,
                    comment,
                    check_constraints: Vec::new(),
                });
            }

            let mut ordered_names: Vec<String> = schema_names.into_keys().collect();
            if let Some(pos) = ordered_names
                .iter()
                .position(|s| s.eq_ignore_ascii_case(&owner))
            {
                let own = ordered_names.remove(pos);
                ordered_names.insert(0, own);
            }

            let schemas: Vec<SchemaInfo> = ordered_names
                .into_iter()
                .map(|sch| {
                    let tables = tables_by_schema.remove(&sch).unwrap_or_default();
                    let routines = routines_by_schema.remove(&sch).unwrap_or_default();
                    let sequences = sequences_by_schema.remove(&sch).unwrap_or_default();
                    SchemaInfo {
                        name: sch,
                        tables: tables.into(),
                        routines: routines.into(),
                        sequences: sequences.into(),
                    }
                })
                .collect();

            Ok(schemas)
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
        let candidates: Vec<String> = match kind.to_ascii_uppercase().as_str() {
            "MATERIALIZED VIEW" | "MATERIALIZED_VIEW" => vec!["MATERIALIZED_VIEW".to_string()],
            "ROUTINE" => vec!["FUNCTION".to_string(), "PROCEDURE".to_string()],
            other => vec![other.to_string()],
        };
        let obj_name = name.to_string();
        let obj_schema = schema.to_string();
        let obj_type_label = kind.to_ascii_uppercase();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|_| DbError::QueryFailed("Oracle mutex poisoned".to_string()))?;
            for obj_type in &candidates {
                let sql = if obj_schema.trim().is_empty() {
                    format!(
                        "SELECT DBMS_METADATA.GET_DDL('{}', '{}') FROM dual",
                        obj_type.replace('\'', "''"),
                        obj_name.replace('\'', "''")
                    )
                } else {
                    format!(
                        "SELECT DBMS_METADATA.GET_DDL('{}', '{}', '{}') FROM dual",
                        obj_type.replace('\'', "''"),
                        obj_name.replace('\'', "''"),
                        obj_schema.replace('\'', "''")
                    )
                };
                let ddl = guard
                    .query(&sql, &[])
                    .ok()
                    .and_then(|mut cur| cur.next().and_then(|r| r.ok()))
                    .and_then(|row| row.get::<String>(0).ok());
                if let Some(text) = ddl {
                    return Ok(text);
                }
            }
            Ok(format!(
                "-- DDL unavailable via DBMS_METADATA for {obj_type_label} {obj_schema}.{obj_name}"
            ))
        })
        .await
        .map_err(|e| DbError::QueryFailed(e.to_string()))?
    }

    async fn execute_query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Ok(QueryResult::empty(0));
        }

        if self.read_only && !is_read_only_sql(trimmed, EngineKind::Oracle) {
            return Err(DbError::ReadOnlyViolation(trimmed.to_string()));
        }

        let cleaned = normalize_oracle_sql(trimmed);
        let conn = Arc::clone(&self.conn);
        let in_manual_tx = self.in_manual_tx.load(Ordering::SeqCst);
        let live_subscribers = Arc::clone(&self.live_subscribers);

        let mut cancelled = self.cancel.subscribe();
        let fut = tokio::task::spawn_blocking(move || {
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
        });
        tokio::select! {
            biased;
            _ = cancelled.changed() => Err(DbError::Cancelled),
            res = fut => res.map_err(|e| DbError::QueryFailed(e.to_string()))?,
        }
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
            for row in cursor.flatten() {
                out.push(SessionInfo {
                    pid: row.get::<String>(0).unwrap_or_default(),
                    user: row.get::<String>(1).unwrap_or_default(),
                    database: row.get::<String>(2).unwrap_or_default(),
                    state: row.get::<String>(3).unwrap_or_default(),
                    duration: row.get::<String>(4).unwrap_or_default(),
                    query: row.get::<String>(5).unwrap_or_default(),
                });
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

    if (col_type.contains("DATE") || col_type.contains("TIMESTAMP"))
        && let Ok(opt) = row.get::<Option<oracledb::OracleTimestamp>>(idx)
    {
        return match opt {
            Some(ts) => CellValue::Timestamp(Arc::from(ts.to_string())),
            None => CellValue::Null,
        };
    }

    if col_type.contains("BOOL")
        && let Ok(opt) = row.get::<Option<bool>>(idx)
    {
        return opt.map(CellValue::Bool).unwrap_or(CellValue::Null);
    }

    if (col_type.contains("BINARY_FLOAT") || col_type.contains("BINARY_DOUBLE"))
        && let Ok(opt) = row.get::<Option<f64>>(idx)
    {
        return opt.map(CellValue::Float).unwrap_or(CellValue::Null);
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

    if col_type.contains("JSON")
        && let Ok(opt) = row.get::<Option<oracledb::JsonValue>>(idx)
    {
        return match opt {
            Some(jv) => CellValue::Json(Arc::from(format!("{jv:?}"))),
            None => CellValue::Null,
        };
    }

    if (col_type.contains("RAW") || col_type.contains("BLOB"))
        && let Ok(opt) = row.get::<Option<Vec<u8>>>(idx)
    {
        return match opt {
            Some(bytes) => CellValue::Bytes(Arc::from(bytes)),
            None => CellValue::Null,
        };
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

    #[test]
    fn oracle_schema_filter_covers_12c_and_11g_and_builtin_detection() {
        assert!(is_oracle_builtin_schema("SYS"));
        assert!(is_oracle_builtin_schema("mdsys"));
        assert!(is_oracle_builtin_schema("APEX_230200"));
        assert!(!is_oracle_builtin_schema("HR"));
        assert!(!is_oracle_builtin_schema("APP_PROD"));

        let f12 = oracle_owner_filter_sql("owner", "SYSTEM", true);
        assert!(f12.contains("owner = 'SYSTEM'"));
        assert!(f12.contains("oracle_maintained = 'N'"));

        let f11 = oracle_owner_filter_sql("c.owner", "SYSTEM", false);
        assert!(f11.contains("c.owner = 'SYSTEM'"));
        assert!(f11.contains("'SYS'"));
        assert!(!f11.contains("'SYSTEM',"));
        assert!(f11.contains("NOT LIKE 'APEX_%'"));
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
