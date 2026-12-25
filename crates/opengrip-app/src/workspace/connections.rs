use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExternalPathKind {
    Sql,
    Sqlite,
    DuckDb,
    Parquet,
    Csv,
    Json,
    Unknown,
}

pub(super) fn classify_external_path(path: &std::path::Path) -> ExternalPathKind {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "sql" => ExternalPathKind::Sql,
        "sqlite" | "sqlite3" | "db" | "db3" => ExternalPathKind::Sqlite,
        "duckdb" | "ddb" => ExternalPathKind::DuckDb,
        "parquet" => ExternalPathKind::Parquet,
        "csv" | "tsv" => ExternalPathKind::Csv,
        "json" | "jsonl" | "ndjson" => ExternalPathKind::Json,
        _ => ExternalPathKind::Unknown,
    }
}

pub(super) fn collect_all_folder_prefixes<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for f in paths {
        if let Some(norm) = normalize_folder_path(Some(f)) {
            let mut acc = String::new();
            for seg in norm.split('/') {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(seg);
                set.insert(acc.clone());
            }
        }
    }
    set.into_iter().collect()
}

pub(super) fn validate_new_folder_name(
    raw_name: &str,
    parent: Option<&str>,
) -> Result<String, String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err("Please enter a folder name.".to_string());
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Err("Folder name cannot contain '/' or '\\' characters.".to_string());
    }
    Ok(match parent {
        Some(p) => format!("{p}/{trimmed}"),
        None => trimmed.to_string(),
    })
}

/// Validate a folder rename leaf name and return the full new folder path.
pub(super) fn rename_folder_path(
    old_path: &str,
    new_leaf_name: &str,
    existing_folders: &[String],
) -> Result<String, String> {
    let old_norm = normalize_folder_path(Some(old_path))
        .ok_or_else(|| "Original folder path is invalid.".to_string())?;
    let parent = old_norm.rsplit_once('/').map(|(p, _)| p);
    let new_path = validate_new_folder_name(new_leaf_name, parent)?;
    if new_path == old_norm {
        return Ok(new_path);
    }
    if existing_folders
        .iter()
        .any(|f| f.eq_ignore_ascii_case(&new_path) && !f.eq_ignore_ascii_case(&old_norm))
    {
        return Err(format!("A folder named '{new_path}' already exists."));
    }
    Ok(new_path)
}

/// Rewrite `current` folder path when `old_path` is renamed to `new_path`.
/// Returns `Some(updated)` if `current` equals `old_path` or is a descendant of `old_path`.
pub(super) fn rewrite_folder_path_on_rename(
    current: &str,
    old_path: &str,
    new_path: &str,
) -> Option<String> {
    let cur = normalize_folder_path(Some(current))?;
    let old = normalize_folder_path(Some(old_path))?;
    let new = normalize_folder_path(Some(new_path))?;
    if cur == old {
        Some(new)
    } else {
        cur.strip_prefix(&format!("{old}/"))
            .map(|suffix| format!("{new}/{suffix}"))
    }
}

pub(super) fn next_duplicate_folder_name(
    src_path: &str,
    target_parent: Option<&str>,
    existing: &[String],
) -> Option<String> {
    let src = normalize_folder_path(Some(src_path))?;
    let dest_parent = normalize_folder_path(target_parent);
    let leaf = src.rsplit('/').next().unwrap_or(&src);
    let make_candidate = |name: &str| match &dest_parent {
        Some(p) => format!("{p}/{name}"),
        None => name.to_string(),
    };
    let mut new_root = make_candidate(&format!("{leaf} (Copy)"));
    if existing.iter().any(|f| f == &new_root) {
        let mut n = 2usize;
        loop {
            let cand = make_candidate(&format!("{leaf} (Copy {n})"));
            if !existing.iter().any(|f| f == &cand) {
                new_root = cand;
                break;
            }
            n += 1;
        }
    }
    Some(new_root)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ConnectSshAuthMode {
    #[default]
    KeyFile,
    Password,
    Agent,
}

#[derive(Debug, Clone)]
pub(super) struct ConnectionFormValues {
    pub(super) name: String,
    pub(super) folder: Option<String>,
    pub(super) target_str: String,
    pub(super) engine: ConnectFormEngine,
    pub(super) ssl: SslMode,
    pub(super) ssl_root_cert: String,
    pub(super) auth_type: AuthType,
    pub(super) url_only: bool,
    pub(super) oracle_conn_type: OracleConnectionType,
    pub(super) oracle_tns_admin: String,
    pub(super) oracle_service: String,
    pub(super) oracle_user: String,
    pub(super) password: String,
    pub(super) editing_id: Option<Uuid>,
    pub(super) read_only: bool,
    pub(super) environment: EnvironmentTag,
    pub(super) use_aws_iam: bool,
    pub(super) aws_region: String,
    pub(super) use_ssh: bool,
    pub(super) ssh_host: String,
    pub(super) ssh_user: String,
    pub(super) ssh_auth_mode: ConnectSshAuthMode,
    pub(super) ssh_key: String,
    pub(super) ssh_passphrase: String,
    pub(super) ssh_password: String,
}

pub(super) fn build_connection_config_from_values(
    values: ConnectionFormValues,
) -> Result<ConnectionConfig, String> {
    let name = values.name.trim().to_string();
    let folder = values.folder.unwrap_or_default();
    let raw_target_str = values.target_str.trim().to_string();
    let target_str = if raw_target_str.to_ascii_lowercase().starts_with("jdbc:") {
        if let Some(parsed) =
            parse_connection_url_any(&raw_target_str, values.engine.to_engine_kind())
        {
            parsed.normalized_uri.unwrap_or(raw_target_str)
        } else {
            raw_target_str
        }
    } else {
        raw_target_str
    };

    if target_str.is_empty()
        && values.engine != ConnectFormEngine::DuckDb
        && !(values.engine == ConnectFormEngine::Oracle
            && values.oracle_conn_type == OracleConnectionType::Tns)
    {
        return Err("Please enter a connection URI or database file path.".into());
    }

    let display_name = if name.is_empty() {
        values.engine.label().to_string()
    } else {
        name
    };

    let mut cfg = match values.engine {
        ConnectFormEngine::Postgres => {
            let mut c = ConnectionConfig::from_postgres_uri(display_name, &target_str)?;
            if let ConnectionTarget::Postgres {
                ref mut ssl_mode,
                ref mut ssl_root_cert,
                ..
            } = c.target
            {
                *ssl_mode = values.ssl;
                let trimmed_ca = values.ssl_root_cert.trim();
                if !trimmed_ca.is_empty() {
                    *ssl_root_cert = Some(std::path::PathBuf::from(trimmed_ca));
                }
            }
            c
        }
        ConnectFormEngine::MySql => {
            let mut c = ConnectionConfig::from_mysql_uri(display_name, &target_str)?;
            if let ConnectionTarget::MySql {
                ref mut ssl_mode, ..
            } = c.target
            {
                *ssl_mode = values.ssl;
            }
            c
        }
        ConnectFormEngine::Oracle => match values.oracle_conn_type {
            OracleConnectionType::Tns => {
                let alias = values.oracle_service.trim().to_string();
                if alias.is_empty() {
                    return Err("Please enter an Oracle TNS alias.".into());
                }
                let tns_admin = {
                    let t = values.oracle_tns_admin.trim();
                    (!t.is_empty()).then(|| PathBuf::from(t))
                };
                ConnectionConfig {
                    id: Uuid::new_v4(),
                    name: display_name,
                    folder: None,
                    target: ConnectionTarget::Oracle {
                        host: String::new(),
                        port: 1521,
                        service: alias,
                        user: values.oracle_user.trim().to_string(),
                        password: String::new(),
                        tls: false,
                        connection_type: OracleConnectionType::Tns,
                        tns_admin,
                    },
                    ssh_tunnel: None,
                    enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
                    read_only: false,
                    environment: EnvironmentTag::Development,
                }
            }
            OracleConnectionType::UrlOnly => {
                let raw = target_str.trim().to_string();
                if raw.is_empty() {
                    return Err("Please enter an Oracle connect URL or descriptor.".into());
                }
                ConnectionConfig {
                    id: Uuid::new_v4(),
                    name: display_name,
                    folder: None,
                    target: ConnectionTarget::Oracle {
                        host: String::new(),
                        port: 1521,
                        service: raw,
                        user: values.oracle_user.trim().to_string(),
                        password: String::new(),
                        tls: false,
                        connection_type: OracleConnectionType::UrlOnly,
                        tns_admin: None,
                    },
                    ssh_tunnel: None,
                    enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
                    read_only: false,
                    environment: EnvironmentTag::Development,
                }
            }
            OracleConnectionType::ServiceName | OracleConnectionType::Sid => {
                let mut c = ConnectionConfig::from_oracle_uri(display_name, &target_str)?;
                if let ConnectionTarget::Oracle {
                    ref mut connection_type,
                    ref mut tns_admin,
                    ..
                } = c.target
                {
                    *connection_type = values.oracle_conn_type;
                    *tns_admin = None;
                }
                c
            }
        },
        ConnectFormEngine::ClickHouse => {
            ConnectionConfig::from_clickhouse_url(display_name, &target_str)?
        }
        ConnectFormEngine::LibSql => ConnectionConfig::from_libsql_url(display_name, &target_str)?,
        ConnectFormEngine::MsSql => ConnectionConfig::from_mssql_uri(display_name, &target_str)?,
        ConnectFormEngine::Snowflake => {
            ConnectionConfig::from_snowflake_url(display_name, &target_str)?
        }
        ConnectFormEngine::BigQuery => {
            ConnectionConfig::from_bigquery_url(display_name, &target_str)?
        }
        ConnectFormEngine::Redis => ConnectionConfig::from_redis_uri(display_name, &target_str)?,
        ConnectFormEngine::MongoDb => {
            ConnectionConfig::from_mongodb_uri(display_name, &target_str)?
        }
        ConnectFormEngine::DuckDb => {
            if target_str.is_empty() || target_str == ":memory:" {
                ConnectionConfig::duckdb_memory(display_name)
            } else {
                ConnectionConfig::duckdb_file(display_name, target_str)
            }
        }
        ConnectFormEngine::Sqlite => ConnectionConfig::sqlite_file(display_name, target_str),
    };

    let effective_auth = if values.use_aws_iam
        && matches!(
            values.engine,
            ConnectFormEngine::Postgres | ConnectFormEngine::MySql
        ) {
        AuthType::AwsRdsIam
    } else {
        values.auth_type
    };
    cfg.enterprise_auth.auth_type = effective_auth;
    cfg.enterprise_auth.url_only = values.url_only
        || (values.engine == ConnectFormEngine::Oracle
            && values.oracle_conn_type == OracleConnectionType::UrlOnly);

    if !values.engine.to_engine_kind().is_file_based() {
        match effective_auth {
            AuthType::UserAndPassword => cfg.set_db_password(values.password),
            AuthType::NoAuth => {
                cfg.set_db_password(String::new());
                match &mut cfg.target {
                    ConnectionTarget::Postgres { user, .. }
                    | ConnectionTarget::MySql { user, .. }
                    | ConnectionTarget::Oracle { user, .. }
                    | ConnectionTarget::MsSql { user, .. }
                    | ConnectionTarget::ClickHouse { user, .. }
                    | ConnectionTarget::MongoDb { user, .. } => user.clear(),
                    ConnectionTarget::Redis { username, .. } => username.clear(),
                    _ => {}
                }
            }
            AuthType::PgPass => cfg.set_db_password(String::new()),
            AuthType::AwsRdsIam => cfg.set_db_password(values.password),
        }
    }

    if let Some(existing_id) = values.editing_id {
        cfg.id = existing_id;
    }
    cfg.read_only = values.read_only;
    cfg.environment = values.environment;
    cfg.folder = (!folder.is_empty()).then_some(folder);
    let supports_iam = matches!(
        values.engine,
        ConnectFormEngine::Postgres | ConnectFormEngine::MySql
    );
    if supports_iam && effective_auth == AuthType::AwsRdsIam {
        let region = values.aws_region.trim().to_string();
        cfg.enterprise_auth.aws_iam_region = (!region.is_empty()).then_some(region);
    } else {
        cfg.enterprise_auth.aws_iam_region = None;
    }

    let supports_ssh = matches!(
        values.engine,
        ConnectFormEngine::Postgres | ConnectFormEngine::MySql | ConnectFormEngine::Oracle
    );
    if supports_ssh && values.use_ssh {
        let ssh_host_raw = values.ssh_host.trim().to_string();
        let ssh_user = values.ssh_user.trim().to_string();

        if ssh_host_raw.is_empty() || ssh_user.is_empty() {
            return Err("SSH tunnel requires host and username.".into());
        }

        let (ssh_host, ssh_port) = match ssh_host_raw.rsplit_once(':') {
            Some((h, p)) => match p.parse::<u16>() {
                Ok(port) => (h.to_string(), port),
                Err(_) => return Err(format!("Invalid SSH port: {p}")),
            },
            None => (ssh_host_raw, 22),
        };

        let auth = match values.ssh_auth_mode {
            ConnectSshAuthMode::Agent => SshAuth::Agent,
            ConnectSshAuthMode::Password => SshAuth::Password(values.ssh_password),
            ConnectSshAuthMode::KeyFile => {
                let key_path = values.ssh_key.trim().to_string();
                if key_path.is_empty() {
                    return Err("Provide an SSH key path or choose Password / ssh-agent.".into());
                }
                SshAuth::KeyFile {
                    path: PathBuf::from(key_path),
                    passphrase: values.ssh_passphrase,
                }
            }
        };

        cfg.ssh_tunnel = Some(SshTunnelConfig {
            host: ssh_host,
            port: ssh_port,
            username: ssh_user,
            auth,
        });
    }

    Ok(cfg)
}

impl OpenGripWorkspace {
    pub(super) fn persist_active_connection_id(&self) {
        let _ = self.store.set_setting(
            LAST_ACTIVE_CONNECTION_KEY,
            &self.active_connection_id.to_string(),
        );
    }

    pub(super) fn format_elapsed_secs(started: Option<std::time::Instant>) -> String {
        let secs = started.map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
        format!("{secs:.1}s")
    }

    pub(super) fn ensure_conn_timer_running(&mut self, cx: &mut Context<Self>) {
        if self.conn_timer_running {
            return;
        }
        self.conn_timer_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                let keep_going = this
                    .update(cx, |ws, cx| {
                        let active = ws.is_connecting
                            || ws.is_switching_database
                            || ws.is_testing_connection;
                        if active {
                            cx.notify();
                        } else {
                            ws.conn_timer_running = false;
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn start_conn_op(
        &mut self,
        label: impl Into<String>,
        abort: tokio::task::AbortHandle,
        cx: &mut Context<Self>,
    ) -> u64 {
        if let Some(prev) = self.conn_op_abort.take() {
            prev.abort();
        }
        self.conn_op_generation = self.conn_op_generation.wrapping_add(1);
        self.conn_op_started_at = Some(std::time::Instant::now());
        self.conn_op_abort = Some(abort);
        self.conn_op_label = Some(label.into());
        self.ensure_conn_timer_running(cx);
        self.conn_op_generation
    }

    pub(super) fn finish_conn_op(&mut self, op_gen: u64) -> Option<u64> {
        if self.conn_op_generation != op_gen {
            return None;
        }
        self.conn_op_abort = None;
        self.conn_op_label = None;
        let ms = self
            .conn_op_started_at
            .take()
            .map(|s| s.elapsed().as_millis() as u64)
            .unwrap_or(0);
        self.is_connecting = false;
        self.connecting_connection_id = None;
        self.is_switching_database = false;
        self.switching_database_name = None;
        Some(ms)
    }

    pub(super) fn cancel_active_conn_op(&mut self, cx: &mut Context<Self>) {
        if let Some(abort) = self.conn_op_abort.take() {
            abort.abort();
        }
        self.conn_op_generation = self.conn_op_generation.wrapping_add(1);
        let ms = self
            .conn_op_started_at
            .take()
            .map(|s| s.elapsed().as_millis() as u64)
            .unwrap_or(0);
        let label = self
            .conn_op_label
            .take()
            .unwrap_or_else(|| "CONNECT / SWITCH DATABASE".to_string());
        self.is_connecting = false;
        self.connecting_connection_id = None;
        self.is_switching_database = false;
        self.switching_database_name = None;
        self.is_loading_schema = false;
        for tab in &mut self.tabs {
            if tab.is_running && tab.active_cancel.is_none() {
                tab.is_running = false;
            }
        }
        if self.modal_stack.contains(NativeDialogKind::Connect) {
            self.connect_error = Some("Connection cancelled by user.".to_string());
        }
        self.record_audit_log(
            SqlAuditCategory::Connection,
            label,
            ms,
            None,
            Some("Cancelled by user".to_string()),
        );
        self.status_notice = Some(format!("Cancelled after {:.1}s", ms as f32 / 1000.0));
        cx.notify();
    }

    pub(super) fn start_test_conn_op(
        &mut self,
        abort: tokio::task::AbortHandle,
        cx: &mut Context<Self>,
    ) -> u64 {
        if let Some(prev) = self.test_conn_abort.take() {
            prev.abort();
        }
        self.test_conn_generation = self.test_conn_generation.wrapping_add(1);
        self.test_conn_started_at = Some(std::time::Instant::now());
        self.test_conn_abort = Some(abort);
        self.is_testing_connection = true;
        self.ensure_conn_timer_running(cx);
        self.test_conn_generation
    }

    pub(super) fn finish_test_conn_op(&mut self, op_gen: u64) -> Option<u64> {
        if self.test_conn_generation != op_gen {
            return None;
        }
        self.test_conn_abort = None;
        self.is_testing_connection = false;
        let ms = self
            .test_conn_started_at
            .take()
            .map(|s| s.elapsed().as_millis() as u64)
            .unwrap_or(0);
        Some(ms)
    }

    pub(super) fn cancel_test_connection(&mut self, cx: &mut Context<Self>) {
        if let Some(abort) = self.test_conn_abort.take() {
            abort.abort();
        }
        self.test_conn_generation = self.test_conn_generation.wrapping_add(1);
        let ms = self
            .test_conn_started_at
            .take()
            .map(|s| s.elapsed().as_millis() as u64)
            .unwrap_or(0);
        self.is_testing_connection = false;
        self.connect_test_result = Some(Err(format!(
            "Connection test cancelled after {:.1}s",
            ms as f32 / 1000.0
        )));
        self.record_audit_log(
            SqlAuditCategory::Connection,
            "TEST CONNECTION".to_string(),
            ms,
            None,
            Some("Cancelled by user".to_string()),
        );
        cx.notify();
    }

    pub(super) fn connection_by_id(&self, id: Uuid) -> Option<&ConnectionEntry> {
        self.connections.iter().find(|c| c.config.id == id)
    }

    pub(super) fn active_entry(&self) -> Option<&ConnectionEntry> {
        self.connection_by_id(self.active_connection_id)
    }

    pub(super) fn active_driver(&self) -> Option<Arc<dyn DatabaseDriver>> {
        self.active_entry().and_then(|c| c.driver.clone())
    }

    pub(super) fn active_engine(&self) -> EngineKind {
        self.active_entry()
            .map(|c| c.config.engine())
            .unwrap_or(EngineKind::Sqlite)
    }

    pub(super) fn switch_connection(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Read the cached schemas into the stored entry before cloning it.
        if let Some(entry) = self.connection_by_id(id) {
            entry.schema_cache(&self.store);
        }
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };

        // Save outgoing connection's active database/schema selection before switching.
        let prev_id = self.active_connection_id;
        if let Some(prev) = self.connections.iter_mut().find(|c| c.config.id == prev_id) {
            if !self.databases.is_empty() {
                prev.cached_databases = self.databases.clone();
            }
            if self.active_database.is_some() {
                prev.cached_active_database = self.active_database.clone();
            }
            if self.active_schema.is_some() {
                prev.cached_active_schema = self.active_schema.clone();
            }
        }

        self.active_connection_id = id;
        self.persist_active_connection_id();
        if self
            .split_editor_tab_id
            .and_then(|sid| self.tabs.iter().find(|t| t.id == sid))
            .is_some_and(|t| t.kind != TabKind::Scratch && t.connection_id != id)
        {
            self.split_editor_tab_id = None;
            self.split_pane_focus = SplitPaneFocus::Primary;
        }
        if let Ok(mut guard) = self.shared_engine.write() {
            *guard = entry.config.engine();
        }
        self.ensure_active_tab_for_connection(id, window, cx);
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.refresh(cx);
        });
        self.active_popover = None;
        self.expanded_tables.clear();
        self.selected_table = None;
        self.er.focus_table = None;
        self.ai_attached_tables.clear();
        self.ai_mention_query = None;

        let is_connected = entry.driver.is_some();
        let mut resolved_active_db = entry.cached_active_database.clone();
        let cached_schemas = resolved_active_db
            .as_deref()
            .and_then(|k| entry.schema_cache(&self.store).get(k))
            .or_else(|| entry.schema_cache(&self.store).get(""))
            .or_else(|| {
                entry.schema_cache(&self.store).iter().next().map(|(k, v)| {
                    if resolved_active_db.is_none() && !k.is_empty() {
                        resolved_active_db = Some(k.clone());
                    }
                    v
                })
            })
            .cloned();

        if cached_schemas.is_some() || !entry.cached_databases.is_empty() {
            self.databases = entry.cached_databases.clone();
            self.active_database = resolved_active_db;
            self.schemas = cached_schemas.unwrap_or_default();
            self.schema_revision = self.schema_revision.wrapping_add(1);
            self.active_schema = entry.cached_active_schema.clone().or_else(|| {
                self.schemas
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case("public"))
                    .or_else(|| self.schemas.first())
                    .map(|s| s.name.clone())
            });
            if let Some(ref db_name) = self.active_database {
                self.expanded_tables.insert(format!("db:{db_name}"));
            }
            if let Some(focus_schema) = self
                .active_schema
                .clone()
                .or_else(|| self.schemas.first().map(|s| s.name.clone()))
            {
                self.expanded_tables
                    .insert(format!("schema:{focus_schema}"));
                self.expanded_tables
                    .insert(format!("folder:{focus_schema}:tables"));
            }
            self.sync_shared_schemas();
            self.refresh_active_connection_tab_diagnostics(cx);
            self.status_notice = Some(if is_connected {
                format!("Switched to {} (cached)", entry.config.name)
            } else {
                format!(
                    "Selected {} (offline — loaded from cache)",
                    entry.config.name
                )
            });
        } else {
            self.schemas.clear();
            self.active_schema = None;
            self.databases.clear();
            self.active_database = None;
            self.sync_shared_schemas();
            let active_id = self.active_tab().id;
            self.refresh_tab_diagnostics(active_id, cx);
            if is_connected {
                self.status_notice = Some(format!("Switched to {}", entry.config.name));
                self.refresh_schema(cx);
            } else {
                self.status_notice = Some(format!(
                    "Selected {} (offline — click Connect or Refresh to load schemas)",
                    entry.config.name
                ));
            }
        }
        self.record_audit_log(
            SqlAuditCategory::Connection,
            format!(
                "USE CONNECTION {} ({})",
                entry.config.name,
                if is_connected { "connected" } else { "offline" }
            ),
            0,
            None,
            None,
        );
        self.reload_history(cx);
        cx.notify();
    }

    pub(super) fn connect_and_refresh_active_connection(&mut self, cx: &mut Context<Self>) {
        let target_id = self.active_connection_id;
        let _ = self.store.clear_connection_metadata_cache(target_id);
        if let Some(entry) = self
            .connections
            .iter_mut()
            .find(|c| c.config.id == target_id)
        {
            entry.clear_schema_cache();
        }
        self.ensure_connection_hydrated(target_id);
        let Some(entry) = self.connection_by_id(target_id).cloned() else {
            return;
        };
        if entry.is_demo {
            if let Ok(driver) = opengrip_drivers::connect_demo() {
                if let Some(slot) = self
                    .connections
                    .iter_mut()
                    .find(|c| c.config.id == target_id)
                {
                    slot.driver = Some(driver);
                }
                self.refresh_schema(cx);
            }
            return;
        }
        let cfg = entry.config.clone();
        let cfg_for_prompt = cfg.clone();
        let name = cfg.name.clone();
        let engine_name = cfg.engine().display_name();
        self.is_connecting = true;
        self.connecting_connection_id = Some(target_id);
        self.is_loading_schema = true;
        self.status_notice = Some(format!("Connecting & refreshing {name}..."));

        let (rx, abort) = runtime::spawn_db_abortable(async move {
            let driver = opengrip_drivers::connect(&cfg).await?;
            driver.test_connection().await?;
            let schemas = driver.load_schema().await?;
            let databases = driver.list_databases().await.unwrap_or_default();
            let current_db = driver.current_database();
            Ok::<_, opengrip_core::DbError>((driver, schemas, databases, current_db))
        });
        let op_gen = self.start_conn_op(
            format!("CONNECT & REFRESH {name} ({engine_name})"),
            abort,
            cx,
        );
        cx.notify();

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    let _ = ws.finish_conn_op(op_gen);
                    ws.is_loading_schema = false;
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                let Some(elapsed_ms) = ws.finish_conn_op(op_gen) else {
                    return;
                };
                ws.is_loading_schema = false;
                match outcome {
                    Ok((driver, schemas, databases, current_db)) => {
                        let engine = driver.engine();
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("CONNECT & REFRESH {name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            None,
                        );
                        if let Some(slot) =
                            ws.connections.iter_mut().find(|c| c.config.id == target_id)
                        {
                            slot.driver = Some(driver);
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                            slot.cached_databases = databases.clone();
                            slot.cached_active_database = current_db.clone();
                            let db_key = current_db.clone().unwrap_or_default();
                            slot.schema_cache_mut(&ws.store)
                                .insert(db_key, schemas.clone());
                        }
                        if ws.active_connection_id == target_id {
                            if let Ok(mut guard) = ws.shared_engine.write() {
                                *guard = engine;
                            }
                            ws.databases = databases;
                            ws.active_database = current_db.clone();
                            ws.schemas = schemas;
                            ws.selected_table = None;
                            ws.expanded_tables.clear();
                            if let Some(ref db_name) = current_db {
                                ws.expanded_tables.insert(format!("db:{db_name}"));
                            }
                            ws.active_schema = ws
                                .schemas
                                .iter()
                                .find(|s| s.name.eq_ignore_ascii_case("public"))
                                .or_else(|| ws.schemas.first())
                                .map(|s| s.name.clone());
                            if let Some(slot) =
                                ws.connections.iter_mut().find(|c| c.config.id == target_id)
                            {
                                slot.cached_active_schema = ws.active_schema.clone();
                            }
                            if let Some(ref focus_schema) = ws.active_schema {
                                ws.expanded_tables.insert(format!("schema:{focus_schema}"));
                                ws.expanded_tables
                                    .insert(format!("folder:{focus_schema}:tables"));
                            }
                            ws.sync_shared_schemas();
                            ws.refresh_active_connection_tab_diagnostics(cx);
                            ws.status_notice = Some(format!("Connected & refreshed {name}"));
                        }
                        ws.persist_connection_metadata_cache(target_id);
                    }
                    Err(err) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("CONNECT & REFRESH {name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            Some(err.to_string()),
                        );
                        ws.active_tab_mut().last_error =
                            Some(format!("Failed to connect to {name}: {err}"));
                        if ws.maybe_handle_password_error(
                            &err,
                            cfg_for_prompt,
                            PasswordRetryAction::ConnectAndRefresh { conn_id: target_id },
                            None,
                            cx,
                        ) {
                            ws.status_notice = Some(format!("Password update required ({name})"));
                        } else {
                            ws.status_notice = Some(format!("Connection failed ({name})"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn persist_connection_metadata_cache(&self, conn_id: Uuid) {
        let Some(entry) = self.connection_by_id(conn_id) else {
            return;
        };
        if entry.is_demo {
            return;
        }
        let cache = CachedConnectionMetadata {
            databases: entry.cached_databases.clone(),
            active_database: entry.cached_active_database.clone(),
            schemas_by_db: entry.schema_cache(&self.store).clone(),
            active_schema: entry.cached_active_schema.clone(),
        };
        let _ = self.store.save_connection_metadata_cache(conn_id, &cache);
    }

    pub(super) fn refresh_connection_metadata(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == id) {
            entry.clear_schema_cache();
        }
        let _ = self.store.clear_connection_metadata_cache(id);
        let is_connected = self
            .connection_by_id(id)
            .is_some_and(|e| e.driver.is_some());
        if !is_connected {
            self.reconnect_connection(id, window, cx);
            return;
        }
        if self.active_connection_id != id {
            self.switch_connection(id, window, cx);
        } else {
            self.status_notice = Some("Refreshing databases & schemas...".to_string());
            self.refresh_schema(cx);
        }
    }

    pub(super) fn reconnect_active_connection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reconnect_connection(self.active_connection_id, window, cx);
    }

    pub(super) fn reconnect_connection(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.store.clear_connection_metadata_cache(id);
        if let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == id) {
            entry.in_transaction = false;
            entry.uncommitted_changes = 0;
            entry.clear_schema_cache();
            if entry.is_demo {
                if let Ok(driver) = opengrip_drivers::connect_demo() {
                    entry.driver = Some(driver);
                    self.active_connection_id = id;
                    self.ensure_active_tab_for_connection(id, window, cx);
                    self.active_tab().editor_state.update(cx, |ed, cx| {
                        ed.refresh(cx);
                    });
                    self.status_notice = Some("Reset built-in Demo SQLite database".to_string());
                    self.refresh_schema(cx);
                    self.reload_history(cx);
                    cx.notify();
                }
                return;
            }
            entry.driver = None;
        }
        self.connect_existing_entry(id, window, cx);
    }

    pub(super) fn disconnect_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let is_active = self.active_connection_id == id;
        let saved_dbs = if is_active && !self.databases.is_empty() {
            Some(self.databases.clone())
        } else {
            None
        };
        let saved_active_db = if is_active {
            self.active_database.clone()
        } else {
            None
        };
        let saved_active_schema = if is_active {
            self.active_schema.clone()
        } else {
            None
        };

        let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == id) else {
            return;
        };
        let name = entry.config.name.clone();
        if let Some(dbs) = saved_dbs {
            entry.cached_databases = dbs;
        }
        if saved_active_db.is_some() {
            entry.cached_active_database = saved_active_db;
        }
        if saved_active_schema.is_some() {
            entry.cached_active_schema = saved_active_schema;
        }
        entry.driver = None;
        entry.in_transaction = false;
        entry.uncommitted_changes = 0;

        for tab in &mut self.tabs {
            if tab.connection_id == id {
                if let Some(cancel) = tab.active_cancel.take() {
                    cancel.cancel();
                }
                tab.is_running = false;
                tab.running_query = None;
            }
        }

        if is_active {
            self.active_popover = None;
            self.is_loading_schema = false;
            self.is_switching_database = false;
            self.switching_database_name = None;
        }

        self.record_audit_log(
            SqlAuditCategory::Connection,
            format!("DISCONNECT {name}"),
            0,
            None,
            None,
        );
        self.status_notice = Some(format!(
            "Disconnected from {name} (offline — showing cache)"
        ));
        cx.notify();
    }

    pub(super) fn ensure_connection_hydrated(&mut self, id: Uuid) {
        if let Some(entry) = self
            .connections
            .iter_mut()
            .find(|c| c.config.id == id && !c.is_demo)
        {
            let _ = self.store.hydrate_connection_secrets(&mut entry.config);
        }
    }

    pub(super) fn connect_existing_entry(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_connection_hydrated(id);
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };
        if entry.is_demo {
            if let Ok(driver) = opengrip_drivers::connect_demo() {
                if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == id) {
                    slot.driver = Some(driver);
                    slot.in_transaction = false;
                    slot.uncommitted_changes = 0;
                }
                self.switch_connection(id, window, cx);
            }
            return;
        }
        let cfg = entry.config.clone();
        let cfg_for_prompt = cfg.clone();
        let name = cfg.name.clone();
        let engine_name = cfg.engine().display_name();
        let desired_db = if self.active_connection_id == id {
            self.active_database.clone()
        } else {
            None
        }
        .or_else(|| entry.cached_active_database.clone());
        self.is_connecting = true;
        self.connecting_connection_id = Some(id);
        self.status_notice = Some(format!("Connecting to {name}..."));

        let (rx, abort) = runtime::spawn_db_abortable(async move {
            let driver = opengrip_drivers::connect(&cfg).await?;
            driver.test_connection().await?;
            if let Some(ref db) = desired_db
                && driver.current_database().as_deref() != Some(db.as_str())
            {
                let _ = driver.switch_database(db).await;
            }
            Ok::<_, opengrip_core::DbError>(driver)
        });
        let op_gen = self.start_conn_op(format!("CONNECT {name} ({engine_name})"), abort, cx);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    let _ = ws.finish_conn_op(op_gen);
                    cx.notify();
                });
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                let Some(elapsed_ms) = ws.finish_conn_op(op_gen) else {
                    return;
                };
                match outcome {
                    Ok(driver) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("CONNECT {name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            None,
                        );
                        let driver_db = driver.current_database();
                        let engine = driver.engine();
                        type RestoredCache =
                            (Vec<String>, Option<String>, Vec<SchemaInfo>, Option<String>);
                        let mut restored_cache: Option<RestoredCache> = None;
                        if let Some(slot) = ws.connections.iter_mut().find(|c| c.config.id == id) {
                            slot.driver = Some(driver);
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                            let candidate_key = driver_db
                                .clone()
                                .or_else(|| slot.cached_active_database.clone())
                                .unwrap_or_default();
                            if let Some(schemas) = slot
                                .schema_cache(&ws.store)
                                .get(&candidate_key)
                                .or_else(|| {
                                    slot.cached_active_database
                                        .as_deref()
                                        .and_then(|k| slot.schema_cache(&ws.store).get(k))
                                })
                                .or_else(|| slot.schema_cache(&ws.store).get(""))
                                .cloned()
                            {
                                restored_cache = Some((
                                    slot.cached_databases.clone(),
                                    driver_db.or_else(|| slot.cached_active_database.clone()),
                                    schemas,
                                    slot.cached_active_schema.clone(),
                                ));
                            }
                        }
                        ws.active_connection_id = id;
                        ws.persist_active_connection_id();
                        if let Ok(mut guard) = ws.shared_engine.write() {
                            *guard = engine;
                        }
                        ws.ensure_active_tab_for_connection(id, window, cx);
                        ws.expanded_tables.clear();
                        ws.selected_table = None;
                        ws.active_tab_mut().last_error = None;
                        if let Some((dbs, active_db, schemas, active_schema)) = restored_cache {
                            ws.databases = dbs;
                            ws.active_database = active_db.clone();
                            ws.schemas = schemas;
                            ws.active_schema = active_schema.or_else(|| {
                                ws.schemas
                                    .iter()
                                    .find(|s| s.name.eq_ignore_ascii_case("public"))
                                    .or_else(|| ws.schemas.first())
                                    .map(|s| s.name.clone())
                            });
                            if let Some(ref db_name) = active_db {
                                ws.expanded_tables.insert(format!("db:{db_name}"));
                            }
                            if let Some(focus_schema) = ws
                                .active_schema
                                .clone()
                                .or_else(|| ws.schemas.first().map(|s| s.name.clone()))
                            {
                                ws.expanded_tables.insert(format!("schema:{focus_schema}"));
                                ws.expanded_tables
                                    .insert(format!("folder:{focus_schema}:tables"));
                            }
                            ws.sync_shared_schemas();
                            ws.refresh_active_connection_tab_diagnostics(cx);
                            ws.status_notice =
                                Some(format!("Connected to {name} (loaded from cache)"));
                        } else {
                            ws.schemas.clear();
                            ws.databases.clear();
                            ws.active_database = None;
                            ws.active_schema = None;
                            ws.status_notice = Some(format!("Connected to {name}"));
                            ws.refresh_schema(cx);
                        }
                        ws.reload_history(cx);
                    }
                    Err(err) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("CONNECT {name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            Some(err.to_string()),
                        );
                        let err_msg = format!("Connection failed: {err}");
                        ws.active_tab_mut().last_error =
                            Some(format!("Failed to connect to {name}: {err}"));
                        if ws.maybe_handle_password_error(
                            &err,
                            cfg_for_prompt,
                            PasswordRetryAction::ConnectSaved { conn_id: id },
                            Some(window),
                            cx,
                        ) {
                            ws.status_notice = Some(format!("Password update required ({name})"));
                        } else {
                            ws.status_notice = Some(format!("Connection failed ({name})"));
                            ws.open_edit_connection_modal(id, window, cx);
                            ws.connect_error = Some(err_msg);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn delete_saved_connection(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .connections
            .iter()
            .find(|c| c.config.id == id)
            .is_some_and(|e| e.is_demo)
        {
            return;
        }
        let _ = self.store.delete_connection(id);
        let _ = self.store.clear_connection_metadata_cache(id);
        self.connections.retain(|c| c.config.id != id);
        for tab in &mut self.tabs {
            if tab.connection_id == id
                && let Some(cancel) = tab.active_cancel.take()
            {
                cancel.cancel();
            }
        }
        self.tabs.retain(|t| t.connection_id != id);
        self.active_tab_by_conn.remove(&id);
        self.next_console_by_conn.remove(&id);

        if self.active_connection_id == id {
            if let Some(first_id) = self.connections.first().map(|c| c.config.id) {
                self.switch_connection(first_id, window, cx);
            }
        } else {
            self.ensure_active_tab_for_connection(self.active_connection_id, window, cx);
        }
        self.status_notice = Some("Removed saved connection & Keychain entry".to_string());
        cx.notify();
    }

    pub(super) fn read_structured_fields(&self, cx: &App) -> StructuredConnectionFields {
        let existing_url = self.connect_uri_input.read(cx).value().to_string();
        let lower = existing_url.trim().to_ascii_lowercase();
        let use_https = lower.starts_with("https://")
            || lower.starts_with("rediss://")
            || lower.starts_with("oracles://")
            || lower.starts_with("mongodb+srv://")
            || lower.starts_with("libsql://");
        StructuredConnectionFields {
            host: self.connect_host_input.read(cx).value().to_string(),
            port: self.connect_port_input.read(cx).value().to_string(),
            database: self.connect_db_input.read(cx).value().to_string(),
            user: self.connect_user_input.read(cx).value().to_string(),
            password: self.connect_password_input.read(cx).value().to_string(),
            use_https,
        }
    }

    pub(super) fn is_default_or_auto_connect_name(&self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return true;
        }
        if self
            .connect_last_auto_name
            .as_deref()
            .is_some_and(|auto_name| auto_name == trimmed)
        {
            return true;
        }
        matches!(
            trimmed,
            "Local Postgres"
                | "Local MySQL"
                | "Local Oracle"
                | "Local ClickHouse"
                | "Turso LibSQL"
                | "DuckDB Analytics"
                | "Local SQLite"
        ) || ConnectFormEngine::ALL
            .iter()
            .any(|e| e.label().eq_ignore_ascii_case(trimmed))
    }

    pub(super) fn apply_structured_fields_to_inputs(
        &mut self,
        fields: &StructuredConnectionFields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.connect_host_input.read(cx).value().as_ref() != fields.host.as_str() {
            self.connect_host_input.update(cx, |inp, cx| {
                inp.set_value(fields.host.clone(), window, cx);
            });
        }
        if self.connect_port_input.read(cx).value().as_ref() != fields.port.as_str() {
            self.connect_port_input.update(cx, |inp, cx| {
                inp.set_value(fields.port.clone(), window, cx);
            });
        }
        if self.connect_db_input.read(cx).value().as_ref() != fields.database.as_str() {
            self.connect_db_input.update(cx, |inp, cx| {
                inp.set_value(fields.database.clone(), window, cx);
            });
        }
        if self.connect_user_input.read(cx).value().as_ref() != fields.user.as_str() {
            self.connect_user_input.update(cx, |inp, cx| {
                inp.set_value(fields.user.clone(), window, cx);
            });
        }
        if self.connect_password_input.read(cx).value().as_ref() != fields.password.as_str() {
            self.connect_password_input.update(cx, |inp, cx| {
                inp.set_value(fields.password.clone(), window, cx);
            });
        }
    }

    pub(super) fn sync_url_from_structured_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.connect_syncing_fields {
            return;
        }
        let eng = self.connect_engine.to_engine_kind();
        if eng.is_file_based() {
            return;
        }
        let fields = self.read_structured_fields(cx);
        // Ignore asynchronous Change events echoed back from sync_structured_fields_from_url.
        if fields == self.connect_last_synced_fields {
            return;
        }
        self.connect_last_synced_fields = fields.clone();
        let new_url = if self.connect_url_show_secret {
            fields.to_url(eng)
        } else {
            fields.to_redacted_url(eng)
        };
        self.connect_last_synced_url = new_url.clone();
        if self.connect_uri_input.read(cx).value().as_ref() != new_url.as_str() {
            self.connect_syncing_fields = true;
            self.connect_uri_input.update(cx, |inp, cx| {
                inp.set_value(new_url, window, cx);
            });
            self.connect_syncing_fields = false;
        }
    }

    pub(super) fn sync_structured_fields_from_url(
        &mut self,
        redact_url: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.connect_syncing_fields {
            return;
        }
        let url = self.connect_uri_input.read(cx).value().to_string();
        if !redact_url && url == self.connect_last_synced_url {
            return;
        }
        let Some(parsed) = parse_connection_url_any(&url, self.connect_engine.to_engine_kind())
        else {
            return;
        };

        self.connect_last_synced_url = url.clone();
        self.connect_syncing_fields = true;

        let new_form_engine = ConnectFormEngine::from_engine_kind(parsed.engine);
        if new_form_engine != self.connect_engine {
            self.connect_engine = new_form_engine;
            if !AuthType::supported_for(parsed.engine).contains(&self.connect_auth_type) {
                self.connect_auth_type = AuthType::UserAndPassword;
            }
            self.connect_use_aws_iam = self.connect_auth_type == AuthType::AwsRdsIam;
            if parsed.engine.is_file_based() {
                self.connect_url_only = false;
            }
        }

        if let Some(mode) = parsed.ssl_mode {
            self.connect_ssl = mode;
        }
        if let Some(ca_path) = parsed.ssl_root_cert {
            let ca_str = ca_path.display().to_string();
            if self.connect_ssl_root_cert_input.read(cx).value().as_ref() != ca_str.as_str() {
                self.connect_ssl_root_cert_input.update(cx, |inp, cx| {
                    inp.set_value(ca_str, window, cx);
                });
            }
        }
        if let Some(ct) = parsed.oracle_conn_type {
            self.connect_oracle_conn_type = ct;
        }

        if !parsed.engine.is_file_based() {
            let prev_host = self.connect_host_input.read(cx).value().to_string();
            let prev_user = self.connect_user_input.read(cx).value().to_string();
            let mut fields = parsed.fields;
            let extracted_secret = !fields.password.is_empty();
            if !extracted_secret
                && fields.host.eq_ignore_ascii_case(&prev_host)
                && fields.user == prev_user
            {
                // Preserve password from the masked input when editing a redacted URL for the same target.
                fields.password = self.connect_password_input.read(cx).value().to_string();
            }
            self.connect_last_synced_fields = fields.clone();
            self.apply_structured_fields_to_inputs(&fields, window, cx);
            if redact_url && extracted_secret && !self.connect_url_show_secret {
                let redacted = fields.to_redacted_url(parsed.engine);
                self.connect_last_synced_url = redacted.clone();
                if self.connect_uri_input.read(cx).value().as_ref() != redacted.as_str() {
                    self.connect_uri_input.update(cx, |inp, cx| {
                        inp.set_value(redacted, window, cx);
                    });
                }
            }
        }

        if self.editing_connection_id.is_none()
            && let Some(suggested) = parsed.suggested_name
        {
            let current_name = self.connect_name_input.read(cx).value().to_string();
            if self.is_default_or_auto_connect_name(&current_name) {
                if current_name.as_str() != suggested.as_str() {
                    self.connect_name_input.update(cx, |inp, cx| {
                        inp.set_value(suggested.clone(), window, cx);
                    });
                }
                self.connect_last_auto_name = Some(suggested);
            }
        }

        self.connect_syncing_fields = false;
        cx.notify();
    }

    pub(super) fn switch_connect_engine(
        &mut self,
        engine: ConnectFormEngine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_engine = engine;
        self.connect_error = None;
        let kind = engine.to_engine_kind();
        if !AuthType::supported_for(kind).contains(&self.connect_auth_type) {
            self.connect_auth_type = AuthType::UserAndPassword;
        }
        self.connect_use_aws_iam = self.connect_auth_type == AuthType::AwsRdsIam;
        if engine != ConnectFormEngine::Oracle {
            self.connect_oracle_conn_type = OracleConnectionType::ServiceName;
        }
        if kind.is_file_based() {
            self.connect_url_only = false;
        }
        self.connect_syncing_fields = true;
        let defaults = StructuredConnectionFields::defaults_for(kind);
        self.apply_structured_fields_to_inputs(&defaults, window, cx);
        match engine {
            ConnectFormEngine::Postgres => {
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local Postgres", window, cx);
                });
                let url = defaults.to_url(kind);
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(url, window, cx);
                });
            }
            ConnectFormEngine::MySql => {
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local MySQL", window, cx);
                });
                let url = defaults.to_url(kind);
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(url, window, cx);
                });
            }
            ConnectFormEngine::Oracle => {
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local Oracle", window, cx);
                });
                let url = defaults.to_url(kind);
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(url, window, cx);
                });
            }
            ConnectFormEngine::ClickHouse => {
                self.connect_use_ssh = false;
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local ClickHouse", window, cx);
                });
                let url = defaults.to_url(kind);
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(url, window, cx);
                });
            }
            ConnectFormEngine::LibSql => {
                self.connect_use_ssh = false;
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Turso LibSQL", window, cx);
                });
                let url = defaults.to_url(kind);
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(url, window, cx);
                });
            }
            ConnectFormEngine::MsSql
            | ConnectFormEngine::Snowflake
            | ConnectFormEngine::BigQuery
            | ConnectFormEngine::Redis
            | ConnectFormEngine::MongoDb => {
                self.connect_use_ssh = false;
                let default_name = engine.label();
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value(default_name, window, cx);
                });
                let url = defaults.to_url(kind);
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(url, window, cx);
                });
            }
            ConnectFormEngine::DuckDb => {
                self.connect_use_ssh = false;
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("DuckDB Analytics", window, cx);
                });
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(":memory:", window, cx);
                });
            }
            ConnectFormEngine::Sqlite => {
                self.connect_use_ssh = false;
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local SQLite", window, cx);
                });
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value("/tmp/opengrip.sqlite", window, cx);
                });
            }
        }
        self.connect_last_auto_name = None;
        self.connect_last_synced_fields = defaults;
        self.connect_last_synced_url = self.connect_uri_input.read(cx).value().to_string();
        self.connect_syncing_fields = false;
        cx.notify();
    }

    pub(super) fn browse_local_db_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_duck = self.connect_engine == ConnectFormEngine::DuckDb;
        let prompt = if is_duck {
            "Select DuckDB Database"
        } else {
            "Select SQLite Database"
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let file_stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| if is_duck { "DuckDB" } else { "SQLite DB" }.to_string());
            let path_str = path.display().to_string();

            let _ = this.update_in(cx, |ws, window, cx| {
                ws.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value(file_stem, window, cx);
                });
                ws.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(path_str, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn browse_ssl_root_cert_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select CA Certificate Bundle (.pem)".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let path_str = path.display().to_string();

            let _ = this.update_in(cx, |ws, window, cx| {
                ws.connect_ssl_root_cert_input.update(cx, |inp, cx| {
                    inp.set_value(path_str, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn browse_tns_admin_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Select tnsnames.ora or TNS_ADMIN Directory".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let path_str = path.display().to_string();

            let _ = this.update_in(cx, |ws, window, cx| {
                ws.connect_oracle_tns_admin_input.update(cx, |inp, cx| {
                    inp.set_value(path_str, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn browse_ssh_key_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select SSH Private Key".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let path_str = path.display().to_string();

            let _ = this.update_in(cx, |ws, window, cx| {
                ws.connect_ssh_key_input.update(cx, |inp, cx| {
                    inp.set_value(path_str, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_analytics_file_with_duckdb(
        &mut self,
        path: &std::path::Path,
        reader_fn: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let escaped_path = path.display().to_string().replace('\'', "''");
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "dataset".to_string());
        let sql = format!(
            "-- Instant DuckDB local analytics on {file_name}\nSELECT * FROM {reader_fn}('{escaped_path}') LIMIT 200;"
        );

        let existing_duck = self
            .connections
            .iter()
            .find(|c| c.config.engine() == EngineKind::DuckDb && c.driver.is_some())
            .map(|c| c.config.id);

        let duck_id = if let Some(id) = existing_duck {
            id
        } else {
            let cfg = ConnectionConfig::duckdb_memory("DuckDB Analytics");
            let id = cfg.id;
            match opengrip_drivers::DuckDbDriver::connect(&cfg) {
                Ok(driver) => {
                    self.connections.push(ConnectionEntry {
                        config: cfg,
                        driver: Some(Arc::new(driver)),
                        is_demo: false,
                        auto_commit: true,
                        in_transaction: false,
                        uncommitted_changes: 0,
                        cached_databases: Vec::new(),
                        cached_active_database: None,
                        schema_cache: OnceCell::new(),
                        cached_active_schema: None,
                    });
                    id
                }
                Err(err) => {
                    self.status_notice = Some(format!("DuckDB init failed: {err}"));
                    cx.notify();
                    return;
                }
            }
        };

        self.active_connection_id = duck_id;
        let tab = QueryTab::new(
            file_name,
            TabKind::Console,
            duck_id,
            EngineKind::DuckDb,
            sql.clone(),
            None,
            None,
            self.sql_lsp.clone(),
            window,
            cx,
        );
        let tab_id = tab.id;
        self.tabs.push(tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab_idx = new_idx;
        self.active_tab_by_conn.insert(duck_id, tab_id);
        self.subscribe_tab_events(new_idx, window, cx);
        self.refresh_schema(cx);
        self.execute_statements_in_active_tab(vec![sql], cx);
    }

    pub(super) fn open_external_path(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match classify_external_path(path) {
            ExternalPathKind::Sql => {
                self.open_script_tab(path.to_path_buf(), window, cx);
            }
            ExternalPathKind::Sqlite => {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "SQLite DB".to_string());
                let cfg = ConnectionConfig::sqlite_file(name, path.to_path_buf());
                self.connect_and_add(cfg, true, window, cx);
            }
            ExternalPathKind::DuckDb => {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "DuckDB".to_string());
                let cfg = ConnectionConfig::duckdb_file(name, path.to_path_buf());
                self.connect_and_add(cfg, true, window, cx);
            }
            ExternalPathKind::Parquet => {
                self.open_analytics_file_with_duckdb(path, "read_parquet", window, cx);
            }
            ExternalPathKind::Csv => {
                self.open_analytics_file_with_duckdb(path, "read_csv_auto", window, cx);
            }
            ExternalPathKind::Json => {
                self.open_analytics_file_with_duckdb(path, "read_json_auto", window, cx);
            }
            ExternalPathKind::Unknown => {}
        }
    }

    pub(super) fn handle_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(first) = paths.paths().first() {
            self.open_external_path(first, window, cx);
        }
    }

    pub(super) fn open_new_connection_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.editing_connection_id = None;
        self.connect_error = None;
        self.connect_test_result = None;
        self.is_testing_connection = false;
        self.connect_read_only = false;
        self.connect_save = true;
        self.connect_env = EnvironmentTag::Development;
        self.connect_ssl = SslMode::Prefer;
        self.connect_ssl_root_cert_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_auth_type = AuthType::UserAndPassword;
        self.connect_url_only = false;
        self.connect_oracle_conn_type = OracleConnectionType::ServiceName;
        self.connect_oracle_tns_admin_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_use_ssh = false;
        self.connect_ssh_auth_mode = ConnectSshAuthMode::KeyFile;
        self.connect_ssh_passphrase_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_ssh_password_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_use_aws_iam = false;
        self.connect_aws_region_input.update(cx, |inp, cx| {
            inp.set_value("us-east-1", window, cx);
        });
        self.connect_aws_access_key_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_aws_secret_key_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_aws_session_token_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_url_show_secret = false;
        self.connect_last_auto_name = None;
        self.connect_password_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
        });
        self.connect_folder_selected = None;
        self.connect_folder_dropdown_open = false;
        self.connect_ssh_host_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.switch_connect_engine(ConnectFormEngine::Postgres, window, cx);
        self.connect_engine_dropdown_open = false;
        self.modal_stack.push(NativeDialogKind::Connect);
        cx.notify();
    }

    pub(super) fn copy_connection_template(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };
        if entry.is_demo {
            self.status_notice = Some("Built-in Demo SQLite connection cannot be copied".into());
            cx.notify();
            return;
        }
        let redacted = entry.config.redacted_for_storage();
        let name = redacted.name.clone();
        self.copied_connection_template = Some(redacted.clone());
        if let Ok(json) = serde_json::to_string_pretty(&redacted) {
            cx.write_to_clipboard(ClipboardItem::new_string(json));
        }
        self.status_notice = Some(format!(
            "Copied '{name}' (password excluded) — press {} in Database Explorer to paste",
            self.shortcut(ShortcutId::Paste)
        ));
        cx.notify();
    }

    pub(super) fn paste_connection_template(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let template = self.copied_connection_template.clone().or_else(|| {
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .and_then(|txt| serde_json::from_str::<ConnectionConfig>(&txt).ok())
        });
        let Some(cfg) = template else {
            self.status_notice = Some(format!(
                "No copied connection in clipboard (select a connection and press {})",
                self.shortcut(ShortcutId::Copy)
            ));
            cx.notify();
            return;
        };
        self.open_new_connection_from_template(cfg, true, window, cx);
    }

    pub(super) fn open_new_connection_from_template(
        &mut self,
        source: ConnectionConfig,
        append_copy_suffix: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Always strip credentials so passwords are never duplicated/pasted automatically.
        let mut cfg = source.redacted_for_storage();
        cfg.id = Uuid::new_v4();
        if append_copy_suffix && !cfg.name.ends_with(" (Copy)") {
            cfg.name = format!("{} (Copy)", cfg.name);
        }

        let engine = ConnectFormEngine::from_engine_kind(cfg.engine());
        let (ssl_mode, ssl_root_cert) = match &cfg.target {
            ConnectionTarget::Postgres {
                ssl_mode,
                ssl_root_cert,
                ..
            } => (*ssl_mode, ssl_root_cert.clone()),
            ConnectionTarget::MySql { ssl_mode, .. } => (*ssl_mode, None),
            _ => (SslMode::Prefer, None),
        };
        let uri_str = cfg.redacted_connection_string();
        let folder_str = cfg.folder.clone().unwrap_or_default();

        self.close_all_modals();
        self.editing_connection_id = None;
        self.connect_engine = engine;
        self.connect_engine_dropdown_open = false;
        self.connect_read_only = cfg.read_only;
        self.connect_save = true;
        self.connect_env = cfg.environment;
        self.connect_ssl = ssl_mode;
        self.connect_auth_type = cfg.effective_auth_type();
        self.connect_use_aws_iam = self.connect_auth_type == AuthType::AwsRdsIam;
        self.connect_url_only = cfg.enterprise_auth.url_only;
        if let ConnectionTarget::Oracle {
            connection_type,
            ref tns_admin,
            ..
        } = cfg.target
        {
            self.connect_oracle_conn_type = connection_type;
            self.connect_oracle_tns_admin_input.update(cx, |inp, cx| {
                inp.set_value(
                    tns_admin
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    window,
                    cx,
                );
            });
        } else {
            self.connect_oracle_conn_type = OracleConnectionType::ServiceName;
            self.connect_oracle_tns_admin_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }
        self.connect_ssl_root_cert_input.update(cx, |inp, cx| {
            inp.set_value(
                ssl_root_cert
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
        });
        self.connect_error = None;
        self.connect_test_result = None;
        self.is_testing_connection = false;
        self.connect_url_show_secret = false;

        let mut structured = StructuredConnectionFields::from_config(&cfg);
        structured.password.clear();

        self.connect_syncing_fields = true;
        self.connect_password_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
        });
        self.connect_name_input.update(cx, |inp, cx| {
            inp.set_value(cfg.name.clone(), window, cx);
        });
        self.connect_folder_selected = normalize_folder_path(Some(folder_str.as_str()));
        self.connect_folder_dropdown_open = false;
        self.apply_structured_fields_to_inputs(&structured, window, cx);
        self.connect_uri_input.update(cx, |inp, cx| {
            inp.set_value(uri_str, window, cx);
        });
        self.connect_last_synced_fields = structured;
        self.connect_last_synced_url = self.connect_uri_input.read(cx).value().to_string();
        self.connect_syncing_fields = false;

        if let Some(ssh) = cfg.ssh_tunnel {
            self.connect_use_ssh = true;
            let host_port = format!("{}:{}", ssh.host, ssh.port);
            self.connect_ssh_host_input.update(cx, |inp, cx| {
                inp.set_value(host_port, window, cx);
            });
            self.connect_ssh_user_input.update(cx, |inp, cx| {
                inp.set_value(ssh.username, window, cx);
            });
            match ssh.auth {
                SshAuth::Agent => {
                    self.connect_ssh_auth_mode = ConnectSshAuthMode::Agent;
                }
                SshAuth::KeyFile { path, passphrase } => {
                    self.connect_ssh_auth_mode = ConnectSshAuthMode::KeyFile;
                    self.connect_ssh_key_input.update(cx, |inp, cx| {
                        inp.set_value(path.display().to_string(), window, cx);
                    });
                    self.connect_ssh_passphrase_input.update(cx, |inp, cx| {
                        inp.set_value(passphrase, window, cx);
                    });
                }
                SshAuth::Password(pw) => {
                    self.connect_ssh_auth_mode = ConnectSshAuthMode::Password;
                    self.connect_ssh_password_input.update(cx, |inp, cx| {
                        inp.set_value(pw, window, cx);
                    });
                }
            }
        } else {
            self.connect_use_ssh = false;
            self.connect_ssh_auth_mode = ConnectSshAuthMode::KeyFile;
            self.connect_ssh_host_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
            self.connect_ssh_passphrase_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
            self.connect_ssh_password_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }

        self.modal_stack.push(NativeDialogKind::Connect);
        self.connect_name_input
            .update(cx, |inp, cx| inp.focus(window, cx));
        self.status_notice = Some(
            "Pre-filled New Connection from copied template (password intentionally blank)".into(),
        );
        cx.notify();
    }

    pub(super) fn open_edit_connection_modal(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_connection_hydrated(id);
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };
        if entry.is_demo {
            self.status_notice = Some("Built-in Demo SQLite connection cannot be edited".into());
            cx.notify();
            return;
        }

        let cfg = entry.config;
        let engine = ConnectFormEngine::from_engine_kind(cfg.engine());
        let (ssl_mode, ssl_root_cert) = match &cfg.target {
            ConnectionTarget::Postgres {
                ssl_mode,
                ssl_root_cert,
                ..
            } => (*ssl_mode, ssl_root_cert.clone()),
            ConnectionTarget::MySql { ssl_mode, .. } => (*ssl_mode, None),
            _ => (SslMode::Prefer, None),
        };
        let uri_str = cfg.redacted_connection_string();
        let folder_str = cfg.folder.clone().unwrap_or_default();

        self.close_all_modals();
        self.editing_connection_id = Some(id);
        self.connect_engine = engine;
        self.connect_read_only = cfg.read_only;
        self.connect_save = true;
        self.connect_env = cfg.environment;
        self.connect_ssl = ssl_mode;
        self.connect_auth_type = cfg.effective_auth_type();
        self.connect_use_aws_iam = self.connect_auth_type == AuthType::AwsRdsIam;
        self.connect_url_only = cfg.enterprise_auth.url_only;
        if let ConnectionTarget::Oracle {
            connection_type,
            ref tns_admin,
            ..
        } = cfg.target
        {
            self.connect_oracle_conn_type = connection_type;
            self.connect_oracle_tns_admin_input.update(cx, |inp, cx| {
                inp.set_value(
                    tns_admin
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    window,
                    cx,
                );
            });
        } else {
            self.connect_oracle_conn_type = OracleConnectionType::ServiceName;
            self.connect_oracle_tns_admin_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }
        self.connect_ssl_root_cert_input.update(cx, |inp, cx| {
            inp.set_value(
                ssl_root_cert
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                window,
                cx,
            );
        });
        self.connect_error = None;
        self.connect_test_result = None;
        self.is_testing_connection = false;
        self.connect_url_show_secret = false;
        self.connect_last_auto_name = None;

        let structured = StructuredConnectionFields::from_config(&cfg);
        self.connect_syncing_fields = true;
        self.connect_password_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
        });
        self.connect_name_input.update(cx, |inp, cx| {
            inp.set_value(cfg.name.clone(), window, cx);
        });
        self.connect_folder_selected = normalize_folder_path(Some(folder_str.as_str()));
        self.connect_folder_dropdown_open = false;
        self.apply_structured_fields_to_inputs(&structured, window, cx);
        self.connect_uri_input.update(cx, |inp, cx| {
            inp.set_value(uri_str, window, cx);
        });
        self.connect_last_synced_fields = structured;
        self.connect_last_synced_url = self.connect_uri_input.read(cx).value().to_string();
        self.connect_syncing_fields = false;

        if let Some(ssh) = cfg.ssh_tunnel {
            self.connect_use_ssh = true;
            let host_port = format!("{}:{}", ssh.host, ssh.port);
            self.connect_ssh_host_input.update(cx, |inp, cx| {
                inp.set_value(host_port, window, cx);
            });
            self.connect_ssh_user_input.update(cx, |inp, cx| {
                inp.set_value(ssh.username, window, cx);
            });
            match ssh.auth {
                SshAuth::Agent => {
                    self.connect_ssh_auth_mode = ConnectSshAuthMode::Agent;
                }
                SshAuth::KeyFile { path, passphrase } => {
                    self.connect_ssh_auth_mode = ConnectSshAuthMode::KeyFile;
                    self.connect_ssh_key_input.update(cx, |inp, cx| {
                        inp.set_value(path.display().to_string(), window, cx);
                    });
                    self.connect_ssh_passphrase_input.update(cx, |inp, cx| {
                        inp.set_value(passphrase, window, cx);
                    });
                }
                SshAuth::Password(pw) => {
                    self.connect_ssh_auth_mode = ConnectSshAuthMode::Password;
                    self.connect_ssh_password_input.update(cx, |inp, cx| {
                        inp.set_value(pw, window, cx);
                    });
                }
            }
        } else {
            self.connect_use_ssh = false;
            self.connect_ssh_auth_mode = ConnectSshAuthMode::KeyFile;
            self.connect_ssh_host_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
            self.connect_ssh_passphrase_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
            self.connect_ssh_password_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }

        if let Some(region) = cfg
            .enterprise_auth
            .aws_iam_region
            .clone()
            .filter(|r| !r.trim().is_empty())
        {
            self.connect_use_aws_iam = true;
            self.connect_aws_region_input.update(cx, |inp, cx| {
                inp.set_value(region, window, cx);
            });
        } else {
            self.connect_use_aws_iam = false;
        }
        self.connect_engine_dropdown_open = false;
        self.modal_stack.push(NativeDialogKind::Connect);
        cx.notify();
    }

    pub(super) fn generate_aws_iam_token_in_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = self.connect_host_input.read(cx).value().trim().to_string();
        let port: u16 = self
            .connect_port_input
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(match self.connect_engine {
                ConnectFormEngine::MySql => 3306,
                _ => 5432,
            });
        let user = self.connect_user_input.read(cx).value().trim().to_string();
        let region = self
            .connect_aws_region_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ak = self
            .connect_aws_access_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let sk = self
            .connect_aws_secret_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let st = self
            .connect_aws_session_token_input
            .read(cx)
            .value()
            .trim()
            .to_string();

        if host.is_empty() || user.is_empty() || region.is_empty() {
            self.connect_error = Some(
                "Enter Host, Username, and AWS Region before generating an RDS IAM token."
                    .to_string(),
            );
            cx.notify();
            return;
        }

        match opengrip_drivers::generate_rds_iam_auth_token_now(
            &host,
            port,
            &region,
            &user,
            (!ak.is_empty()).then_some(ak.as_str()),
            (!sk.is_empty()).then_some(sk.as_str()),
            (!st.is_empty()).then_some(st.as_str()),
        ) {
            Ok(token) => {
                self.connect_error = None;
                if self.connect_ssl == SslMode::Disable {
                    self.connect_ssl = SslMode::Require;
                }
                self.connect_password_input.update(cx, |inp, cx| {
                    inp.set_value(token.clone(), window, cx);
                });
                self.sync_url_from_structured_fields(window, cx);
                cx.write_to_clipboard(ClipboardItem::new_string(token));
                self.connect_test_result = Some(Ok(format!(
                    "Generated 15-min AWS RDS IAM token for {user}@{host} ({region}) — filled into Password & copied."
                )));
            }
            Err(err) => {
                self.connect_error = Some(err);
            }
        }
        cx.notify();
    }

    pub(super) fn build_connection_config_from_form(
        &self,
        cx: &App,
    ) -> Result<ConnectionConfig, String> {
        let values = ConnectionFormValues {
            name: self.connect_name_input.read(cx).value().to_string(),
            folder: self.connect_folder_selected.clone(),
            target_str: self.connect_uri_input.read(cx).value().to_string(),
            engine: self.connect_engine,
            ssl: self.connect_ssl,
            ssl_root_cert: self
                .connect_ssl_root_cert_input
                .read(cx)
                .value()
                .to_string(),
            auth_type: self.connect_auth_type,
            url_only: self.connect_url_only,
            oracle_conn_type: self.connect_oracle_conn_type,
            oracle_tns_admin: self
                .connect_oracle_tns_admin_input
                .read(cx)
                .value()
                .to_string(),
            oracle_service: self.connect_db_input.read(cx).value().to_string(),
            oracle_user: self.connect_user_input.read(cx).value().to_string(),
            password: self.connect_password_input.read(cx).value().to_string(),
            editing_id: self.editing_connection_id,
            read_only: self.connect_read_only,
            environment: self.connect_env,
            use_aws_iam: self.connect_use_aws_iam,
            aws_region: self.connect_aws_region_input.read(cx).value().to_string(),
            use_ssh: self.connect_use_ssh,
            ssh_host: self.connect_ssh_host_input.read(cx).value().to_string(),
            ssh_user: self.connect_ssh_user_input.read(cx).value().to_string(),
            ssh_auth_mode: self.connect_ssh_auth_mode,
            ssh_key: self.connect_ssh_key_input.read(cx).value().to_string(),
            ssh_passphrase: self
                .connect_ssh_passphrase_input
                .read(cx)
                .value()
                .to_string(),
            ssh_password: self.connect_ssh_password_input.read(cx).value().to_string(),
        };
        build_connection_config_from_values(values)
    }

    pub(super) fn test_connection_from_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_testing_connection {
            return;
        }
        let cfg = match self.build_connection_config_from_form(cx) {
            Ok(c) => c,
            Err(msg) => {
                self.connect_error = Some(msg);
                self.connect_test_result = None;
                cx.notify();
                return;
            }
        };

        self.connect_error = None;
        self.connect_test_result = None;

        let conn_name = cfg.name.clone();
        let engine_name = cfg.engine().display_name();
        let subtitle = cfg.subtitle();
        let cfg_for_prompt = cfg.clone();
        let (rx, abort) = runtime::spawn_db_abortable(async move {
            let started = std::time::Instant::now();
            let driver = opengrip_drivers::connect(&cfg).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(started.elapsed().as_millis())
        });
        let test_gen = self.start_test_conn_op(abort, cx);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    let _ = ws.finish_test_conn_op(test_gen);
                    cx.notify();
                });
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                let Some(elapsed_ms) = ws.finish_test_conn_op(test_gen) else {
                    return;
                };
                match outcome {
                    Ok(ms) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("TEST CONNECTION {conn_name} ({engine_name})"),
                            ms as u64,
                            None,
                            None,
                        );
                        ws.connect_test_result = Some(Ok(format!(
                            "Succeeded in {ms} ms · {engine_name} ({subtitle})"
                        )));
                    }
                    Err(err) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("TEST CONNECTION {conn_name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            Some(err.to_string()),
                        );
                        ws.connect_test_result = Some(Err(format!("Test failed: {err}")));
                        ws.maybe_handle_password_error(
                            &err,
                            cfg_for_prompt,
                            PasswordRetryAction::TestConnectModal,
                            Some(window),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn submit_new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = match self.build_connection_config_from_form(cx) {
            Ok(c) => c,
            Err(msg) => {
                self.connect_error = Some(msg);
                cx.notify();
                return;
            }
        };

        let persist = self.connect_save;
        self.connect_and_add(cfg, persist, window, cx);
    }

    pub(super) fn save_connection_without_connecting(&mut self, cx: &mut Context<Self>) {
        let cfg = match self.build_connection_config_from_form(cx) {
            Ok(c) => c,
            Err(msg) => {
                self.connect_error = Some(msg);
                cx.notify();
                return;
            }
        };

        if let Err(err) = self.store.save_connection(&cfg) {
            self.connect_error = Some(format!("Failed to save connection: {err}"));
            cx.notify();
            return;
        }

        let target_id = cfg.id;
        let name = cfg.name.clone();
        let mut target_changed = false;
        let was_edit = if let Some(slot) = self
            .connections
            .iter_mut()
            .find(|c| c.config.id == target_id)
        {
            target_changed = slot.config.target != cfg.target
                || slot.config.ssh_tunnel != cfg.ssh_tunnel
                || slot.config.enterprise_auth != cfg.enterprise_auth;
            slot.config = cfg;
            if target_changed {
                slot.driver = None;
                slot.in_transaction = false;
                slot.uncommitted_changes = 0;
                slot.clear_schema_cache();
            }
            true
        } else {
            self.connections.push(ConnectionEntry {
                config: cfg,
                driver: None,
                is_demo: false,
                auto_commit: true,
                in_transaction: false,
                uncommitted_changes: 0,
                cached_databases: Vec::new(),
                cached_active_database: None,
                schema_cache: OnceCell::new(),
                cached_active_schema: None,
            });
            false
        };

        if was_edit && target_changed && self.active_connection_id == target_id {
            self.schemas.clear();
            self.databases.clear();
            self.active_database = None;
            self.active_schema = None;
            self.sync_shared_schemas();
            self.refresh_active_connection_tab_diagnostics(cx);
        }

        self.modal_stack.remove(NativeDialogKind::Connect);
        self.editing_connection_id = None;
        self.connect_error = None;
        self.connect_test_result = None;
        self.status_notice = Some(if was_edit {
            format!("Saved changes to {name}")
        } else {
            format!("Saved connection {name}")
        });
        cx.notify();
    }

    pub(super) fn connect_and_add(
        &mut self,
        cfg: ConnectionConfig,
        persist: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_connecting = true;
        self.connect_error = None;
        self.connect_test_result = None;
        self.status_notice = Some(format!("Connecting to {}...", cfg.name));

        let conn_name = cfg.name.clone();
        let engine_name = cfg.engine().display_name();
        let cfg_clone = cfg.clone();
        let (rx, abort) = runtime::spawn_db_abortable(async move {
            let driver = opengrip_drivers::connect(&cfg_clone).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(driver)
        });
        let op_gen = self.start_conn_op(format!("CONNECT {conn_name} ({engine_name})"), abort, cx);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    let _ = ws.finish_conn_op(op_gen);
                    cx.notify();
                });
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                let Some(elapsed_ms) = ws.finish_conn_op(op_gen) else {
                    return;
                };
                match outcome {
                    Ok(driver) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("CONNECT {conn_name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            None,
                        );
                        if persist && let Err(err) = ws.store.save_connection(&cfg) {
                            tracing::warn!("Failed to persist connection: {err}");
                        }
                        let target_id = cfg.id;
                        let name = cfg.name.clone();
                        let was_edit = if let Some(slot) =
                            ws.connections.iter_mut().find(|c| c.config.id == target_id)
                        {
                            slot.config = cfg;
                            slot.driver = Some(driver);
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                            slot.clear_schema_cache();
                            true
                        } else {
                            ws.connections.push(ConnectionEntry {
                                config: cfg,
                                driver: Some(driver),
                                is_demo: false,
                                auto_commit: true,
                                in_transaction: false,
                                uncommitted_changes: 0,
                                cached_databases: Vec::new(),
                                cached_active_database: None,
                                schema_cache: OnceCell::new(),
                                cached_active_schema: None,
                            });
                            false
                        };
                        ws.modal_stack.remove(NativeDialogKind::Connect);
                        ws.editing_connection_id = None;
                        ws.connect_error = None;
                        ws.connect_test_result = None;
                        ws.switch_connection(target_id, window, cx);
                        ws.status_notice = Some(if was_edit {
                            format!("Updated & reconnected to {name}")
                        } else if persist {
                            format!("Connected & saved {name} (secrets in macOS Keychain)")
                        } else {
                            format!("Connected to {name}")
                        });
                    }
                    Err(err) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("CONNECT {conn_name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            Some(err.to_string()),
                        );
                        ws.connect_error = Some(err.to_string());
                        if ws.maybe_handle_password_error(
                            &err,
                            cfg,
                            PasswordRetryAction::SubmitConnectModal { persist },
                            Some(window),
                            cx,
                        ) {
                            ws.status_notice =
                                Some(format!("Password update required ({conn_name})"));
                        } else {
                            ws.status_notice = Some("Connection failed".to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_connect_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_editing = self.editing_connection_id.is_some();
        let supports_ssl = matches!(
            self.connect_engine,
            ConnectFormEngine::Postgres | ConnectFormEngine::MySql
        );
        let supports_ssh = matches!(
            self.connect_engine,
            ConnectFormEngine::Postgres | ConnectFormEngine::MySql | ConnectFormEngine::Oracle
        );
        let is_file_engine = matches!(
            self.connect_engine,
            ConnectFormEngine::Sqlite | ConnectFormEngine::DuckDb
        );
        let db_field_label = if self.connect_engine == ConnectFormEngine::Oracle {
            self.connect_oracle_conn_type.service_field_label()
        } else {
            self.connect_engine.to_engine_kind().database_field_label()
        };
        let supports_url_only = matches!(
            self.connect_engine,
            ConnectFormEngine::Postgres
                | ConnectFormEngine::MySql
                | ConnectFormEngine::MsSql
                | ConnectFormEngine::MongoDb
                | ConnectFormEngine::Redis
        );
        let is_oracle = self.connect_engine == ConnectFormEngine::Oracle;
        let is_oracle_tns = is_oracle && self.connect_oracle_conn_type == OracleConnectionType::Tns;
        let is_oracle_url_only =
            is_oracle && self.connect_oracle_conn_type == OracleConnectionType::UrlOnly;
        let effective_url_only = is_oracle_url_only || (supports_url_only && self.connect_url_only);
        let supported_auth_types = AuthType::supported_for(self.connect_engine.to_engine_kind());
        let show_auth_selector = !is_file_engine && supported_auth_types.len() > 1;
        let uri_label = match self.connect_engine {
            ConnectFormEngine::Postgres => {
                "URL (live-synced — supports ?sslmode=...&sslrootcert=...)"
            }
            ConnectFormEngine::MySql => "URL (live-synced — mysql://user:pass@host:3306/db)",
            ConnectFormEngine::Oracle => match self.connect_oracle_conn_type {
                OracleConnectionType::ServiceName => {
                    "URL (live-synced — oracle://user:pass@host:1521/service)"
                }
                OracleConnectionType::Sid => "URL (live-synced — oracle://user:pass@host:1521/SID)",
                OracleConnectionType::Tns => "TNS Summary URI (uses TNS Alias & tnsnames.ora)",
                OracleConnectionType::UrlOnly => {
                    "Connect URL or Full Oracle Descriptor (e.g. (DESCRIPTION=...) or tcps://host:2484/svc)"
                }
            },
            ConnectFormEngine::ClickHouse => "URL (live-synced — http(s)://user:pass@host:8123/db)",
            ConnectFormEngine::LibSql => {
                "URL (live-synced — libsql://mydb-org.turso.io?authToken=...)"
            }
            ConnectFormEngine::MsSql => "URL (live-synced — mssql://sa:pass@localhost:1433/master)",
            ConnectFormEngine::Snowflake => {
                "URL (live-synced — snowflake://account.snowflakecomputing.com/DB?warehouse=WH)"
            }
            ConnectFormEngine::BigQuery => {
                "URL (live-synced — bigquery://my-gcp-project/my_dataset)"
            }
            ConnectFormEngine::Redis => "URL (live-synced — redis://:pass@localhost:6379/0)",
            ConnectFormEngine::MongoDb => {
                "URL (live-synced — mongodb://user:pass@localhost:27017/admin)"
            }
            ConnectFormEngine::DuckDb => {
                "DuckDB File Path (or :memory: — also drop .parquet/.csv/.json!)"
            }
            ConnectFormEngine::Sqlite => "SQLite File Path",
        };

        let mut engine_menu = v_flex()
            .id("connect-engine-menu")
            .absolute()
            .top(px(34.))
            .left_0()
            .w(px(230.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        for &eng in ConnectFormEngine::ALL {
            let is_selected = self.connect_engine == eng;
            engine_menu = engine_menu.child(
                h_flex()
                    .id(SharedString::from(format!("pick-eng-{}", eng.label())))
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(is_selected, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.connect_engine_dropdown_open = false;
                        ws.connect_test_result = None;
                        ws.switch_connect_engine(eng, window, cx);
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(render_engine_icon(eng.to_engine_kind(), 15.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(if is_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(cx.theme().foreground)
                                    .child(eng.label()),
                            ),
                    )
                    .when(is_selected, |row| {
                        row.child(div().text_xs().text_color(cx.theme().primary).child("✓"))
                    }),
            );
        }

        let engine_dropdown = div()
            .relative()
            .child(
                h_flex()
                    .id("connect-engine-dropdown-trigger")
                    .w(px(230.))
                    .h(px(30.))
                    .px_2p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(if self.connect_engine_dropdown_open {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.connect_engine_dropdown_open = !ws.connect_engine_dropdown_open;
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(render_engine_icon(
                                self.connect_engine.to_engine_kind(),
                                15.,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(self.connect_engine.label()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.connect_engine_dropdown_open {
                                "▴"
                            } else {
                                "▾"
                            }),
                    ),
            )
            .when(self.connect_engine_dropdown_open, |el| {
                el.child(deferred(engine_menu).with_priority(60))
            });

        let mut card = v_flex()
            .id("connect-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .on_click(cx.listener(|ws, _, _, cx| {
                if ws.connect_engine_dropdown_open {
                    ws.connect_engine_dropdown_open = false;
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Configure target engine, TLS/SSH options, and test connectivity before saving"),
                    ),
            )
            .child(
                v_flex()
                    .id("connect-modal-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .overflow_y_scroll()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Database Engine"),
                                    )
                                    .child(engine_dropdown),
                            )
                            .child(
                                Button::new("cycle-env")
                                    .xsmall()
                                    .secondary()
                                    .label(format!("Env: {}", self.connect_env.label()))
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.connect_env = ws.connect_env.next();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2p5()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Display Name"),
                                    )
                                    .child(Input::new(&self.connect_name_input).small()),
                            )
                            .child({
                                let all_folders = self.all_connection_folders();
                                let selected_label = self
                                    .connect_folder_selected
                                    .clone()
                                    .unwrap_or_else(|| "(Root — No Folder)".to_string());
                                let dd_open = self.connect_folder_dropdown_open;
                                v_flex()
                                    .w(px(210.))
                                    .gap_1()
                                    .relative()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Folder"),
                                    )
                                    .child(
                                        h_flex()
                                            .id("connect-folder-picker-btn")
                                            .w_full()
                                            .h(px(28.))
                                            .px_2()
                                            .justify_between()
                                            .items_center()
                                            .gap_1()
                                            .rounded_md()
                                            .bg(cx.theme().background)
                                            .border_1()
                                            .border_color(if dd_open {
                                                cx.theme().primary
                                            } else {
                                                cx.theme().input
                                            })
                                            .cursor_pointer()
                                            .hover(|s| s.border_color(cx.theme().primary))
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.connect_folder_dropdown_open =
                                                    !ws.connect_folder_dropdown_open;
                                                cx.notify();
                                            }))
                                            .child(
                                                h_flex()
                                                    .gap_1()
                                                    .items_center()
                                                    .overflow_hidden()
                                                    .child(render_object_icon(
                                                        SchemaObjectIcon::Folder,
                                                        12.,
                                                        cx.theme().warning_foreground,
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(
                                                                if self
                                                                    .connect_folder_selected
                                                                    .is_some()
                                                                {
                                                                    cx.theme().foreground
                                                                } else {
                                                                    cx.theme().muted_foreground
                                                                },
                                                            )
                                                            .truncate()
                                                            .child(selected_label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("▾"),
                                            ),
                                    )
                                    .when(dd_open, |box_el| {
                                        let mut list = v_flex()
                                            .id("connect-folder-dropdown-list")
                                            .absolute()
                                            .top(px(50.))
                                            .left_0()
                                            .w_full()
                                            .max_h(px(180.))
                                            .overflow_y_scroll()
                                            .py_1()
                                            .rounded_md()
                                            .bg(cx.theme().popover)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .shadow_md()
                                            .child(
                                                h_flex()
                                                    .id("connect-folder-opt-root")
                                                    .w_full()
                                                    .px_2p5()
                                                    .py_1()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .when(
                                                        self.connect_folder_selected.is_none(),
                                                        |r| r.bg(cx.theme().sidebar_accent),
                                                    )
                                                    .hover(|s| s.bg(cx.theme().list_hover))
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.connect_folder_selected = None;
                                                        ws.connect_folder_dropdown_open = false;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child("(Root — No Folder)"),
                                                    ),
                                            );
                                        for (ix, fpath) in all_folders.into_iter().enumerate() {
                                            let is_sel = self
                                                .connect_folder_selected
                                                .as_deref()
                                                == Some(fpath.as_str());
                                            let f_choose = fpath.clone();
                                            list = list.child(
                                                h_flex()
                                                    .id(SharedString::from(format!(
                                                        "connect-folder-opt-{ix}"
                                                    )))
                                                    .w_full()
                                                    .px_2p5()
                                                    .py_1()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .when(is_sel, |r| {
                                                        r.bg(cx.theme().sidebar_accent)
                                                    })
                                                    .hover(|s| s.bg(cx.theme().list_hover))
                                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                                        ws.connect_folder_selected =
                                                            Some(f_choose.clone());
                                                        ws.connect_folder_dropdown_open = false;
                                                        cx.notify();
                                                    }))
                                                    .child(render_object_icon(
                                                        SchemaObjectIcon::Folder,
                                                        11.,
                                                        cx.theme().warning_foreground,
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().foreground)
                                                            .truncate()
                                                            .child(fpath),
                                                    ),
                                            );
                                        }
                                        box_el.child(deferred(list).with_priority(60))
                                    })
                            }),
                    )
                    .when(!is_file_engine && (is_oracle || supports_url_only || show_auth_selector), |this| {
                        let mut conn_type_pills = h_flex().gap_1().items_center().flex_wrap();
                        if is_oracle {
                            for &ct in OracleConnectionType::ALL {
                                let active = self.connect_oracle_conn_type == ct;
                                conn_type_pills = conn_type_pills.child(
                                    Button::new(SharedString::from(format!(
                                        "ora-conn-type-{}",
                                        ct.label()
                                    )))
                                    .xsmall()
                                    .with_variant(if active {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(ct.label())
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.connect_oracle_conn_type = ct;
                                        ws.connect_url_only = ct == OracleConnectionType::UrlOnly;
                                        cx.notify();
                                    })),
                                );
                            }
                        } else if supports_url_only {
                            for (is_url, lbl) in [(false, "Default"), (true, "URL Only")] {
                                let active = self.connect_url_only == is_url;
                                conn_type_pills = conn_type_pills.child(
                                    Button::new(SharedString::from(format!("conn-type-{lbl}")))
                                        .xsmall()
                                        .with_variant(if active {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Secondary
                                        })
                                        .label(lbl)
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            ws.connect_url_only = is_url;
                                            cx.notify();
                                        })),
                                );
                            }
                        }

                        let mut auth_pills = h_flex().gap_1().items_center().flex_wrap();
                        for &at in supported_auth_types {
                            let active = self.connect_auth_type == at;
                            auth_pills = auth_pills.child(
                                Button::new(SharedString::from(format!("auth-type-{}", at.label())))
                                    .xsmall()
                                    .with_variant(if active {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(at.label())
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.connect_auth_type = at;
                                        ws.connect_use_aws_iam = at == AuthType::AwsRdsIam;
                                        if at == AuthType::AwsRdsIam
                                            && ws.connect_ssl == SslMode::Disable
                                        {
                                            ws.connect_ssl = SslMode::Require;
                                        }
                                        cx.notify();
                                    })),
                            );
                        }

                        this.child(
                            h_flex()
                                .w_full()
                                .gap_3()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .when(is_oracle || supports_url_only, |row| {
                                    row.child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("Connection:"),
                                            )
                                            .child(conn_type_pills),
                                    )
                                })
                                .when(show_auth_selector, |row| {
                                    row.child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("Auth:"),
                                            )
                                            .child(auth_pills),
                                    )
                                }),
                        )
                    })
                    .when(!is_file_engine && is_oracle_tns, |this| {
                        this.child(
                            h_flex()
                                .w_full()
                                .gap_2p5()
                                .items_end()
                                .child(
                                    v_flex()
                                        .w(px(190.))
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("TNS Alias"),
                                        )
                                        .child(Input::new(&self.connect_db_input).small()),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("TNS Admin (tnsnames.ora, optional)"),
                                        )
                                        .child(
                                            Input::new(&self.connect_oracle_tns_admin_input)
                                                .small(),
                                        ),
                                )
                                .child(
                                    Button::new("browse-tns-admin")
                                        .small()
                                        .label("Browse...")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.browse_tns_admin_file(window, cx);
                                        })),
                                ),
                        )
                    })
                    .when(!is_file_engine && !is_oracle_tns && !effective_url_only, |this| {
                        this.child(
                            h_flex()
                                .w_full()
                                .gap_2p5()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Host"),
                                        )
                                        .child(Input::new(&self.connect_host_input).small()),
                                )
                                .child(
                                    v_flex()
                                        .w(px(110.))
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Port"),
                                        )
                                        .child(Input::new(&self.connect_port_input).small()),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(db_field_label),
                                        )
                                        .child(Input::new(&self.connect_db_input).small()),
                                ),
                        )
                    })
                    .when(!is_file_engine, |this| {
                        match self.connect_auth_type {
                            AuthType::NoAuth => this.child(
                                div()
                                    .w_full()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(cx.theme().sidebar)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        "No Auth — connecting without username or password (trust / local peer / anonymous).",
                                    ),
                            ),
                            AuthType::PgPass => this.child(
                                h_flex()
                                    .w_full()
                                    .gap_2p5()
                                    .items_end()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("User"),
                                            )
                                            .child(Input::new(&self.connect_user_input).small()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(cx.theme().sidebar)
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(
                                                "Password read automatically from ~/.pgpass ($PGPASSFILE).",
                                            ),
                                    ),
                            ),
                            AuthType::UserAndPassword | AuthType::AwsRdsIam => this.child(
                                h_flex()
                                    .w_full()
                                    .gap_2p5()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("User"),
                                            )
                                            .child(Input::new(&self.connect_user_input).small()),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("Password"),
                                            )
                                            .child(
                                                Input::new(&self.connect_password_input)
                                                    .small()
                                                    .mask_toggle(),
                                            ),
                                    ),
                            ),
                        }
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_end()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(uri_label),
                                            )
                                            .when(!is_file_engine, |row| {
                                                row.child(
                                                    Button::new("toggle-url-secret")
                                                        .ghost()
                                                        .xsmall()
                                                        .label(if self.connect_url_show_secret {
                                                            "Hide secret in URL"
                                                        } else {
                                                            "Show secret in URL"
                                                        })
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.connect_url_show_secret =
                                                                    !ws.connect_url_show_secret;
                                                                ws.sync_url_from_structured_fields(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(Input::new(&self.connect_uri_input).small()),
                            )
                            .when(is_file_engine, |this| {
                                this.child(
                                    Button::new("browse-local-db")
                                        .small()
                                        .label("Browse...")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.browse_local_db_file(window, cx);
                                        })),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .when(supports_ssl, |this| {
                                this.child(
                                    Button::new("cycle-ssl")
                                        .xsmall()
                                        .ghost()
                                        .label(format!("SSL: {}", self.connect_ssl.label()))
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.connect_ssl = ws.connect_ssl.next();
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(supports_ssh, |this| {
                                this.child(
                                    Button::new("toggle-ssh")
                                        .xsmall()
                                        .ghost()
                                        .label(if self.connect_use_ssh {
                                            "☑ SSH Tunnel"
                                        } else {
                                            "☐ SSH Tunnel"
                                        })
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.connect_use_ssh = !ws.connect_use_ssh;
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(
                                matches!(
                                    self.connect_engine,
                                    ConnectFormEngine::Postgres | ConnectFormEngine::MySql
                                ),
                                |this| {
                                    this.child(
                                        Button::new("toggle-aws-iam")
                                            .xsmall()
                                            .ghost()
                                            .label(if self.connect_use_aws_iam {
                                                "☑ AWS RDS IAM"
                                            } else {
                                                "☐ AWS RDS IAM"
                                            })
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.connect_use_aws_iam = !ws.connect_use_aws_iam;
                                                ws.connect_auth_type = if ws.connect_use_aws_iam {
                                                    AuthType::AwsRdsIam
                                                } else {
                                                    AuthType::UserAndPassword
                                                };
                                                if ws.connect_use_aws_iam
                                                    && ws.connect_ssl == SslMode::Disable
                                                {
                                                    ws.connect_ssl = SslMode::Require;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                },
                            )
                            .child(
                                Button::new("toggle-ro")
                                    .xsmall()
                                    .ghost()
                                    .label(if self.connect_read_only {
                                        "☑ Read-Only"
                                    } else {
                                        "☐ Read-Only"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.connect_read_only = !ws.connect_read_only;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("toggle-save")
                                    .xsmall()
                                    .ghost()
                                    .label(if self.connect_save {
                                        "☑ Save (Keychain)"
                                    } else {
                                        "☐ Save (Keychain)"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.connect_save = !ws.connect_save;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(
                        self.connect_engine == ConnectFormEngine::Postgres
                            && self.connect_ssl.verifies_cert(),
                        |this| {
                            this.child(
                                v_flex()
                                    .w_full()
                                    .p_2p5()
                                    .gap_1p5()
                                    .rounded_md()
                                    .bg(cx.theme().sidebar)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child("CA Certificate (.pem, optional)"),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div().flex_1().child(
                                                    Input::new(&self.connect_ssl_root_cert_input)
                                                        .small(),
                                                ),
                                            )
                                            .child(
                                                Button::new("browse-ssl-root-cert")
                                                    .small()
                                                    .label("Browse...")
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.browse_ssl_root_cert_file(window, cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(
                                                "Leave blank to use OS trust store. For AWS RDS with Verify CA / Verify Full, select global-bundle.pem (or switch to SSL: Require).",
                                            ),
                                    ),
                            )
                        },
                    )
                    .when(
                        matches!(
                            self.connect_engine,
                            ConnectFormEngine::Postgres | ConnectFormEngine::MySql
                        ) && self.connect_use_aws_iam,
                        |this| {
                            this.child(
                                v_flex()
                                    .w_full()
                                    .p_2p5()
                                    .gap_2()
                                    .rounded_md()
                                    .bg(cx.theme().sidebar)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().foreground)
                                                    .child("AWS SigV4 RDS IAM Auth (15-min token)"),
                                            )
                                            .child(
                                                Button::new("generate-aws-iam-token")
                                                    .primary()
                                                    .xsmall()
                                                    .label("Generate IAM Token")
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.generate_aws_iam_token_in_modal(
                                                            window, cx,
                                                        );
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .child(
                                                v_flex()
                                                    .w(px(140.))
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child("AWS Region"),
                                                    )
                                                    .child(
                                                        Input::new(&self.connect_aws_region_input)
                                                            .small(),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child("Access Key ID (optional)"),
                                                    )
                                                    .child(
                                                        Input::new(
                                                            &self.connect_aws_access_key_input,
                                                        )
                                                        .small(),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child("Secret Access Key (optional)"),
                                                    )
                                                    .child(
                                                        Input::new(
                                                            &self.connect_aws_secret_key_input,
                                                        )
                                                        .small(),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child("Session Token (optional)"),
                                                    )
                                                    .child(
                                                        Input::new(
                                                            &self.connect_aws_session_token_input,
                                                        )
                                                        .small(),
                                                    ),
                                            ),
                                    ),
                            )
                        },
                    )
                    .when(supports_ssh && self.connect_use_ssh, |this| {
                        this.child(
                            v_flex()
                                .w_full()
                                .p_2p5()
                                .gap_2()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_2()
                                        .items_end()
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child("SSH Host:Port"),
                                                )
                                                .child(
                                                    Input::new(&self.connect_ssh_host_input)
                                                        .small(),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w(px(160.))
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child("SSH User"),
                                                )
                                                .child(
                                                    Input::new(&self.connect_ssh_user_input)
                                                        .small(),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1()
                                                .items_center()
                                                .child(
                                                    Button::new("ssh-auth-key")
                                                        .xsmall()
                                                        .with_variant(
                                                            if self.connect_ssh_auth_mode
                                                                == ConnectSshAuthMode::KeyFile
                                                            {
                                                                ButtonVariant::Primary
                                                            } else {
                                                                ButtonVariant::Secondary
                                                            },
                                                        )
                                                        .label("Key File")
                                                        .on_click(cx.listener(|ws, _, _, cx| {
                                                            ws.connect_ssh_auth_mode =
                                                                ConnectSshAuthMode::KeyFile;
                                                            cx.notify();
                                                        })),
                                                )
                                                .child(
                                                    Button::new("ssh-auth-password")
                                                        .xsmall()
                                                        .with_variant(
                                                            if self.connect_ssh_auth_mode
                                                                == ConnectSshAuthMode::Password
                                                            {
                                                                ButtonVariant::Primary
                                                            } else {
                                                                ButtonVariant::Secondary
                                                            },
                                                        )
                                                        .label("Password")
                                                        .on_click(cx.listener(|ws, _, _, cx| {
                                                            ws.connect_ssh_auth_mode =
                                                                ConnectSshAuthMode::Password;
                                                            cx.notify();
                                                        })),
                                                )
                                                .child(
                                                    Button::new("ssh-auth-agent")
                                                        .xsmall()
                                                        .with_variant(
                                                            if self.connect_ssh_auth_mode
                                                                == ConnectSshAuthMode::Agent
                                                            {
                                                                ButtonVariant::Primary
                                                            } else {
                                                                ButtonVariant::Secondary
                                                            },
                                                        )
                                                        .label("ssh-agent")
                                                        .on_click(cx.listener(|ws, _, _, cx| {
                                                            ws.connect_ssh_auth_mode =
                                                                ConnectSshAuthMode::Agent;
                                                            cx.notify();
                                                        })),
                                                ),
                                        ),
                                )
                                .when(
                                    self.connect_ssh_auth_mode == ConnectSshAuthMode::KeyFile,
                                    |box_el| {
                                        box_el
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .gap_2()
                                                    .items_end()
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(
                                                                        cx.theme().muted_foreground,
                                                                    )
                                                                    .child("SSH Private Key Path"),
                                                            )
                                                            .child(
                                                                Input::new(
                                                                    &self.connect_ssh_key_input,
                                                                )
                                                                .small(),
                                                            ),
                                                    )
                                                    .child(
                                                        Button::new("browse-ssh-key")
                                                            .small()
                                                            .label("Browse Key...")
                                                            .on_click(cx.listener(
                                                                |ws, _, window, cx| {
                                                                    ws.browse_ssh_key_file(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .w_full()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child("Key Passphrase (optional)"),
                                                    )
                                                    .child(
                                                        Input::new(
                                                            &self.connect_ssh_passphrase_input,
                                                        )
                                                        .small(),
                                                    ),
                                            )
                                    },
                                )
                                .when(
                                    self.connect_ssh_auth_mode == ConnectSshAuthMode::Password,
                                    |box_el| {
                                        box_el.child(
                                            v_flex()
                                                .w_full()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child("SSH Password"),
                                                )
                                                .child(
                                                    Input::new(&self.connect_ssh_password_input)
                                                        .small(),
                                                ),
                                        )
                                    },
                                ),
                        )
                    }),
            );

        if let Some(res) = &self.connect_test_result {
            card = card.child(match res {
                Ok(msg) => div()
                    .mx_4()
                    .mb_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().sidebar)
                    .border_1()
                    .border_color(cx.theme().success)
                    .text_xs()
                    .text_color(cx.theme().success)
                    .child(format!("✓ {msg}")),
                Err(err) => {
                    let tokens = DataGripTokens::for_theme(cx);
                    div()
                        .mx_4()
                        .mb_3()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(tokens.error_bg)
                        .border_1()
                        .border_color(tokens.error_border)
                        .text_xs()
                        .text_color(tokens.error_fg)
                        .child(err.clone())
                }
            });
        }

        if let Some(err) = &self.connect_error {
            let tokens = DataGripTokens::for_theme(cx);
            card = card.child(
                div()
                    .mx_4()
                    .mb_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(tokens.error_bg)
                    .border_1()
                    .border_color(tokens.error_border)
                    .text_xs()
                    .text_color(tokens.error_fg)
                    .child(err.clone()),
            );
        }

        card = card.child(
            h_flex()
                .w_full()
                .px_4()
                .py_3()
                .justify_between()
                .items_center()
                .bg(cx.theme().status_bar)
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(
                            Button::new("test-connect-btn")
                                .secondary()
                                .small()
                                .label(if self.is_testing_connection {
                                    format!(
                                        "Testing… {}",
                                        Self::format_elapsed_secs(self.test_conn_started_at)
                                    )
                                } else {
                                    "Test Connection".to_string()
                                })
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.test_connection_from_form(window, cx);
                                })),
                        )
                        .when(self.is_testing_connection, |row| {
                            row.child(
                                Button::new("cancel-test-connect-btn")
                                    .ghost()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.cancel_test_connection(cx);
                                    })),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new("cancel-connect-btn")
                                .ghost()
                                .small()
                                .label("Cancel")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    if ws.is_connecting {
                                        ws.cancel_active_conn_op(cx);
                                    } else {
                                        if ws.is_testing_connection {
                                            ws.cancel_test_connection(cx);
                                        }
                                        ws.modal_stack.remove(NativeDialogKind::Connect);
                                        ws.editing_connection_id = None;
                                        ws.connect_error = None;
                                        ws.connect_test_result = None;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new("save-connect-only")
                                .secondary()
                                .small()
                                .label("Save")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    if !ws.is_connecting {
                                        ws.save_connection_without_connecting(cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new("submit-connect")
                                .primary()
                                .small()
                                .label(if self.is_connecting {
                                    format!(
                                        "Connecting… {}",
                                        Self::format_elapsed_secs(self.conn_op_started_at)
                                    )
                                } else if is_editing {
                                    "Save & Connect".to_string()
                                } else {
                                    "Connect".to_string()
                                })
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    if !ws.is_connecting {
                                        ws.submit_new_connection(window, cx);
                                    }
                                })),
                        ),
                ),
        );

        card
    }

    pub(super) fn all_connection_folders(&self) -> Vec<String> {
        let persisted = self.connection_folders.iter().map(String::as_str);
        let from_conns = self
            .connections
            .iter()
            .filter_map(|entry| entry.config.folder.as_deref());
        collect_all_folder_prefixes(persisted.chain(from_conns))
    }

    pub(super) fn persist_connection_folders(&self) {
        if let Ok(json) = serde_json::to_string(&self.connection_folders) {
            let _ = self.store.set_setting("connection_folders", &json);
        }
    }

    pub(super) fn open_new_connection_modal_in_folder(
        &mut self,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_new_connection_modal(window, cx);
        self.connect_folder_selected = normalize_folder_path(folder.as_deref());
        cx.notify();
    }

    pub(super) fn open_new_folder_modal(
        &mut self,
        parent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.new_folder_parent = normalize_folder_path(parent.as_deref());
        self.new_folder_error = None;
        self.new_folder_name_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.modal_stack.push(NativeDialogKind::NewFolder);
        cx.notify();
    }

    pub(super) fn submit_new_folder_modal(&mut self, cx: &mut Context<Self>) {
        let raw_name = self.new_folder_name_input.read(cx).value().to_string();
        let full_path = match validate_new_folder_name(&raw_name, self.new_folder_parent.as_deref())
        {
            Ok(path) => path,
            Err(err) => {
                self.new_folder_error = Some(err);
                cx.notify();
                return;
            }
        };
        if !self.connection_folders.iter().any(|f| f == &full_path) {
            self.connection_folders.push(full_path.clone());
            self.connection_folders.sort();
            self.connection_folders.dedup();
            self.persist_connection_folders();
        }
        if let Some(ref parent) = self.new_folder_parent {
            self.expanded_tables
                .remove(&explorer::conn_folder_collapsed_key(parent));
        }
        self.expanded_tables
            .remove(&explorer::conn_folder_collapsed_key(&full_path));
        self.modal_stack.remove(NativeDialogKind::NewFolder);
        self.new_folder_parent = None;
        self.new_folder_error = None;
        self.status_notice = Some(format!("Created folder '{full_path}'"));
        cx.notify();
    }

    pub(super) fn delete_connection_folder(&mut self, folder_path: &str, cx: &mut Context<Self>) {
        let Some(target) = normalize_folder_path(Some(folder_path)) else {
            return;
        };
        let prefix = format!("{target}/");
        let parent_folder = target.rsplit_once('/').map(|(p, _)| p.to_string());

        self.connection_folders
            .retain(|f| f != &target && !f.starts_with(&prefix));
        self.persist_connection_folders();

        let mut affected_ids = Vec::new();
        for entry in &self.connections {
            if entry.is_demo {
                continue;
            }
            if let Some(norm) = normalize_folder_path(entry.config.folder.as_deref())
                && (norm == target || norm.starts_with(&prefix))
            {
                affected_ids.push(entry.config.id);
            }
        }
        let moved_count = affected_ids.len();
        for cid in affected_ids {
            self.ensure_connection_hydrated(cid);
            if let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == cid) {
                entry.config.folder = parent_folder.clone();
                let cfg_clone = entry.config.clone();
                let _ = self.store.save_connection(&cfg_clone);
            }
        }

        self.status_notice = Some(if moved_count > 0 {
            format!(
                "Deleted folder '{target}' ({moved_count} connection(s) moved to {})",
                parent_folder.as_deref().unwrap_or("Root")
            )
        } else {
            format!("Deleted folder '{target}'")
        });
        cx.notify();
    }

    pub(super) fn copy_folder_template(&mut self, folder_path: &str, cx: &mut Context<Self>) {
        let Some(norm) = normalize_folder_path(Some(folder_path)) else {
            return;
        };
        self.copied_folder_path = Some(norm.clone());
        self.status_notice = Some(format!(
            "Copied folder '{norm}' — right-click a folder or empty space to paste"
        ));
        cx.notify();
    }

    pub(super) fn duplicate_connection_folder(
        &mut self,
        src_path: &str,
        target_parent: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(src) = normalize_folder_path(Some(src_path)) else {
            return;
        };
        let existing = self.all_connection_folders();
        let Some(new_root) = next_duplicate_folder_name(&src, target_parent, &existing) else {
            return;
        };

        let src_prefix = format!("{src}/");
        let mut new_folders = vec![new_root.clone()];
        for f in &existing {
            if let Some(suffix) = f.strip_prefix(&src_prefix) {
                new_folders.push(format!("{new_root}/{suffix}"));
            }
        }
        for nf in new_folders {
            if !self.connection_folders.iter().any(|f| f == &nf) {
                self.connection_folders.push(nf);
            }
        }
        self.connection_folders.sort();
        self.connection_folders.dedup();
        self.persist_connection_folders();

        let mut cloned_configs = Vec::new();
        for entry in &self.connections {
            if entry.is_demo {
                continue;
            }
            if let Some(norm) = normalize_folder_path(entry.config.folder.as_deref()) {
                let new_folder = if norm == src {
                    Some(new_root.clone())
                } else {
                    norm.strip_prefix(&src_prefix)
                        .map(|suffix| format!("{new_root}/{suffix}"))
                };
                if let Some(nf) = new_folder {
                    let mut cfg = entry.config.redacted_for_storage();
                    cfg.id = Uuid::new_v4();
                    cfg.folder = Some(nf);
                    cloned_configs.push(cfg);
                }
            }
        }
        let cloned_count = cloned_configs.len();
        for cfg in cloned_configs {
            let _ = self.store.save_connection(&cfg);
            self.connections.push(ConnectionEntry {
                config: cfg,
                driver: None,
                is_demo: false,
                auto_commit: true,
                in_transaction: false,
                uncommitted_changes: 0,
                cached_databases: Vec::new(),
                cached_active_database: None,
                schema_cache: OnceCell::new(),
                cached_active_schema: None,
            });
        }
        self.status_notice = Some(format!(
            "Created folder '{new_root}' ({cloned_count} connection(s) copied)"
        ));
        cx.notify();
    }

    pub(super) fn render_new_folder_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let parent_label = self
            .new_folder_parent
            .clone()
            .unwrap_or_else(|| "Root".to_string());
        v_flex()
            .size_full()
            .bg(cx.theme().popover)
            .p_4()
            .justify_between()
            .gap_3()
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(render_object_icon(
                                SchemaObjectIcon::Folder,
                                15.,
                                cx.theme().warning_foreground,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Location: {parent_label}")),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child("Folder Name"),
                            )
                            .child(Input::new(&self.new_folder_name_input).small()),
                    )
                    .when_some(self.new_folder_error.as_ref(), |el, err| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(err.clone()),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("new-folder-cancel")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.modal_stack.remove(NativeDialogKind::NewFolder);
                                ws.new_folder_parent = None;
                                ws.new_folder_error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("new-folder-create")
                            .primary()
                            .small()
                            .label("Create Folder")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.submit_new_folder_modal(cx);
                            })),
                    ),
            )
    }

    pub(super) fn open_rename_folder_modal(
        &mut self,
        folder_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(norm) = normalize_folder_path(Some(&folder_path)) else {
            return;
        };
        let leaf = norm.rsplit('/').next().unwrap_or(&norm).to_string();
        self.close_all_modals();
        self.rename_folder_source = Some(norm);
        self.new_folder_error = None;
        self.new_folder_name_input.update(cx, |inp, cx| {
            inp.set_value(leaf, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn submit_rename_folder_modal(&mut self, cx: &mut Context<Self>) {
        let Some(old_path) = self.rename_folder_source.clone() else {
            return;
        };
        let raw_name = self.new_folder_name_input.read(cx).value().to_string();
        let existing = self.all_connection_folders();
        let new_path = match rename_folder_path(&old_path, &raw_name, &existing) {
            Ok(p) => p,
            Err(err) => {
                self.new_folder_error = Some(err);
                cx.notify();
                return;
            }
        };

        if new_path != old_path {
            // 1. Update persisted folder list (exact match + nested descendants)
            let mut updated_folders: Vec<String> = self
                .connection_folders
                .iter()
                .map(|f| {
                    rewrite_folder_path_on_rename(f, &old_path, &new_path)
                        .unwrap_or_else(|| f.clone())
                })
                .collect();
            if !updated_folders.iter().any(|f| f == &new_path) {
                updated_folders.push(new_path.clone());
            }
            updated_folders.sort();
            updated_folders.dedup();
            self.connection_folders = updated_folders;
            self.persist_connection_folders();

            // 2. Rewrite & persist all non-demo connections in this folder or its subfolders
            let mut to_update: Vec<(Uuid, String)> = Vec::new();
            for entry in &self.connections {
                if entry.is_demo {
                    continue;
                }
                if let Some(norm) = normalize_folder_path(entry.config.folder.as_deref())
                    && let Some(rewritten) =
                        rewrite_folder_path_on_rename(&norm, &old_path, &new_path)
                {
                    to_update.push((entry.config.id, rewritten));
                }
            }
            let moved_count = to_update.len();
            for (cid, updated_folder) in to_update {
                self.ensure_connection_hydrated(cid);
                if let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == cid) {
                    entry.config.folder = Some(updated_folder);
                    let cfg_clone = entry.config.clone();
                    let _ = self.store.save_connection(&cfg_clone);
                }
            }

            // 3. Migrate collapsed folder state, selection, and copied folder path
            let migrated_keys: Vec<(String, String)> = self
                .expanded_tables
                .iter()
                .filter_map(|k| {
                    let path = k.strip_prefix("conn-folder-collapsed:")?;
                    let rewritten = rewrite_folder_path_on_rename(path, &old_path, &new_path)?;
                    Some((k.clone(), format!("conn-folder-collapsed:{rewritten}")))
                })
                .collect();
            for (old_k, new_k) in migrated_keys {
                self.expanded_tables.remove(&old_k);
                self.expanded_tables.insert(new_k);
            }
            if let Some(sel) = self
                .selected_explorer_node
                .as_deref()
                .and_then(|s| s.strip_prefix("conn-folder:"))
                && let Some(rewritten) = rewrite_folder_path_on_rename(sel, &old_path, &new_path)
            {
                self.selected_explorer_node = Some(format!("conn-folder:{rewritten}"));
            }
            if let Some(copied) = self.copied_folder_path.as_deref()
                && let Some(rewritten) = rewrite_folder_path_on_rename(copied, &old_path, &new_path)
            {
                self.copied_folder_path = Some(rewritten);
            }

            self.status_notice = Some(if moved_count > 0 {
                format!("Renamed folder '{old_path}' → '{new_path}' ({moved_count} connection(s))")
            } else {
                format!("Renamed folder '{old_path}' → '{new_path}'")
            });
        }

        self.rename_folder_source = None;
        self.new_folder_error = None;
        cx.notify();
    }

    pub(super) fn render_rename_folder_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current_path = self.rename_folder_source.clone().unwrap_or_default();
        let parent_label = current_path
            .rsplit_once('/')
            .map(|(p, _)| p.to_string())
            .unwrap_or_else(|| "Root".to_string());
        v_flex()
            .size_full()
            .bg(cx.theme().popover)
            .p_4()
            .justify_between()
            .gap_3()
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(render_object_icon(
                                SchemaObjectIcon::Folder,
                                15.,
                                cx.theme().warning_foreground,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(format!("Renaming '{current_path}' in {parent_label}")),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child("New Folder Name"),
                            )
                            .child(Input::new(&self.new_folder_name_input).small()),
                    )
                    .when_some(self.new_folder_error.as_ref(), |el, err| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(err.clone()),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("rename-folder-cancel")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.rename_folder_source = None;
                                ws.new_folder_error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("rename-folder-confirm")
                            .primary()
                            .small()
                            .label("Rename Folder")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.submit_rename_folder_modal(cx);
                            })),
                    ),
            )
    }

    pub(super) fn move_connections_to_folder(
        &mut self,
        ids: &[Uuid],
        target_folder: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let dest = normalize_folder_path(target_folder.as_deref());
        let mut moved_names: Vec<String> = Vec::new();
        for &id in ids {
            self.ensure_connection_hydrated(id);
            let Some(entry) = self
                .connections
                .iter_mut()
                .find(|c| c.config.id == id && !c.is_demo)
            else {
                continue;
            };
            if normalize_folder_path(entry.config.folder.as_deref()) == dest {
                continue;
            }
            entry.config.folder = dest.clone();
            let cfg_clone = entry.config.clone();
            moved_names.push(entry.config.name.clone());
            let _ = self.store.save_connection(&cfg_clone);
        }
        if moved_names.is_empty() {
            return;
        }
        if let Some(ref f) = dest {
            self.expanded_tables
                .remove(&explorer::conn_folder_collapsed_key(f));
        }
        let dest_label = dest
            .as_deref()
            .map(|f| format!("folder '{f}'"))
            .unwrap_or_else(|| "Root".to_string());
        self.status_notice = Some(if moved_names.len() == 1 {
            format!("Moved '{}' to {dest_label}", moved_names[0])
        } else {
            format!("Moved {} connections to {dest_label}", moved_names.len())
        });
        cx.notify();
    }

    pub(super) fn delete_saved_connections(
        &mut self,
        ids: &[Uuid],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to_delete: Vec<Uuid> = ids
            .iter()
            .copied()
            .filter(|id| {
                self.connections
                    .iter()
                    .any(|c| c.config.id == *id && !c.is_demo)
            })
            .collect();
        let count = to_delete.len();
        for id in to_delete {
            self.selected_connection_ids.remove(&id);
            if self.selection_anchor_conn_id == Some(id) {
                self.selection_anchor_conn_id = None;
            }
            self.delete_saved_connection(id, window, cx);
        }
        if count > 1 {
            self.status_notice = Some(format!("Deleted {count} connections"));
            cx.notify();
        }
    }

    pub(super) fn render_connection_dropdown(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let menu_w = px(280.);
        let origin = clamp_popover_origin(
            point(pos.x - px(40.), pos.y + px(14.)),
            menu_w,
            px(380.),
            viewport,
        );
        let menu_left = origin.x;
        let menu_top = origin.y;

        let visible_conns: Vec<&ConnectionEntry> = self
            .connections
            .iter()
            .filter(|e| !e.is_demo || self.show_demo_connection)
            .collect();

        let mut menu = v_flex()
            .id("connection-dropdown-card")
            .absolute()
            .left(menu_left)
            .top(menu_top)
            .w(menu_w)
            .max_h(px(380.))
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("CONNECTIONS ({})", visible_conns.len())),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));

        for entry in visible_conns {
            let conn_id = entry.config.id;
            let conn_name = entry.config.name.clone();
            let engine = entry.config.engine();
            let is_active = conn_id == self.active_connection_id;
            let is_connected = entry.driver.is_some();
            let env_tag = entry.config.environment;
            let (env_bg, env_fg) = match env_tag {
                EnvironmentTag::Production => (cx.theme().danger, cx.theme().background),
                EnvironmentTag::Staging => (cx.theme().warning, cx.theme().background),
                EnvironmentTag::Local | EnvironmentTag::Development => {
                    (cx.theme().secondary, cx.theme().muted_foreground)
                }
            };

            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("conn-dd-opt-{conn_id}")))
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        if ws.active_connection_id != conn_id {
                            ws.switch_connection(conn_id, window, cx);
                        } else {
                            cx.notify();
                        }
                    }))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1p5()
                            .items_center()
                            .child(div().w(px(6.)).h(px(6.)).rounded_full().flex_shrink_0().bg(
                                if is_connected {
                                    tokens.run_green
                                } else {
                                    cx.theme().muted_foreground.opacity(0.35)
                                },
                            ))
                            .child(render_engine_icon(engine, 13.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(conn_name),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(env_bg)
                                    .text_size(px(9.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(env_fg)
                                    .child(env_tag.label()),
                            )
                            .when(is_active, |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(cx.theme().primary)
                                        .child("✓"),
                                )
                            }),
                    ),
            );
        }

        menu = menu
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("conn-dd-new-connection")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_new_connection_modal(window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .child("+ New Connection..."),
                    ),
            );

        div()
            .id("connection-dropdown-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    pub(super) fn exportable_connections(&self) -> Vec<ConnectionConfig> {
        self.connections
            .iter()
            .filter(|e| !e.is_demo)
            .map(|e| e.config.clone())
            .collect()
    }

    pub(super) fn export_connections_to_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let configs = self.exportable_connections();
        if configs.is_empty() {
            self.transfer_status = Some(Err("No saved connections to export yet.".to_string()));
            cx.notify();
            return;
        }
        let json = match export_connections_json(&configs) {
            Ok(j) => j,
            Err(err) => {
                self.transfer_status = Some(Err(format!("Export failed: {err}")));
                cx.notify();
                return;
            }
        };
        let count = configs.len();
        let default_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join("Desktop"))
            .ok()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.scripts_dir.clone());
        let rx = cx.prompt_for_new_path(&default_dir, Some("opengrip-connections.json"));

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, &json);
            let _ = this.update(cx, |ws, cx| {
                match write_res {
                    Ok(()) => {
                        let msg = format!(
                            "Exported {count} connection(s) (passwords redacted) to {}",
                            path.display()
                        );
                        ws.transfer_status = Some(Ok(msg.clone()));
                        ws.status_notice = Some(msg);
                    }
                    Err(err) => {
                        ws.transfer_status =
                            Some(Err(format!("Failed to write export file: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn copy_connections_to_clipboard(&mut self, cx: &mut Context<Self>) {
        let configs = self.exportable_connections();
        if configs.is_empty() {
            self.transfer_status = Some(Err("No saved connections to copy yet.".to_string()));
            cx.notify();
            return;
        }
        match export_connections_json(&configs) {
            Ok(json) => {
                cx.write_to_clipboard(ClipboardItem::new_string(json));
                let msg = format!(
                    "Copied {} connection(s) as JSON to clipboard (passwords redacted)",
                    configs.len()
                );
                self.transfer_status = Some(Ok(msg.clone()));
                self.status_notice = Some(msg);
            }
            Err(err) => {
                self.transfer_status = Some(Err(format!("Export failed: {err}")));
            }
        }
        cx.notify();
    }

    pub(super) fn apply_imported_connections(
        &mut self,
        imported: Vec<ConnectionConfig>,
        imported_consoles: Vec<SavedConsole>,
        source_label: &str,
        skipped: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut added_conns = 0usize;
        for cfg in imported {
            if let Err(err) = self.store.save_connection(&cfg) {
                tracing::warn!("Failed to persist imported connection {}: {err}", cfg.name);
            }
            self.connections.push(ConnectionEntry {
                config: cfg,
                driver: None,
                is_demo: false,
                auto_commit: true,
                in_transaction: false,
                uncommitted_changes: 0,
                cached_databases: Vec::new(),
                cached_active_database: None,
                schema_cache: OnceCell::new(),
                cached_active_schema: None,
            });
            added_conns += 1;
        }

        let mut added_consoles = 0usize;
        for console in imported_consoles {
            if let Err(err) = self.store.save_console(&console) {
                tracing::warn!(
                    "Failed to persist imported console {}: {err}",
                    console.title
                );
            }
            let engine = self
                .connection_by_id(console.connection_id)
                .map(|c| c.config.engine())
                .unwrap_or(EngineKind::Postgres);
            let mut tab = QueryTab::new(
                console.title.clone(),
                TabKind::Console,
                console.connection_id,
                engine,
                console.sql,
                console.file_path,
                None,
                self.sql_lsp.clone(),
                window,
                cx,
            );
            tab.id = console.id;
            if console.is_active || !self.active_tab_by_conn.contains_key(&console.connection_id) {
                self.active_tab_by_conn
                    .insert(console.connection_id, tab.id);
            }
            self.tabs.push(tab);
            let new_idx = self.tabs.len() - 1;
            self.subscribe_tab_events(new_idx, window, cx);
            added_consoles += 1;
        }

        let skip_note = if skipped.is_empty() {
            String::new()
        } else {
            format!(" · skipped {}", skipped.len())
        };
        let console_note = if added_consoles > 0 {
            format!(" and {added_consoles} console(s)")
        } else {
            String::new()
        };
        let msg = format!(
            "Imported {added_conns} connection(s){console_note} from {source_label}{skip_note}"
        );
        self.transfer_status = Some(Ok(msg.clone()));
        self.status_notice = Some(msg);
        cx.notify();
    }

    pub(super) fn import_connections_from_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select OpenGrip Connections JSON".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read_res = std::fs::read_to_string(&path);
            let _ = this.update_in(cx, |ws, window, cx| match read_res {
                Ok(raw) => {
                    let existing: HashSet<Uuid> =
                        ws.connections.iter().map(|c| c.config.id).collect();
                    match import_connections_json(&raw, &existing) {
                        Ok(list) => {
                            let label = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "JSON file".to_string());
                            ws.apply_imported_connections(
                                list,
                                Vec::new(),
                                &label,
                                &[],
                                window,
                                cx,
                            );
                        }
                        Err(err) => {
                            ws.transfer_status = Some(Err(format!("Import failed: {err}")));
                            cx.notify();
                        }
                    }
                }
                Err(err) => {
                    ws.transfer_status = Some(Err(format!("Failed to read file: {err}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn import_connections_from_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(raw) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.transfer_status = Some(Err("Clipboard does not contain text JSON.".to_string()));
            cx.notify();
            return;
        };
        let existing: HashSet<Uuid> = self.connections.iter().map(|c| c.config.id).collect();
        match import_connections_json(&raw, &existing) {
            Ok(list) => {
                self.apply_imported_connections(list, Vec::new(), "clipboard", &[], window, cx);
            }
            Err(err) => {
                self.transfer_status = Some(Err(format!("Clipboard import failed: {err}")));
                cx.notify();
            }
        }
    }

    pub(super) fn import_datagrip_from_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match import_from_datagrip_path(&path) {
            Ok(res) => {
                if res.connections.is_empty() && res.consoles.is_empty() {
                    let detail = if res.skipped.is_empty() {
                        "No supported connections found in dataSources.xml.".to_string()
                    } else {
                        format!(
                            "No supported connections imported (skipped: {})",
                            res.skipped.join("; ")
                        )
                    };
                    self.transfer_status = Some(Err(detail));
                    cx.notify();
                    return;
                }
                let label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "DataGrip".to_string());
                self.apply_imported_connections(
                    res.connections,
                    res.consoles,
                    &format!("DataGrip ({label})"),
                    &res.skipped,
                    window,
                    cx,
                );
            }
            Err(err) => {
                self.transfer_status = Some(Err(format!("DataGrip import failed: {err}")));
                cx.notify();
            }
        }
    }

    pub(super) fn browse_and_import_datagrip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Select DataGrip dataSources.xml or DataGrip Config Folder".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.import_datagrip_from_path(path, window, cx);
            });
        })
        .detach();
    }

    pub(super) fn render_delete_connection_confirm_modal(
        &self,
        conn_ids: &[Uuid],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let targets: Vec<&ConnectionEntry> = conn_ids
            .iter()
            .filter_map(|id| self.connection_by_id(*id))
            .filter(|e| !e.is_demo)
            .collect();
        if targets.is_empty() {
            return div().into_any_element();
        }
        let delete_ids: Vec<Uuid> = targets.iter().map(|e| e.config.id).collect();
        let is_bulk = targets.len() > 1;
        let count = targets.len();

        let mut body = v_flex()
            .id("delete-conn-confirm-body")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .p_4()
            .gap_2p5();

        if !is_bulk {
            let entry = targets[0];
            let conn_name = entry.config.name.clone();
            let conn_sub = entry.config.subtitle();
            body = body
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child("Are you sure you want to permanently delete this connection?"),
                )
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_2p5()
                        .py_2()
                        .gap_0p5()
                        .rounded_md()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child(conn_name),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(conn_sub),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("This will also remove its Keychain credentials, query history, and saved consoles."),
                );
        } else {
            let mut list_box = v_flex()
                .w_full()
                .min_w_0()
                .p_2()
                .gap_1()
                .rounded_md()
                .bg(cx.theme().sidebar)
                .border_1()
                .border_color(cx.theme().border);
            for entry in &targets {
                list_box = list_box.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .child(render_engine_icon(entry.config.engine(), 12.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(entry.config.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(entry.config.engine().short_tag()),
                        ),
                );
            }
            body = body
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child(format!(
                            "Are you sure you want to permanently delete these {count} connections?"
                        )),
                )
                .child(list_box)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("This will also remove their Keychain credentials, query history, and saved consoles."),
                );
        }

        let card = v_flex()
            .id("confirm-delete-conn-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child({
                let tokens = DataGripTokens::for_theme(cx);
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .bg(tokens.error_bg)
                    .border_b_1()
                    .border_color(tokens.error_border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.error_title)
                            .child("Permanent Action"),
                    )
            })
            .child(body)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("cancel-del-conn")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.confirm_delete_connections.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-del-conn")
                            .danger()
                            .small()
                            .label(if is_bulk {
                                format!("Delete {count} Connections")
                            } else {
                                "Delete Connection".to_string()
                            })
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.confirm_delete_connections.clear();
                                ws.delete_saved_connections(&delete_ids, window, cx);
                            })),
                    ),
            );

        card.into_any_element()
    }

    pub(super) fn clear_password_prompt_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.password_prompt_old_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
            inp.set_value("", window, cx);
        });
        self.password_prompt_new_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
            inp.set_value("", window, cx);
        });
        self.password_prompt_confirm_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
            inp.set_value("", window, cx);
        });
    }

    pub(super) fn apply_pending_password_prompt_init(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(initial_old) = self
            .password_prompt
            .as_mut()
            .and_then(|p| p.pending_input_init.take())
        else {
            return;
        };
        self.password_prompt_old_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
            inp.set_value(initial_old, window, cx);
        });
        self.password_prompt_new_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
            inp.set_value("", window, cx);
        });
        self.password_prompt_confirm_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
            inp.set_value("", window, cx);
        });
    }

    pub(super) fn open_password_prompt(
        &mut self,
        mode: PasswordPromptMode,
        action: PasswordRetryAction,
        config: ConnectionConfig,
        server_message: String,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let initial_old = if mode.uses_change_password_fields() {
            config.credential_password().unwrap_or("").to_string()
        } else {
            String::new()
        };
        let save_default = match &action {
            PasswordRetryAction::SubmitConnectModal { persist } => *persist,
            PasswordRetryAction::TestConnectModal => self.connect_save,
            _ => true,
        };
        let pending_input_init = if let Some(w) = window {
            self.password_prompt_old_input.update(cx, |inp, cx| {
                inp.set_masked(true, w, cx);
                inp.set_value(initial_old.clone(), w, cx);
            });
            self.password_prompt_new_input.update(cx, |inp, cx| {
                inp.set_masked(true, w, cx);
                inp.set_value("", w, cx);
            });
            self.password_prompt_confirm_input.update(cx, |inp, cx| {
                inp.set_masked(true, w, cx);
                inp.set_value("", w, cx);
            });
            None
        } else {
            Some(initial_old)
        };
        self.password_prompt = Some(PasswordPromptState {
            mode,
            action,
            config,
            server_message,
            save_in_keychain: save_default,
            submitting: false,
            error: None,
            pending_input_init,
        });
        cx.notify();
    }

    /// Inspect a connection error and open the DataGrip-style password prompt if it is
    /// an expired server password or an out-of-date/invalid credential. Returns `true` if handled.
    pub(super) fn maybe_handle_password_error(
        &mut self,
        err: &DbError,
        config: ConnectionConfig,
        action: PasswordRetryAction,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        match err {
            DbError::PasswordExpired {
                message,
                can_change_in_band,
            } => {
                let reset_hint = (!can_change_in_band)
                    .then(|| config.expired_password_reset_hint())
                    .flatten();
                self.open_password_prompt(
                    PasswordPromptMode::Expired {
                        can_change_in_band: *can_change_in_band,
                        reset_hint,
                    },
                    action,
                    config,
                    message.clone(),
                    window,
                    cx,
                );
                true
            }
            DbError::AuthenticationFailed(message) => {
                if config.credential_password().is_none() {
                    return false;
                }
                self.open_password_prompt(
                    PasswordPromptMode::OutOfDate,
                    action,
                    config,
                    message.clone(),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    pub(super) fn open_change_active_password_prompt(
        &mut self,
        conn_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_connection_hydrated(conn_id);
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        if entry.is_demo || entry.driver.is_none() || !entry.config.supports_password_change() {
            return;
        }
        self.open_password_prompt(
            PasswordPromptMode::ChangeActive,
            PasswordRetryAction::ChangeActiveConnection { conn_id },
            entry.config,
            String::new(),
            Some(window),
            cx,
        );
    }

    fn sync_connect_modal_password_field(
        &mut self,
        new_password: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal_stack.contains(NativeDialogKind::Connect) {
            self.connect_password_input.update(cx, |inp, cx| {
                inp.set_value(new_password.to_string(), window, cx);
            });
            self.sync_url_from_structured_fields(window, cx);
        }
    }

    pub(super) fn submit_password_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.password_prompt.clone() else {
            return;
        };
        if state.submitting {
            return;
        }
        let old_pw = self.password_prompt_old_input.read(cx).value().to_string();
        let new_pw = self.password_prompt_new_input.read(cx).value().to_string();
        let confirm_pw = self
            .password_prompt_confirm_input
            .read(cx)
            .value()
            .to_string();

        match validate_password_prompt_inputs(&state.mode, &old_pw, &new_pw, &confirm_pw) {
            PasswordPromptValidation::Ok => {}
            PasswordPromptValidation::EmptyPassword => {
                if let Some(p) = self.password_prompt.as_mut() {
                    p.error = Some("Password cannot be empty.".to_string());
                }
                cx.notify();
                return;
            }
            PasswordPromptValidation::EmptyNewPassword => {
                if let Some(p) = self.password_prompt.as_mut() {
                    p.error = Some("New password cannot be empty.".to_string());
                }
                cx.notify();
                return;
            }
            PasswordPromptValidation::MismatchConfirmation => {
                if let Some(p) = self.password_prompt.as_mut() {
                    p.error = Some("New password and confirmation do not match.".to_string());
                }
                cx.notify();
                return;
            }
            PasswordPromptValidation::SameAsOldPassword => {
                if let Some(p) = self.password_prompt.as_mut() {
                    p.error =
                        Some("New password must differ from the current password.".to_string());
                }
                cx.notify();
                return;
            }
        }

        if let Some(p) = self.password_prompt.as_mut() {
            p.submitting = true;
            p.error = None;
        }
        cx.notify();

        let conn_name = state.config.name.clone();
        let engine_name = state.config.engine().display_name();
        let save_in_keychain = state.save_in_keychain;

        // Mode C: Proactive "Change Password..." on an already-connected database
        if let PasswordRetryAction::ChangeActiveConnection { conn_id } = state.action.clone() {
            let Some(active_driver) = self
                .connection_by_id(conn_id)
                .and_then(|e| e.driver.clone())
            else {
                if let Some(p) = self.password_prompt.as_mut() {
                    p.submitting = false;
                    p.error = Some("Connection is no longer active.".to_string());
                }
                cx.notify();
                return;
            };
            let mut updated_cfg = state.config.clone();
            updated_cfg.set_credential_password(new_pw.clone());
            let reconnect_cfg = updated_cfg.clone();
            let old_for_db = old_pw.clone();
            let new_for_db = new_pw.clone();
            let started = std::time::Instant::now();
            let rx = runtime::spawn_db(async move {
                active_driver
                    .change_password(&old_for_db, &new_for_db)
                    .await?;
                // Re-establish a fresh pooled driver with the new password so future pool
                // connections / switch_database calls never use the old password.
                let fresh_driver = opengrip_drivers::connect(&reconnect_cfg).await.ok();
                Ok::<_, DbError>(fresh_driver)
            });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(outcome) = rx.await else {
                    let _ = this.update(cx, |ws, cx| {
                        if let Some(p) = ws.password_prompt.as_mut() {
                            p.submitting = false;
                            p.error = Some("Password change task was cancelled.".to_string());
                        }
                        cx.notify();
                    });
                    return;
                };
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let _ = this.update_in(cx, |ws, window, cx| {
                    match outcome {
                        Ok(fresh_driver) => {
                            ws.record_audit_log(
                                SqlAuditCategory::Connection,
                                format!("CHANGE PASSWORD {conn_name} ({engine_name})"),
                                elapsed_ms,
                                None,
                                None,
                            );
                            if let Some(slot) =
                                ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                            {
                                slot.config.set_credential_password(new_pw.clone());
                                if let Some(drv) = fresh_driver {
                                    slot.driver = Some(drv);
                                }
                                if save_in_keychain
                                    && !slot.is_demo
                                    && let Err(err) = ws.store.save_connection(&slot.config)
                                {
                                    tracing::warn!(
                                        "Failed to save updated password to keychain: {err}"
                                    );
                                }
                            }
                            ws.close_native_dialog(
                                NativeDialogKind::PasswordPrompt,
                                Some(window),
                                cx,
                            );
                            ws.status_notice = Some(if save_in_keychain {
                                format!("Password changed for {conn_name} (saved in Keychain)")
                            } else {
                                format!("Password changed for {conn_name}")
                            });
                        }
                        Err(err) => {
                            ws.record_audit_log(
                                SqlAuditCategory::Connection,
                                format!("CHANGE PASSWORD {conn_name} ({engine_name})"),
                                elapsed_ms,
                                None,
                                Some(err.to_string()),
                            );
                            if let Some(p) = ws.password_prompt.as_mut() {
                                p.submitting = false;
                                p.error = Some(err.to_string());
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        // Modes A & B: Change expired password in-band, OR reconnect with updated password
        let is_in_band_expired = matches!(
            state.mode,
            PasswordPromptMode::Expired {
                can_change_in_band: true,
                ..
            }
        );
        let mut connect_cfg = state.config.clone();
        if is_in_band_expired {
            if !old_pw.is_empty() {
                connect_cfg.set_credential_password(old_pw.clone());
            }
        } else {
            connect_cfg.set_credential_password(new_pw.clone());
            if connect_cfg.enterprise_auth.auth_type == AuthType::NoAuth {
                connect_cfg.enterprise_auth.auth_type = AuthType::UserAndPassword;
            }
        }

        let desired_db = match &state.action {
            PasswordRetryAction::ConnectSaved { conn_id } => {
                if self.active_connection_id == *conn_id {
                    self.active_database.clone()
                } else {
                    None
                }
                .or_else(|| {
                    self.connection_by_id(*conn_id)
                        .and_then(|e| e.cached_active_database.clone())
                })
            }
            _ => None,
        };
        let needs_refresh = matches!(state.action, PasswordRetryAction::ConnectAndRefresh { .. });
        let new_pw_for_db = new_pw.clone();
        let started = std::time::Instant::now();

        let rx = runtime::spawn_db(async move {
            let driver = if is_in_band_expired {
                opengrip_drivers::connect_and_change_expired_password(&connect_cfg, &new_pw_for_db)
                    .await?
            } else {
                opengrip_drivers::connect(&connect_cfg).await?
            };
            driver.test_connection().await?;
            if let Some(ref db) = desired_db
                && driver.current_database().as_deref() != Some(db.as_str())
            {
                let _ = driver.switch_database(db).await;
            }
            let refreshed = if needs_refresh {
                let schemas = driver.load_schema().await?;
                let databases = driver.list_databases().await.unwrap_or_default();
                let current_db = driver.current_database();
                Some((schemas, databases, current_db))
            } else {
                None
            };
            Ok::<_, DbError>((driver, refreshed))
        });

        let action = state.action.clone();
        let base_cfg = state.config.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    if let Some(p) = ws.password_prompt.as_mut() {
                        p.submitting = false;
                        p.error = Some("Connection attempt was cancelled.".to_string());
                    }
                    cx.notify();
                });
                return;
            };
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let _ = this.update_in(cx, |ws, window, cx| {
                match outcome {
                    Ok((driver, refreshed)) => {
                        let audit_verb = if is_in_band_expired {
                            "CHANGE EXPIRED PASSWORD & CONNECT"
                        } else {
                            "UPDATE PASSWORD & CONNECT"
                        };
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("{audit_verb} {conn_name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            None,
                        );
                        ws.complete_password_prompt_success(
                            action,
                            base_cfg,
                            new_pw,
                            save_in_keychain,
                            is_in_band_expired,
                            elapsed_ms,
                            driver,
                            refreshed,
                            window,
                            cx,
                        );
                    }
                    Err(err) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("PASSWORD PROMPT {conn_name} ({engine_name})"),
                            elapsed_ms,
                            None,
                            Some(err.to_string()),
                        );
                        // Two-step DataGrip flow: if the user entered the right password for an
                        // OutOfDate prompt and the server now reports PasswordExpired, transition
                        // directly into the Expired password-change mode with the entered password
                        // pre-filled as Current Password.
                        if let DbError::PasswordExpired {
                            message,
                            can_change_in_band,
                        } = &err
                            && !is_in_band_expired
                        {
                            let mut next_cfg = base_cfg.clone();
                            next_cfg.set_credential_password(new_pw.clone());
                            let reset_hint = (!can_change_in_band)
                                .then(|| next_cfg.expired_password_reset_hint())
                                .flatten();
                            ws.open_password_prompt(
                                PasswordPromptMode::Expired {
                                    can_change_in_band: *can_change_in_band,
                                    reset_hint,
                                },
                                action,
                                next_cfg,
                                message.clone(),
                                Some(window),
                                cx,
                            );
                        } else if let Some(p) = ws.password_prompt.as_mut() {
                            p.submitting = false;
                            p.error = Some(err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn complete_password_prompt_success(
        &mut self,
        action: PasswordRetryAction,
        mut config: ConnectionConfig,
        new_password: String,
        save_in_keychain: bool,
        changed_on_server: bool,
        elapsed_ms: u64,
        driver: Arc<dyn DatabaseDriver>,
        refreshed: Option<(Vec<SchemaInfo>, Vec<String>, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        config.set_credential_password(new_password.clone());
        if config.enterprise_auth.auth_type == AuthType::NoAuth {
            config.enterprise_auth.auth_type = AuthType::UserAndPassword;
        }
        let name = config.name.clone();
        let engine_name = config.engine().display_name();
        let subtitle = config.subtitle();

        self.close_native_dialog(NativeDialogKind::PasswordPrompt, Some(window), cx);

        match action {
            PasswordRetryAction::ConnectSaved { conn_id } => {
                let driver_db = driver.current_database();
                let engine = driver.engine();
                type RestoredCache = (Vec<String>, Option<String>, Vec<SchemaInfo>, Option<String>);
                let mut restored_cache: Option<RestoredCache> = None;
                if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == conn_id) {
                    slot.config.set_credential_password(new_password.clone());
                    if slot.config.enterprise_auth.auth_type == AuthType::NoAuth {
                        slot.config.enterprise_auth.auth_type = AuthType::UserAndPassword;
                    }
                    if save_in_keychain
                        && !slot.is_demo
                        && let Err(err) = self.store.save_connection(&slot.config)
                    {
                        tracing::warn!("Failed to persist updated password: {err}");
                    }
                    slot.driver = Some(driver);
                    slot.in_transaction = false;
                    slot.uncommitted_changes = 0;
                    let candidate_key = driver_db
                        .clone()
                        .or_else(|| slot.cached_active_database.clone())
                        .unwrap_or_default();
                    if let Some(schemas) = slot
                        .schema_cache(&self.store)
                        .get(&candidate_key)
                        .or_else(|| {
                            slot.cached_active_database
                                .as_deref()
                                .and_then(|k| slot.schema_cache(&self.store).get(k))
                        })
                        .or_else(|| slot.schema_cache(&self.store).get(""))
                        .cloned()
                    {
                        restored_cache = Some((
                            slot.cached_databases.clone(),
                            driver_db.or_else(|| slot.cached_active_database.clone()),
                            schemas,
                            slot.cached_active_schema.clone(),
                        ));
                    }
                }
                self.active_connection_id = conn_id;
                self.persist_active_connection_id();
                if let Ok(mut guard) = self.shared_engine.write() {
                    *guard = engine;
                }
                self.ensure_active_tab_for_connection(conn_id, window, cx);
                self.expanded_tables.clear();
                self.selected_table = None;
                self.active_tab_mut().last_error = None;
                if let Some((dbs, active_db, schemas, active_schema)) = restored_cache {
                    self.databases = dbs;
                    self.active_database = active_db.clone();
                    self.schemas = schemas;
                    self.schema_revision = self.schema_revision.wrapping_add(1);
                    self.active_schema = active_schema.or_else(|| {
                        self.schemas
                            .iter()
                            .find(|s| s.name.eq_ignore_ascii_case("public"))
                            .or_else(|| self.schemas.first())
                            .map(|s| s.name.clone())
                    });
                    if let Some(ref db_name) = active_db {
                        self.expanded_tables.insert(format!("db:{db_name}"));
                    }
                    if let Some(focus_schema) = self
                        .active_schema
                        .clone()
                        .or_else(|| self.schemas.first().map(|s| s.name.clone()))
                    {
                        self.expanded_tables
                            .insert(format!("schema:{focus_schema}"));
                        self.expanded_tables
                            .insert(format!("folder:{focus_schema}:tables"));
                    }
                    self.sync_shared_schemas();
                    self.refresh_active_connection_tab_diagnostics(cx);
                } else {
                    self.schemas.clear();
                    self.databases.clear();
                    self.active_database = None;
                    self.active_schema = None;
                    self.refresh_schema(cx);
                }
                self.reload_history(cx);
                self.status_notice = Some(if changed_on_server {
                    format!("Password changed & connected to {name}")
                } else {
                    format!("Password updated & connected to {name}")
                });
            }
            PasswordRetryAction::ConnectAndRefresh { conn_id } => {
                let engine = driver.engine();
                let (schemas, databases, current_db) = refreshed.unwrap_or_default();
                if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == conn_id) {
                    slot.config.set_credential_password(new_password.clone());
                    if slot.config.enterprise_auth.auth_type == AuthType::NoAuth {
                        slot.config.enterprise_auth.auth_type = AuthType::UserAndPassword;
                    }
                    if save_in_keychain
                        && !slot.is_demo
                        && let Err(err) = self.store.save_connection(&slot.config)
                    {
                        tracing::warn!("Failed to persist updated password: {err}");
                    }
                    slot.driver = Some(driver);
                    slot.in_transaction = false;
                    slot.uncommitted_changes = 0;
                    slot.cached_databases = databases.clone();
                    slot.cached_active_database = current_db.clone();
                    let db_key = current_db.clone().unwrap_or_default();
                    slot.schema_cache_mut(&self.store)
                        .insert(db_key, schemas.clone());
                }
                if self.active_connection_id == conn_id {
                    if let Ok(mut guard) = self.shared_engine.write() {
                        *guard = engine;
                    }
                    self.databases = databases;
                    self.active_database = current_db.clone();
                    self.schemas = schemas;
                    self.schema_revision = self.schema_revision.wrapping_add(1);
                    self.selected_table = None;
                    self.expanded_tables.clear();
                    if let Some(ref db_name) = current_db {
                        self.expanded_tables.insert(format!("db:{db_name}"));
                    }
                    self.active_schema = self
                        .schemas
                        .iter()
                        .find(|s| s.name.eq_ignore_ascii_case("public"))
                        .or_else(|| self.schemas.first())
                        .map(|s| s.name.clone());
                    if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == conn_id)
                    {
                        slot.cached_active_schema = self.active_schema.clone();
                    }
                    if let Some(ref focus_schema) = self.active_schema {
                        self.expanded_tables
                            .insert(format!("schema:{focus_schema}"));
                        self.expanded_tables
                            .insert(format!("folder:{focus_schema}:tables"));
                    }
                    self.sync_shared_schemas();
                    self.refresh_active_connection_tab_diagnostics(cx);
                    self.active_tab_mut().last_error = None;
                }
                self.persist_connection_metadata_cache(conn_id);
                self.status_notice = Some(if changed_on_server {
                    format!("Password changed & refreshed {name}")
                } else {
                    format!("Password updated & refreshed {name}")
                });
            }
            PasswordRetryAction::SubmitConnectModal { persist } => {
                self.sync_connect_modal_password_field(&new_password, window, cx);
                let should_persist = persist || save_in_keychain;
                if should_persist && let Err(err) = self.store.save_connection(&config) {
                    tracing::warn!("Failed to persist connection: {err}");
                }
                let target_id = config.id;
                if let Some(slot) = self
                    .connections
                    .iter_mut()
                    .find(|c| c.config.id == target_id)
                {
                    slot.config = config;
                    slot.driver = Some(driver);
                    slot.in_transaction = false;
                    slot.uncommitted_changes = 0;
                    slot.clear_schema_cache();
                } else {
                    self.connections.push(ConnectionEntry {
                        config,
                        driver: Some(driver),
                        is_demo: false,
                        auto_commit: true,
                        in_transaction: false,
                        uncommitted_changes: 0,
                        cached_databases: Vec::new(),
                        cached_active_database: None,
                        schema_cache: OnceCell::new(),
                        cached_active_schema: None,
                    });
                }
                self.modal_stack.remove(NativeDialogKind::Connect);
                self.editing_connection_id = None;
                self.connect_error = None;
                self.connect_test_result = None;
                self.switch_connection(target_id, window, cx);
                self.status_notice = Some(if changed_on_server {
                    format!("Password changed & connected to {name}")
                } else {
                    format!("Password updated & connected to {name}")
                });
            }
            PasswordRetryAction::TestConnectModal => {
                self.sync_connect_modal_password_field(&new_password, window, cx);
                if save_in_keychain
                    && let Some(edit_id) = self.editing_connection_id
                    && let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == edit_id)
                {
                    slot.config.set_credential_password(new_password.clone());
                    if !slot.is_demo {
                        let _ = self.store.save_connection(&slot.config);
                    }
                }
                self.connect_error = None;
                self.connect_test_result = Some(Ok(if changed_on_server {
                    format!(
                        "Password changed & test succeeded in {elapsed_ms} ms · {engine_name} ({subtitle})"
                    )
                } else {
                    format!("Succeeded in {elapsed_ms} ms · {engine_name} ({subtitle})")
                }));
            }
            PasswordRetryAction::ChangeActiveConnection { .. } => {}
        }
    }

    pub(super) fn render_password_prompt_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.password_prompt.as_ref() else {
            return div().into_any_element();
        };
        let engine = state.config.engine();
        let conn_name = state.config.name.clone();
        let username = state
            .config
            .credential_username()
            .filter(|u| !u.trim().is_empty())
            .map(str::to_string);
        let subtitle = state.config.subtitle();
        let uses_change_fields = state.mode.uses_change_password_fields();
        let is_token_engine = matches!(
            engine,
            EngineKind::LibSql | EngineKind::Snowflake | EngineKind::BigQuery
        );
        let save_in_keychain = state.save_in_keychain;
        let submitting = state.submitting;
        let inline_error = state.error.clone();
        let server_message = state.server_message.clone();

        let (headline, sub_copy, submit_label, reset_hint) = match &state.mode {
            PasswordPromptMode::Expired {
                can_change_in_band: true,
                ..
            } => (
                "Database Password Expired",
                "Enter a new password to update your account directly on the server and connect.",
                match state.action {
                    PasswordRetryAction::TestConnectModal => "Change Password & Test",
                    _ => "Change Password & Connect",
                },
                None,
            ),
            PasswordPromptMode::Expired {
                can_change_in_band: false,
                reset_hint,
            } => (
                "Database Password Expired",
                "This server disconnects expired accounts before an in-band password change can be negotiated. Reset the password with the command below, then enter your new password to connect.",
                match state.action {
                    PasswordRetryAction::TestConnectModal => "Update Password & Test",
                    _ => "Update Password & Connect",
                },
                reset_hint.clone(),
            ),
            PasswordPromptMode::ChangeActive => (
                "Change Database Password",
                "Update the login password for this active database connection.",
                "Change Password",
                None,
            ),
            PasswordPromptMode::OutOfDate => (
                if is_token_engine {
                    "Access Token Out of Date"
                } else {
                    "Password Out of Date"
                },
                if is_token_engine {
                    "Authentication failed. Enter your updated access token to reconnect."
                } else {
                    "Authentication failed. Enter your updated password to reconnect."
                },
                match state.action {
                    PasswordRetryAction::TestConnectModal => "Test Connection",
                    _ => "Connect",
                },
                None,
            ),
        };

        let busy_label = if uses_change_fields {
            "Changing Password…"
        } else {
            "Connecting…"
        };

        let mut body = v_flex()
            .flex_1()
            .w_full()
            .p_4()
            .gap_3()
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(render_engine_icon(engine, 16.))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(headline),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(match &username {
                                                Some(u) => {
                                                    format!("{conn_name} · {u} · {subtitle}")
                                                }
                                                None => format!("{conn_name} · {subtitle}"),
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.))
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .text_size(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(engine.short_tag()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(sub_copy),
            );

        if !server_message.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .bg(cx.theme().warning.opacity(0.10))
                    .border_1()
                    .border_color(cx.theme().warning.opacity(0.35))
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(server_message),
            );
        }

        if let Some(hint) = reset_hint {
            let hint_for_copy = hint.clone();
            body = body.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Reset command"),
                            )
                            .child(
                                Button::new("copy-pw-reset-hint")
                                    .ghost()
                                    .xsmall()
                                    .label("Copy Command")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            hint_for_copy.clone(),
                                        ));
                                        ws.status_notice = Some(
                                            "Copied password reset command to clipboard"
                                                .to_string(),
                                        );
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(11.))
                            .text_color(cx.theme().foreground)
                            .child(hint),
                    ),
            );
        }

        if uses_change_fields {
            body = body
                .child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground)
                                .child("Current Password"),
                        )
                        .child(Input::new(&self.password_prompt_old_input).small()),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground)
                                .child("New Password"),
                        )
                        .child(Input::new(&self.password_prompt_new_input).small()),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground)
                                .child("Confirm New Password"),
                        )
                        .child(Input::new(&self.password_prompt_confirm_input).small()),
                );
        } else {
            let field_label = if matches!(state.mode, PasswordPromptMode::Expired { .. }) {
                "New / Updated Password"
            } else if is_token_engine {
                "Access Token"
            } else {
                "Password"
            };
            body = body.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(field_label),
                    )
                    .child(Input::new(&self.password_prompt_new_input).small()),
            );
        }

        body = body.child(
            h_flex()
                .id("pw-prompt-save-toggle")
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(|ws, _, _, cx| {
                    if let Some(p) = ws.password_prompt.as_mut() {
                        p.save_in_keychain = !p.save_in_keychain;
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(14.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(if save_in_keychain {
                            cx.theme().primary
                        } else {
                            cx.theme().border
                        })
                        .bg(if save_in_keychain {
                            cx.theme().primary
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .text_color(cx.theme().primary_foreground)
                        .child(if save_in_keychain { "✓" } else { "" }),
                )
                .child(div().text_xs().text_color(cx.theme().foreground).child(
                    if is_token_engine {
                        "Save updated token in Keychain"
                    } else {
                        "Save new password in Keychain"
                    },
                )),
        );

        if let Some(err) = inline_error {
            body = body.child(
                div()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .bg(cx.theme().danger.opacity(0.10))
                    .border_1()
                    .border_color(cx.theme().danger.opacity(0.35))
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(err),
            );
        }

        let card = v_flex()
            .id("password-prompt-modal")
            .size_full()
            .bg(cx.theme().popover)
            .child(body)
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("cancel-pw-prompt")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.close_native_dialog(
                                    NativeDialogKind::PasswordPrompt,
                                    Some(window),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("submit-pw-prompt")
                            .primary()
                            .small()
                            .label(if submitting { busy_label } else { submit_label })
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.submit_password_prompt(window, cx);
                            })),
                    ),
            );

        card.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConnectSshAuthMode, ConnectionFormValues, ExternalPathKind,
        build_connection_config_from_values, classify_external_path, collect_all_folder_prefixes,
        next_duplicate_folder_name, validate_new_folder_name,
    };
    use crate::workspace::{ConnectFormEngine, OpenGripWorkspace};
    use opengrip_core::{
        AuthType, ConnectionTarget, EngineKind, EnvironmentTag, OracleConnectionType, SshAuth,
        SslMode,
    };
    use std::path::{Path, PathBuf};
    use std::prelude::v1::test;
    use std::time::{Duration, Instant};
    use uuid::Uuid;

    fn base_form(engine: ConnectFormEngine, target_str: &str) -> ConnectionFormValues {
        ConnectionFormValues {
            name: String::new(),
            folder: None,
            target_str: target_str.to_string(),
            engine,
            ssl: SslMode::Prefer,
            ssl_root_cert: String::new(),
            auth_type: AuthType::UserAndPassword,
            url_only: false,
            oracle_conn_type: OracleConnectionType::ServiceName,
            oracle_tns_admin: String::new(),
            oracle_service: String::new(),
            oracle_user: String::new(),
            password: String::new(),
            editing_id: None,
            read_only: false,
            environment: EnvironmentTag::Development,
            use_aws_iam: false,
            aws_region: String::new(),
            use_ssh: false,
            ssh_host: String::new(),
            ssh_user: String::new(),
            ssh_auth_mode: ConnectSshAuthMode::KeyFile,
            ssh_key: String::new(),
            ssh_passphrase: String::new(),
            ssh_password: String::new(),
        }
    }

    #[test]
    fn build_connection_config_covers_all_12_engines() {
        let cases: &[(ConnectFormEngine, &str, EngineKind)] = &[
            (
                ConnectFormEngine::Postgres,
                "postgres://alice@localhost:5432/mydb",
                EngineKind::Postgres,
            ),
            (
                ConnectFormEngine::MySql,
                "mysql://root@127.0.0.1:3306/shop",
                EngineKind::MySql,
            ),
            (
                ConnectFormEngine::Oracle,
                "oracle://system@db.local:1521/ORCL",
                EngineKind::Oracle,
            ),
            (
                ConnectFormEngine::MsSql,
                "mssql://sa@localhost:1433/master",
                EngineKind::MsSql,
            ),
            (
                ConnectFormEngine::Snowflake,
                "snowflake://user@org-acct/ANALYTICS/PUBLIC",
                EngineKind::Snowflake,
            ),
            (
                ConnectFormEngine::BigQuery,
                "bigquery://my-gcp-project/my_dataset",
                EngineKind::BigQuery,
            ),
            (
                ConnectFormEngine::ClickHouse,
                "http://default@localhost:8123/default",
                EngineKind::ClickHouse,
            ),
            (
                ConnectFormEngine::LibSql,
                "libsql://mydb-org.turso.io",
                EngineKind::LibSql,
            ),
            (
                ConnectFormEngine::Redis,
                "redis://localhost:6379/0",
                EngineKind::Redis,
            ),
            (
                ConnectFormEngine::MongoDb,
                "mongodb://localhost:27017/admin",
                EngineKind::MongoDb,
            ),
            (
                ConnectFormEngine::DuckDb,
                "/tmp/analytics.duckdb",
                EngineKind::DuckDb,
            ),
            (
                ConnectFormEngine::Sqlite,
                "/tmp/sample.sqlite",
                EngineKind::Sqlite,
            ),
        ];

        for &(engine, uri, expected_kind) in cases {
            let mut values = base_form(engine, uri);
            values.password = "s3cr3t".to_string();
            let cfg = build_connection_config_from_values(values)
                .unwrap_or_else(|e| panic!("engine {engine:?} failed: {e}"));
            assert_eq!(cfg.engine(), expected_kind);
            // Empty name defaults to engine label
            assert_eq!(cfg.name, engine.label());
        }

        // DuckDB allows empty target or :memory: for in-memory database
        let mem_empty =
            build_connection_config_from_values(base_form(ConnectFormEngine::DuckDb, ""))
                .expect("empty DuckDB target should create in-memory config");
        assert!(matches!(
            mem_empty.target,
            ConnectionTarget::DuckDb {
                in_memory: true,
                ..
            }
        ));
        let mem_explicit =
            build_connection_config_from_values(base_form(ConnectFormEngine::DuckDb, ":memory:"))
                .expect(":memory: DuckDB target should create in-memory config");
        assert!(matches!(
            mem_explicit.target,
            ConnectionTarget::DuckDb {
                in_memory: true,
                ..
            }
        ));
    }

    #[test]
    fn build_connection_config_applies_ssl_iam_ssh_and_preserves_edit_metadata() {
        let existing_id = Uuid::new_v4();
        let mut values = base_form(
            ConnectFormEngine::Postgres,
            "postgres://admin@prod.db:5432/app",
        );
        values.name = "  Prod Primary  ".to_string();
        values.folder = Some("Cloud/AWS".to_string());
        values.ssl = SslMode::VerifyFull;
        values.ssl_root_cert = " /certs/global-bundle.pem ".to_string();
        values.editing_id = Some(existing_id);
        values.read_only = true;
        values.environment = EnvironmentTag::Production;
        values.use_aws_iam = true;
        values.aws_region = " eu-west-1 ".to_string();
        values.use_ssh = true;
        values.ssh_host = "bastion.example.com:2222".to_string();
        values.ssh_user = "ops".to_string();
        values.ssh_auth_mode = ConnectSshAuthMode::KeyFile;
        values.ssh_key = "/keys/id_ed25519".to_string();

        let cfg = build_connection_config_from_values(values).expect("valid config");
        assert_eq!(cfg.id, existing_id);
        assert_eq!(cfg.name, "Prod Primary");
        assert_eq!(cfg.folder.as_deref(), Some("Cloud/AWS"));
        assert!(cfg.read_only);
        assert_eq!(cfg.environment, EnvironmentTag::Production);
        assert_eq!(
            cfg.enterprise_auth.aws_iam_region.as_deref(),
            Some("eu-west-1")
        );
        assert!(matches!(
            cfg.target,
            ConnectionTarget::Postgres {
                ssl_mode: SslMode::VerifyFull,
                ssl_root_cert: Some(ref p),
                ..
            } if p == Path::new("/certs/global-bundle.pem")
        ));
        let ssh = cfg.ssh_tunnel.expect("ssh tunnel configured");
        assert_eq!(ssh.host, "bastion.example.com");
        assert_eq!(ssh.port, 2222);
        assert_eq!(ssh.username, "ops");
        assert!(matches!(ssh.auth, SshAuth::KeyFile { .. }));

        // Default SSH port 22 + agent auth on MySQL
        let mut mysql_vals = base_form(ConnectFormEngine::MySql, "mysql://u@host:3306/db");
        mysql_vals.ssl = SslMode::Disable;
        mysql_vals.use_ssh = true;
        mysql_vals.ssh_host = "bastion.internal".to_string();
        mysql_vals.ssh_user = "ubuntu".to_string();
        mysql_vals.ssh_auth_mode = ConnectSshAuthMode::Agent;
        let mysql_cfg = build_connection_config_from_values(mysql_vals).expect("valid mysql");
        assert!(matches!(
            mysql_cfg.target,
            ConnectionTarget::MySql {
                ssl_mode: SslMode::Disable,
                ..
            }
        ));
        let ssh2 = mysql_cfg.ssh_tunnel.expect("ssh tunnel");
        assert_eq!(ssh2.port, 22);
        assert!(matches!(ssh2.auth, SshAuth::Agent));

        // Oracle SID, TNS, and URL Only connection types
        let mut ora_sid = base_form(ConnectFormEngine::Oracle, "oracle://sys@db:1521/XE");
        ora_sid.oracle_conn_type = OracleConnectionType::Sid;
        let sid_cfg = build_connection_config_from_values(ora_sid).unwrap();
        assert!(matches!(
            sid_cfg.target,
            ConnectionTarget::Oracle {
                connection_type: OracleConnectionType::Sid,
                ..
            }
        ));

        let mut ora_tns = base_form(ConnectFormEngine::Oracle, "");
        ora_tns.oracle_conn_type = OracleConnectionType::Tns;
        ora_tns.oracle_service = "ERP_PROD".to_string();
        ora_tns.oracle_tns_admin = "/etc/oracle/tnsnames.ora".to_string();
        ora_tns.oracle_user = "scott".to_string();
        let tns_cfg = build_connection_config_from_values(ora_tns).unwrap();
        assert!(matches!(
            tns_cfg.target,
            ConnectionTarget::Oracle {
                connection_type: OracleConnectionType::Tns,
                ref service,
                ref tns_admin,
                ..
            } if service == "ERP_PROD" && tns_admin.as_deref() == Some(Path::new("/etc/oracle/tnsnames.ora"))
        ));

        let mut ora_url = base_form(
            ConnectFormEngine::Oracle,
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=h)(PORT=1521))(CONNECT_DATA=(SID=ORCL)))",
        );
        ora_url.oracle_conn_type = OracleConnectionType::UrlOnly;
        let url_cfg = build_connection_config_from_values(ora_url).unwrap();
        assert!(url_cfg.enterprise_auth.url_only);
        assert!(matches!(
            url_cfg.target,
            ConnectionTarget::Oracle {
                connection_type: OracleConnectionType::UrlOnly,
                ..
            }
        ));

        // Postgres pgpass & NoAuth auth modes clear stored password cleanly
        let mut pg_pass = base_form(ConnectFormEngine::Postgres, "postgres://alice@db:5432/app");
        pg_pass.auth_type = AuthType::PgPass;
        pg_pass.password = "ignored".to_string();
        let pg_pass_cfg = build_connection_config_from_values(pg_pass).unwrap();
        assert_eq!(pg_pass_cfg.effective_auth_type(), AuthType::PgPass);
        assert_eq!(pg_pass_cfg.db_password(), None);

        let mut pg_noauth = base_form(ConnectFormEngine::Postgres, "postgres://alice@db:5432/app");
        pg_noauth.auth_type = AuthType::NoAuth;
        pg_noauth.password = "ignored".to_string();
        let pg_noauth_cfg = build_connection_config_from_values(pg_noauth).unwrap();
        assert_eq!(pg_noauth_cfg.effective_auth_type(), AuthType::NoAuth);
        assert_eq!(pg_noauth_cfg.db_password(), None);
    }

    #[test]
    fn build_connection_config_validates_errors() {
        // Missing target for non-DuckDB engine
        let err =
            build_connection_config_from_values(base_form(ConnectFormEngine::Postgres, "   "))
                .unwrap_err();
        assert!(err.contains("URI"));

        // SSH enabled without host/user
        let mut missing_ssh = base_form(
            ConnectFormEngine::Postgres,
            "postgres://u@localhost:5432/db",
        );
        missing_ssh.use_ssh = true;
        assert!(
            build_connection_config_from_values(missing_ssh)
                .unwrap_err()
                .contains("host and username")
        );

        // SSH invalid port
        let mut bad_port = base_form(
            ConnectFormEngine::Postgres,
            "postgres://u@localhost:5432/db",
        );
        bad_port.use_ssh = true;
        bad_port.ssh_host = "bastion:notaport".to_string();
        bad_port.ssh_user = "ops".to_string();
        bad_port.ssh_auth_mode = ConnectSshAuthMode::Agent;
        assert!(
            build_connection_config_from_values(bad_port)
                .unwrap_err()
                .contains("Invalid SSH port")
        );

        // SSH missing key path when not using agent
        let mut no_key = base_form(ConnectFormEngine::Oracle, "oracle://u@localhost:1521/ORCL");
        no_key.use_ssh = true;
        no_key.ssh_host = "bastion".to_string();
        no_key.ssh_user = "ops".to_string();
        no_key.ssh_auth_mode = ConnectSshAuthMode::KeyFile;
        no_key.ssh_key = "  ".to_string();
        assert!(
            build_connection_config_from_values(no_key)
                .unwrap_err()
                .contains("SSH key path")
        );
    }

    #[test]
    fn folder_helpers_expand_prefixes_validate_and_deduplicate_copy_names() {
        let prefixes = collect_all_folder_prefixes(["Cloud/AWS/Prod", "Cloud / GCP", "  /  "]);
        assert_eq!(
            prefixes,
            vec!["Cloud", "Cloud/AWS", "Cloud/AWS/Prod", "Cloud/GCP"]
        );

        assert_eq!(
            validate_new_folder_name("  Analytics  ", None),
            Ok("Analytics".to_string())
        );
        assert_eq!(
            validate_new_folder_name("EU", Some("Prod")),
            Ok("Prod/EU".to_string())
        );
        assert!(validate_new_folder_name("   ", None).is_err());
        assert!(validate_new_folder_name("bad/name", None).is_err());
        assert!(validate_new_folder_name("bad\\name", None).is_err());

        let existing = vec![
            "Prod".to_string(),
            "Prod (Copy)".to_string(),
            "Prod (Copy 2)".to_string(),
            "Archive/Prod (Copy)".to_string(),
        ];
        assert_eq!(
            next_duplicate_folder_name("Prod", None, &existing),
            Some("Prod (Copy 3)".to_string())
        );
        assert_eq!(
            next_duplicate_folder_name("Cloud/Prod", Some("Archive"), &existing),
            Some("Archive/Prod (Copy 2)".to_string())
        );
        assert_eq!(
            next_duplicate_folder_name("Staging", None, &existing),
            Some("Staging (Copy)".to_string())
        );
        assert_eq!(next_duplicate_folder_name(" / ", None, &existing), None);
    }

    #[test]
    fn classify_external_path_recognizes_all_supported_extensions() {
        assert_eq!(
            classify_external_path(Path::new("/tmp/query.SQL")),
            ExternalPathKind::Sql
        );
        for p in ["a.sqlite", "b.sqlite3", "c.db", "d.DB3"] {
            assert_eq!(
                classify_external_path(Path::new(p)),
                ExternalPathKind::Sqlite
            );
        }
        for p in ["a.duckdb", "b.DDB"] {
            assert_eq!(
                classify_external_path(Path::new(p)),
                ExternalPathKind::DuckDb
            );
        }
        assert_eq!(
            classify_external_path(Path::new("events.parquet")),
            ExternalPathKind::Parquet
        );
        assert_eq!(
            classify_external_path(Path::new("data.csv")),
            ExternalPathKind::Csv
        );
        assert_eq!(
            classify_external_path(Path::new("data.tsv")),
            ExternalPathKind::Csv
        );
        for p in ["a.json", "b.jsonl", "c.ndjson"] {
            assert_eq!(classify_external_path(Path::new(p)), ExternalPathKind::Json);
        }
        assert_eq!(
            classify_external_path(Path::new("readme.md")),
            ExternalPathKind::Unknown
        );
        assert_eq!(
            classify_external_path(Path::new("no_extension")),
            ExternalPathKind::Unknown
        );
    }

    #[test]
    fn format_elapsed_secs_formats_none_and_past_instants() {
        assert_eq!(OpenGripWorkspace::format_elapsed_secs(None), "0.0s");
        let now_str = OpenGripWorkspace::format_elapsed_secs(Some(Instant::now()));
        assert!(now_str.ends_with('s'));
        if let Some(past) = Instant::now().checked_sub(Duration::from_millis(1250)) {
            let formatted = OpenGripWorkspace::format_elapsed_secs(Some(past));
            assert!(formatted.ends_with('s'));
            let secs: f32 = formatted.trim_end_matches('s').parse().unwrap();
            assert!(secs >= 1.2);
        }
    }

    #[test]
    fn build_connection_config_supports_ssh_password_and_key_passphrase() {
        let mut pw_form = base_form(
            ConnectFormEngine::Postgres,
            "postgres://alice@db.internal:5432/app",
        );
        pw_form.use_ssh = true;
        pw_form.ssh_host = "bastion.internal:2222".to_string();
        pw_form.ssh_user = "ops".to_string();
        pw_form.ssh_auth_mode = ConnectSshAuthMode::Password;
        pw_form.ssh_password = "ssh-secret".to_string();
        let cfg = build_connection_config_from_values(pw_form).expect("ssh password config");
        let ssh = cfg.ssh_tunnel.expect("ssh tunnel present");
        assert_eq!(ssh.port, 2222);
        assert_eq!(ssh.auth, SshAuth::Password("ssh-secret".to_string()));

        let mut key_form = base_form(
            ConnectFormEngine::Postgres,
            "postgres://alice@db.internal:5432/app",
        );
        key_form.use_ssh = true;
        key_form.ssh_host = "bastion.internal".to_string();
        key_form.ssh_user = "ops".to_string();
        key_form.ssh_auth_mode = ConnectSshAuthMode::KeyFile;
        key_form.ssh_key = "/tmp/id_ed25519".to_string();
        key_form.ssh_passphrase = "pass".to_string();
        let cfg = build_connection_config_from_values(key_form).expect("ssh key passphrase config");
        let ssh = cfg.ssh_tunnel.expect("ssh tunnel present");
        assert_eq!(ssh.port, 22);
        assert_eq!(
            ssh.auth,
            SshAuth::KeyFile {
                path: PathBuf::from("/tmp/id_ed25519"),
                passphrase: "pass".to_string(),
            }
        );
    }
}
