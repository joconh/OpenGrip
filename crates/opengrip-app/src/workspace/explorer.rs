use super::*;
use crate::virtual_rows::VirtualRows;

/// Height of a collapsed table row; virtualization relies on every such row having it.
const TREE_ROW_HEIGHT: f32 = 24.;

/// Unified key used in `expanded_tables` to track whether a connection folder is collapsed.
pub(super) fn conn_folder_collapsed_key(full_path: &str) -> String {
    format!("conn-folder-collapsed:{full_path}")
}

/// Build the nested connection folder tree from persisted empty folders and connections.
pub(super) fn build_conn_folder_tree<'a>(
    connection_folders: &[String],
    connections: impl IntoIterator<Item = (usize, bool, Option<&'a str>)>,
    show_demo_connection: bool,
) -> ConnFolderNode {
    let mut root_folder = ConnFolderNode::default();
    for fpath in connection_folders {
        if let Some(norm) = normalize_folder_path(Some(fpath.as_str())) {
            let mut cursor = &mut root_folder;
            for seg in norm.split('/') {
                cursor = cursor.subfolders.entry(seg.to_string()).or_default();
            }
        }
    }
    for (idx, is_demo, folder) in connections {
        if is_demo && !show_demo_connection {
            continue;
        }
        if let Some(norm) = normalize_folder_path(folder) {
            let mut cursor = &mut root_folder;
            for seg in norm.split('/') {
                cursor = cursor.subfolders.entry(seg.to_string()).or_default();
            }
            cursor.connection_indices.push(idx);
        } else {
            root_folder.connection_indices.push(idx);
        }
    }
    root_folder
}

/// Consecutive run of collapsed table rows (virtualized) or an expanded table row.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TableVirtualRun {
    Collapsed(Vec<usize>),
    Expanded { list_idx: usize, table_ix: usize },
}

/// Partition table list items into virtualized collapsed runs and directly rendered expanded tables.
pub(super) fn split_table_virtual_runs(
    tables: &[(usize, &TableInfo)],
    expanded_tables: &HashSet<String>,
) -> Vec<TableVirtualRun> {
    let mut runs = Vec::new();
    let mut collapsed: Vec<usize> = Vec::new();
    for (list_idx, &(table_ix, table)) in tables.iter().enumerate() {
        let node_key = format!("tbl:{}", table.qualified_name());
        if !expanded_tables.contains(&node_key) {
            collapsed.push(table_ix);
            continue;
        }
        if !collapsed.is_empty() {
            runs.push(TableVirtualRun::Collapsed(std::mem::take(&mut collapsed)));
        }
        runs.push(TableVirtualRun::Expanded { list_idx, table_ix });
    }
    if !collapsed.is_empty() {
        runs.push(TableVirtualRun::Collapsed(collapsed));
    }
    runs
}

/// Pure table lookup helper for single-table SELECT statements across loaded schemas.
pub(super) fn resolve_table_for_select_in_schemas(
    schemas: &[SchemaInfo],
    sql: &str,
    engine: EngineKind,
) -> Option<TableInfo> {
    let (schema_opt, table_name) = extract_single_select_table(sql, engine)?;
    schemas
        .iter()
        .flat_map(|s| s.tables.iter())
        .find(|t| {
            t.kind == opengrip_core::TableKind::Table
                && t.name.eq_ignore_ascii_case(&table_name)
                && match &schema_opt {
                    Some(sc) => t.schema.eq_ignore_ascii_case(sc),
                    None => true,
                }
        })
        .cloned()
}

pub(super) struct ExplorerNavContext<'a> {
    pub(super) connection_ids: &'a [Uuid],
    pub(super) active_connection_id: Uuid,
    pub(super) expanded_tables: &'a HashSet<String>,
    pub(super) schemas: &'a [SchemaInfo],
    pub(super) databases: &'a [String],
    pub(super) active_database: Option<&'a str>,
    pub(super) hidden_schemas: Option<&'a HashSet<String>>,
    pub(super) schema_visibility_configured: bool,
    pub(super) hidden_databases: Option<&'a HashSet<String>>,
}

fn is_schema_hidden_for(
    schema_name: &str,
    schema_visibility_configured: bool,
    hidden_schemas: Option<&HashSet<String>>,
) -> bool {
    let key = schema_name.to_ascii_lowercase();
    if schema_visibility_configured {
        hidden_schemas.is_some_and(|h| h.contains(&key))
    } else {
        OpenGripWorkspace::is_system_schema_name(schema_name)
    }
}

fn explorer_view_matches_filter(view: &TableInfo, filter: &str) -> bool {
    filter.is_empty()
        || view.name.to_ascii_lowercase().contains(filter)
        || view
            .columns
            .iter()
            .any(|c| c.name.to_ascii_lowercase().contains(filter))
}

fn conn_matches_explorer_filter(conn_name: &str, is_active: bool, filter: &str) -> bool {
    filter.is_empty() || is_active || conn_name.to_ascii_lowercase().contains(filter)
}

fn folder_matches_explorer_filter(
    node: &ConnFolderNode,
    folder_name: &str,
    conn_names: &[&str],
    active_conn_idx: Option<usize>,
    filter: &str,
) -> bool {
    if filter.is_empty() || folder_name.to_ascii_lowercase().contains(filter) {
        return true;
    }
    if node.connection_indices.iter().any(|&idx| {
        let name = conn_names.get(idx).copied().unwrap_or("");
        conn_matches_explorer_filter(name, Some(idx) == active_conn_idx, filter)
    }) {
        return true;
    }
    node.subfolders.iter().any(|(sub_name, child)| {
        folder_matches_explorer_filter(child, sub_name, conn_names, active_conn_idx, filter)
    })
}

fn is_database_hidden_for(db_name: &str, hidden_databases: Option<&HashSet<String>>) -> bool {
    let key = db_name.to_ascii_lowercase();
    hidden_databases.is_some_and(|h| h.contains(&key))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn collect_explorer_items_for_folder(
    ctx: &ExplorerNavContext<'_>,
    node: &ConnFolderNode,
    parent_path: &str,
    parent_key: Option<&str>,
    filtering: bool,
    schema_filter: &str,
    out: &mut Vec<(String, Option<String>, bool, bool, ExplorerNavAction)>,
) {
    for (folder_name, child_node) in &node.subfolders {
        let full_path = if parent_path.is_empty() {
            folder_name.clone()
        } else {
            format!("{parent_path}/{folder_name}")
        };
        let collapsed_key = conn_folder_collapsed_key(&full_path);
        let is_expanded = filtering || !ctx.expanded_tables.contains(&collapsed_key);
        let key = format!("conn-folder:{full_path}");
        out.push((
            key.clone(),
            parent_key.map(str::to_string),
            true,
            is_expanded,
            ExplorerNavAction::Folder(collapsed_key),
        ));
        if is_expanded {
            collect_explorer_items_for_folder(
                ctx,
                child_node,
                &full_path,
                Some(&key),
                filtering,
                schema_filter,
                out,
            );
        }
    }

    for &conn_idx in &node.connection_indices {
        let id = ctx.connection_ids[conn_idx];
        let is_active = id == ctx.active_connection_id;
        let collapsed_key = format!("conn-collapsed:{id}");
        let is_expanded = is_active && (filtering || !ctx.expanded_tables.contains(&collapsed_key));
        let conn_key = format!("conn:{id}");
        out.push((
            conn_key.clone(),
            parent_key.map(str::to_string),
            true,
            is_expanded,
            ExplorerNavAction::Connection(id, collapsed_key),
        ));

        if is_expanded && is_active {
            let collect_schemas = |schema_parent: &str,
                                   out: &mut Vec<(
                String,
                Option<String>,
                bool,
                bool,
                ExplorerNavAction,
            )>| {
                for schema in ctx.schemas.iter().filter(|s| {
                    !is_schema_hidden_for(
                        &s.name,
                        ctx.schema_visibility_configured,
                        ctx.hidden_schemas,
                    )
                }) {
                    let tables: Vec<&TableInfo> = schema
                        .tables
                        .iter()
                        .filter(|t| t.kind == TableKind::Table)
                        .filter(|t| {
                            !filtering
                                || t.name.to_ascii_lowercase().contains(schema_filter)
                                || t.columns
                                    .iter()
                                    .any(|c| c.name.to_ascii_lowercase().contains(schema_filter))
                        })
                        .collect();
                    let views: Vec<&TableInfo> = schema
                        .tables
                        .iter()
                        .filter(|t| t.kind != TableKind::Table)
                        .filter(|t| !filtering || explorer_view_matches_filter(t, schema_filter))
                        .collect();
                    let routines: Vec<_> = schema
                        .routines
                        .iter()
                        .filter(|r| {
                            !filtering || r.name.to_ascii_lowercase().contains(schema_filter)
                        })
                        .collect();
                    let sequences: Vec<_> = schema
                        .sequences
                        .iter()
                        .filter(|s| {
                            !filtering || s.name.to_ascii_lowercase().contains(schema_filter)
                        })
                        .collect();
                    if filtering
                        && tables.is_empty()
                        && views.is_empty()
                        && routines.is_empty()
                        && sequences.is_empty()
                        && !schema.name.to_ascii_lowercase().contains(schema_filter)
                    {
                        continue;
                    }
                    let schema_key = format!("schema:{}", schema.name);
                    let schema_expanded = filtering || ctx.expanded_tables.contains(&schema_key);
                    out.push((
                        schema_key.clone(),
                        Some(schema_parent.to_string()),
                        true,
                        schema_expanded,
                        ExplorerNavAction::ToggleKey(schema_key.clone()),
                    ));
                    if !schema_expanded {
                        continue;
                    }

                    let push_table_group = |folder_key: String,
                                            list: &[&TableInfo],
                                            out: &mut Vec<(
                        String,
                        Option<String>,
                        bool,
                        bool,
                        ExplorerNavAction,
                    )>| {
                        let f_exp = filtering || ctx.expanded_tables.contains(&folder_key);
                        out.push((
                            folder_key.clone(),
                            Some(schema_key.clone()),
                            true,
                            f_exp,
                            ExplorerNavAction::ToggleKey(folder_key.clone()),
                        ));
                        if !f_exp {
                            return;
                        }
                        for tbl in list {
                            let qname = tbl.qualified_name();
                            let tbl_key = format!("tbl:{qname}");
                            let tbl_exp = ctx.expanded_tables.contains(&tbl_key);
                            out.push((
                                tbl_key.clone(),
                                Some(folder_key.clone()),
                                true,
                                tbl_exp,
                                ExplorerNavAction::Table((*tbl).clone()),
                            ));
                            if tbl_exp {
                                let cols_key = format!("tbl:{qname}:cols");
                                let cols_exp = ctx.expanded_tables.contains(&cols_key);
                                out.push((
                                    cols_key.clone(),
                                    Some(tbl_key.clone()),
                                    true,
                                    cols_exp,
                                    ExplorerNavAction::ToggleKey(cols_key),
                                ));
                                let has_keys = tbl.columns.iter().any(|c| c.is_primary_key)
                                    || !tbl.foreign_keys.is_empty();
                                if has_keys {
                                    let keys_key = format!("tbl:{qname}:keys");
                                    let keys_exp = ctx.expanded_tables.contains(&keys_key);
                                    out.push((
                                        keys_key.clone(),
                                        Some(tbl_key.clone()),
                                        true,
                                        keys_exp,
                                        ExplorerNavAction::ToggleKey(keys_key),
                                    ));
                                }
                                if !tbl.indexes.is_empty() {
                                    let idx_key = format!("tbl:{qname}:idx");
                                    let idx_exp = ctx.expanded_tables.contains(&idx_key);
                                    out.push((
                                        idx_key.clone(),
                                        Some(tbl_key.clone()),
                                        true,
                                        idx_exp,
                                        ExplorerNavAction::ToggleKey(idx_key),
                                    ));
                                }
                                if !tbl.triggers.is_empty() {
                                    let trg_key = format!("tbl:{qname}:trg");
                                    let trg_exp = ctx.expanded_tables.contains(&trg_key);
                                    out.push((
                                        trg_key.clone(),
                                        Some(tbl_key.clone()),
                                        true,
                                        trg_exp,
                                        ExplorerNavAction::ToggleKey(trg_key),
                                    ));
                                }
                            }
                        }
                    };

                    let tables_folder_key = format!("folder:{}:tables", schema.name);
                    push_table_group(tables_folder_key, &tables, out);
                    if !views.is_empty() {
                        let views_folder_key = format!("folder:{}:views", schema.name);
                        push_table_group(views_folder_key, &views, out);
                    }
                    if !routines.is_empty() {
                        let r_key = format!("folder:{}:routines", schema.name);
                        let r_exp = filtering || ctx.expanded_tables.contains(&r_key);
                        out.push((
                            r_key.clone(),
                            Some(schema_key.clone()),
                            true,
                            r_exp,
                            ExplorerNavAction::ToggleKey(r_key),
                        ));
                    }
                    if !sequences.is_empty() {
                        let s_key = format!("folder:{}:sequences", schema.name);
                        let s_exp = filtering || ctx.expanded_tables.contains(&s_key);
                        out.push((
                            s_key.clone(),
                            Some(schema_key.clone()),
                            true,
                            s_exp,
                            ExplorerNavAction::ToggleKey(s_key),
                        ));
                    }
                }
            };

            if !ctx.databases.is_empty() {
                for db_name in ctx.databases {
                    if is_database_hidden_for(db_name, ctx.hidden_databases) {
                        continue;
                    }
                    let is_active_db = ctx.active_database.is_some_and(|cur| cur == db_name);
                    if filtering
                        && !is_active_db
                        && !db_name.to_ascii_lowercase().contains(schema_filter)
                    {
                        continue;
                    }
                    let db_key = format!("db:{db_name}");
                    let db_expanded =
                        is_active_db && (filtering || ctx.expanded_tables.contains(&db_key));
                    out.push((
                        db_key.clone(),
                        Some(conn_key.clone()),
                        true,
                        db_expanded,
                        ExplorerNavAction::Database(db_name.clone(), is_active_db),
                    ));
                    if db_expanded {
                        collect_schemas(&db_key, out);
                    }
                }
            } else {
                collect_schemas(&conn_key, out);
            }
        }
    }
}

impl OpenGripWorkspace {
    pub(super) fn resolve_table_for_select(
        &self,
        sql: &str,
        engine: EngineKind,
    ) -> Option<TableInfo> {
        resolve_table_for_select_in_schemas(&self.schemas, sql, engine)
    }

    pub(super) fn refresh_schema(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            self.connect_and_refresh_active_connection(cx);
            return;
        };
        let target_id = self.active_connection_id;
        self.is_loading_schema = true;
        cx.notify();
        let rx = runtime::spawn_db(async move {
            let schemas_res = driver.load_schema().await;
            let databases = driver.list_databases().await.unwrap_or_default();
            let current_db = driver.current_database();
            (schemas_res, databases, current_db)
        });

        cx.spawn(async move |this, cx| {
            let Ok((outcome, databases, current_db)) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    if ws.active_connection_id == target_id {
                        ws.is_loading_schema = false;
                        cx.notify();
                    }
                });
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if ws.active_connection_id != target_id {
                    return;
                }
                ws.is_loading_schema = false;
                ws.databases = databases.clone();
                ws.active_database = current_db.clone();
                if let Some(ref db_name) = ws.active_database {
                    ws.expanded_tables.insert(format!("db:{db_name}"));
                }
                match outcome {
                    Ok(schemas) => {
                        ws.schemas = schemas.clone();
                        // Keep current active_schema if it still exists; otherwise pick "public" or first schema.
                        let still_valid = ws.active_schema.as_ref().is_some_and(|cur| {
                            ws.schemas.iter().any(|s| s.name.eq_ignore_ascii_case(cur))
                        });
                        if !still_valid {
                            ws.active_schema = ws
                                .schemas
                                .iter()
                                .find(|s| s.name.eq_ignore_ascii_case("public"))
                                .or_else(|| ws.schemas.first())
                                .map(|s| s.name.clone());
                        }
                        // Persist databases & schemas in memory + SQLite disk cache until Refresh or Reconnect.
                        if let Some(entry) =
                            ws.connections.iter_mut().find(|c| c.config.id == target_id)
                        {
                            entry.cached_databases = databases;
                            entry.cached_active_database = current_db.clone();
                            let db_key = current_db.clone().unwrap_or_default();
                            entry.schema_cache_mut(&ws.store).insert(db_key, schemas);
                            entry.cached_active_schema = ws.active_schema.clone();
                        }
                        ws.persist_connection_metadata_cache(target_id);
                        // Auto-expand the active (or first) schema and its Tables folder so tables show immediately.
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
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error = Some(format!("Schema load failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn switch_active_database(&mut self, database: String, cx: &mut Context<Self>) {
        self.active_popover = None;
        if self
            .active_database
            .as_deref()
            .is_some_and(|cur| cur == database)
        {
            self.expanded_tables.insert(format!("db:{database}"));
            cx.notify();
            return;
        }
        let target_id = self.active_connection_id;
        let db_name = database.clone();
        let cached_schemas = self
            .connection_by_id(target_id)
            .and_then(|e| e.schema_cache(&self.store).get(&db_name).cloned());
        let cached_dbs = self
            .connection_by_id(target_id)
            .map(|e| e.cached_databases.clone())
            .unwrap_or_default();

        let Some(driver) = self.active_driver() else {
            // Connection is offline: switch purely from cache if available;
            // otherwise auto-connect and load schemas for this uncached database.
            if let Some(schemas) = cached_schemas {
                self.active_database = Some(db_name.clone());
                self.schemas = schemas;
                self.schema_revision = self.schema_revision.wrapping_add(1);
                self.selected_table = None;
                self.expanded_tables.clear();
                self.expanded_tables.insert(format!("db:{db_name}"));
                self.active_schema = self
                    .schemas
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case("public"))
                    .or_else(|| self.schemas.first())
                    .map(|s| s.name.clone());
                if let Some(entry) = self
                    .connections
                    .iter_mut()
                    .find(|c| c.config.id == target_id)
                {
                    entry.cached_active_database = Some(db_name.clone());
                    entry.cached_active_schema = self.active_schema.clone();
                }
                self.persist_connection_metadata_cache(target_id);
                if let Some(ref focus_schema) = self.active_schema {
                    self.expanded_tables
                        .insert(format!("schema:{focus_schema}"));
                    self.expanded_tables
                        .insert(format!("folder:{focus_schema}:tables"));
                }
                self.sync_shared_schemas();
                self.refresh_active_connection_tab_diagnostics(cx);
                self.record_audit_log(
                    SqlAuditCategory::Connection,
                    format!("USE DATABASE {db_name} (offline — cached)"),
                    0,
                    None,
                    None,
                );
                self.status_notice = Some(format!("Active database: {db_name} (offline — cached)"));
                cx.notify();
                return;
            }

            self.ensure_connection_hydrated(target_id);
            let Some(entry) = self.connection_by_id(target_id).cloned() else {
                return;
            };
            let cfg = entry.config.clone();
            let conn_name = cfg.name.clone();
            let db_for_log = db_name.clone();
            self.is_connecting = true;
            self.connecting_connection_id = Some(target_id);
            self.is_switching_database = true;
            self.switching_database_name = Some(db_name.clone());
            self.status_notice = Some(format!(
                "Connecting to {conn_name} & loading '{db_name}'..."
            ));

            let (rx, abort) = runtime::spawn_db_abortable(async move {
                let driver = opengrip_drivers::connect(&cfg).await?;
                driver.test_connection().await?;
                driver.switch_database(&db_name).await?;
                let schemas = driver.load_schema().await?;
                let databases = if cached_dbs.is_empty() {
                    driver.list_databases().await.unwrap_or_default()
                } else {
                    cached_dbs
                };
                let current_db = driver.current_database().or(Some(db_name));
                Ok::<_, opengrip_core::DbError>((driver, schemas, databases, current_db))
            });
            let op_gen = self.start_conn_op(
                format!("CONNECT {conn_name} & USE DATABASE {db_for_log}"),
                abort,
                cx,
            );
            cx.notify();

            cx.spawn(async move |this, cx| {
                let Ok(outcome) = rx.await else {
                    let _ = this.update(cx, |ws, cx| {
                        let _ = ws.finish_conn_op(op_gen);
                        cx.notify();
                    });
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    let Some(elapsed_ms) = ws.finish_conn_op(op_gen) else {
                        return;
                    };
                    match outcome {
                        Ok((driver, schemas, databases, current_db)) => {
                            if let Some(entry) =
                                ws.connections.iter_mut().find(|c| c.config.id == target_id)
                            {
                                entry.driver = Some(driver);
                                entry.in_transaction = false;
                                entry.uncommitted_changes = 0;
                                entry.cached_databases = databases.clone();
                                entry.cached_active_database = current_db.clone();
                                let db_key = current_db.clone().unwrap_or_default();
                                entry
                                    .schema_cache_mut(&ws.store)
                                    .insert(db_key, schemas.clone());
                            }
                            let resolved_db =
                                current_db.as_deref().unwrap_or(&database).to_string();
                            ws.record_audit_log(
                                SqlAuditCategory::Connection,
                                format!("CONNECT {conn_name} & USE DATABASE {resolved_db}"),
                                elapsed_ms,
                                None,
                                None,
                            );
                            if ws.active_connection_id == target_id {
                                ws.databases = databases;
                                ws.active_database = current_db.clone();
                                ws.schemas = schemas;
                                ws.selected_table = None;
                                ws.expanded_tables.clear();
                                if let Some(ref db) = current_db {
                                    ws.expanded_tables.insert(format!("db:{db}"));
                                }
                                ws.active_schema = ws
                                    .schemas
                                    .iter()
                                    .find(|s| s.name.eq_ignore_ascii_case("public"))
                                    .or_else(|| ws.schemas.first())
                                    .map(|s| s.name.clone());
                                if let Some(entry) =
                                    ws.connections.iter_mut().find(|c| c.config.id == target_id)
                                {
                                    entry.cached_active_schema = ws.active_schema.clone();
                                }
                                if let Some(ref focus_schema) = ws.active_schema {
                                    ws.expanded_tables.insert(format!("schema:{focus_schema}"));
                                    ws.expanded_tables
                                        .insert(format!("folder:{focus_schema}:tables"));
                                }
                                ws.sync_shared_schemas();
                                ws.refresh_active_connection_tab_diagnostics(cx);
                                ws.status_notice = Some(format!(
                                    "Connected & switched to {}",
                                    current_db.as_deref().unwrap_or(&database)
                                ));
                            }
                            ws.persist_connection_metadata_cache(target_id);
                        }
                        Err(err) => {
                            ws.record_audit_log(
                                SqlAuditCategory::Connection,
                                format!("CONNECT {conn_name} & USE DATABASE {database}"),
                                elapsed_ms,
                                None,
                                Some(err.to_string()),
                            );
                            ws.active_tab_mut().last_error =
                                Some(format!("Failed to connect & switch to '{database}': {err}"));
                            ws.status_notice = Some(format!("Connection failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        };
        let db_for_log = db_name.clone();
        let mut rolled_back_tabs = 0usize;
        for tab in &mut self.tabs {
            if tab.connection_id == self.active_connection_id
                && let Some(sess) = tab.session_driver.take()
            {
                tab.session_connection_id = None;
                if tab.in_transaction {
                    tab.in_transaction = false;
                    tab.uncommitted_changes = 0;
                    rolled_back_tabs += 1;
                    runtime::spawn_db(async move {
                        let _ = sess.rollback_transaction().await;
                    });
                }
            }
        }
        self.is_switching_database = true;
        self.switching_database_name = Some(db_name.clone());
        self.status_notice = Some(if rolled_back_tabs > 0 {
            format!(
                "Rolled back open tx in {rolled_back_tabs} tab(s); switching database to '{db_name}'..."
            )
        } else {
            format!("Switching database to '{db_name}'...")
        });

        let (rx, abort) = runtime::spawn_db_abortable(async move {
            driver.switch_database(&db_name).await?;
            let (schemas, from_cache) = match cached_schemas {
                Some(cached) => (cached, true),
                None => (driver.load_schema().await?, false),
            };
            let databases = if cached_dbs.is_empty() {
                driver.list_databases().await.unwrap_or_default()
            } else {
                cached_dbs
            };
            let current_db = driver.current_database().or(Some(db_name));
            Ok::<_, opengrip_core::DbError>((schemas, databases, current_db, from_cache))
        });
        let op_gen = self.start_conn_op(format!("USE DATABASE {db_for_log}"), abort, cx);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    let _ = ws.finish_conn_op(op_gen);
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                let Some(elapsed_ms) = ws.finish_conn_op(op_gen) else {
                    return;
                };
                if ws.active_connection_id != target_id {
                    return;
                }
                match outcome {
                    Ok((schemas, databases, current_db, from_cache)) => {
                        ws.databases = databases.clone();
                        ws.active_database = current_db.clone();
                        ws.schemas = schemas.clone();
                        ws.selected_table = None;
                        ws.expanded_tables.clear();
                        if let Some(ref db) = current_db {
                            ws.expanded_tables.insert(format!("db:{db}"));
                        }
                        ws.active_schema = ws
                            .schemas
                            .iter()
                            .find(|s| s.name.eq_ignore_ascii_case("public"))
                            .or_else(|| ws.schemas.first())
                            .map(|s| s.name.clone());
                        if let Some(entry) =
                            ws.connections.iter_mut().find(|c| c.config.id == target_id)
                        {
                            entry.in_transaction = false;
                            entry.uncommitted_changes = 0;
                            entry.cached_databases = databases;
                            entry.cached_active_database = current_db.clone();
                            let db_key = current_db.clone().unwrap_or_default();
                            entry.schema_cache_mut(&ws.store).insert(db_key, schemas);
                            entry.cached_active_schema = ws.active_schema.clone();
                        }
                        ws.persist_connection_metadata_cache(target_id);
                        if let Some(ref focus_schema) = ws.active_schema {
                            ws.expanded_tables.insert(format!("schema:{focus_schema}"));
                            ws.expanded_tables
                                .insert(format!("folder:{focus_schema}:tables"));
                        }
                        ws.sync_shared_schemas();
                        ws.refresh_active_connection_tab_diagnostics(cx);
                        let resolved_db = current_db.as_deref().unwrap_or(&database);
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!(
                                "USE DATABASE {resolved_db}{}",
                                if from_cache { " (cached)" } else { "" }
                            ),
                            elapsed_ms,
                            None,
                            None,
                        );
                        ws.status_notice = Some(format!(
                            "Active database: {resolved_db}{}",
                            if from_cache { " (cached)" } else { "" }
                        ));
                    }
                    Err(err) => {
                        ws.record_audit_log(
                            SqlAuditCategory::Connection,
                            format!("USE DATABASE {database}"),
                            elapsed_ms,
                            None,
                            Some(err.to_string()),
                        );
                        ws.active_tab_mut().last_error =
                            Some(format!("Failed to switch to database '{database}': {err}"));
                        ws.status_notice = Some(format!("Database switch failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn is_system_schema_name(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "pg_catalog" | "information_schema" | "mysql" | "performance_schema" | "sys" | "system"
        ) || lower.starts_with("pg_toast")
            || lower.starts_with("pg_temp")
    }

    pub(super) fn is_schema_hidden(&self, conn_id: Uuid, schema_name: &str) -> bool {
        let key = schema_name.to_ascii_lowercase();
        if self.schema_visibility_configured.contains(&conn_id) {
            self.hidden_schemas_by_conn
                .get(&conn_id)
                .is_some_and(|h| h.contains(&key))
        } else {
            // Never auto-hide the connected Oracle user's own default schema (e.g. SYSTEM).
            if let Some(entry) = self.connection_by_id(conn_id)
                && entry.config.engine() == EngineKind::Oracle
                && entry
                    .config
                    .credential_username()
                    .is_some_and(|u| u.eq_ignore_ascii_case(schema_name))
            {
                return false;
            }
            Self::is_system_schema_name(schema_name)
        }
    }

    pub(super) fn is_database_hidden(&self, conn_id: Uuid, db_name: &str) -> bool {
        let key = db_name.to_ascii_lowercase();
        self.hidden_databases_by_conn
            .get(&conn_id)
            .is_some_and(|h| h.contains(&key))
    }

    pub(super) fn persist_visibility_preferences(&self) {
        let hidden_schemas_map: HashMap<String, Vec<String>> = self
            .hidden_schemas_by_conn
            .iter()
            .map(|(id, set)| {
                let mut v: Vec<String> = set.iter().cloned().collect();
                v.sort();
                (id.to_string(), v)
            })
            .collect();
        if let Ok(json) = serde_json::to_string(&hidden_schemas_map) {
            let _ = self.store.set_setting(HIDDEN_SCHEMAS_KEY, &json);
        }
        let configured: Vec<String> = self
            .schema_visibility_configured
            .iter()
            .map(Uuid::to_string)
            .collect();
        if let Ok(json) = serde_json::to_string(&configured) {
            let _ = self.store.set_setting(SCHEMA_VIS_CONFIGURED_KEY, &json);
        }
        let hidden_dbs_map: HashMap<String, Vec<String>> = self
            .hidden_databases_by_conn
            .iter()
            .map(|(id, set)| {
                let mut v: Vec<String> = set.iter().cloned().collect();
                v.sort();
                (id.to_string(), v)
            })
            .collect();
        if let Ok(json) = serde_json::to_string(&hidden_dbs_map) {
            let _ = self.store.set_setting(HIDDEN_DATABASES_KEY, &json);
        }
    }

    pub(super) fn schemas_for_connection(&self, conn_id: Uuid) -> Vec<SchemaInfo> {
        if self.active_connection_id == conn_id && !self.schemas.is_empty() {
            return self.schemas.clone();
        }
        let Some(entry) = self.connection_by_id(conn_id) else {
            return Vec::new();
        };
        let key = entry.cached_active_database.clone().unwrap_or_default();
        let cache = entry.schema_cache(&self.store);
        cache
            .get(&key)
            .or_else(|| cache.get(""))
            .or_else(|| cache.values().next())
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn databases_for_connection(&self, conn_id: Uuid) -> Vec<String> {
        if self.active_connection_id == conn_id && !self.databases.is_empty() {
            return self.databases.clone();
        }
        self.connection_by_id(conn_id)
            .map(|e| e.cached_databases.clone())
            .unwrap_or_default()
    }

    pub(super) fn ensure_schema_visibility_initialized(&mut self, conn_id: Uuid) {
        if self.schema_visibility_configured.contains(&conn_id) {
            return;
        }
        let schemas = self.schemas_for_connection(conn_id);
        let entry = self.hidden_schemas_by_conn.entry(conn_id).or_default();
        for s in &schemas {
            if Self::is_system_schema_name(&s.name) {
                entry.insert(s.name.to_ascii_lowercase());
            }
        }
        self.schema_visibility_configured.insert(conn_id);
    }

    pub(super) fn sync_shared_schemas(&self) {
        let conn_id = self.active_connection_id;
        let mut ordered: Vec<SchemaInfo> = self
            .schemas
            .iter()
            .filter(|s| !self.is_schema_hidden(conn_id, &s.name))
            .cloned()
            .collect();
        if let Some(ref active) = self.active_schema
            && let Some(pos) = ordered
                .iter()
                .position(|s| s.name.eq_ignore_ascii_case(active))
            && pos > 0
        {
            let chosen = ordered.remove(pos);
            ordered.insert(0, chosen);
        }
        if let Ok(mut guard) = self.shared_schemas.write() {
            *guard = ordered;
        }
        if let Ok(mut guard) = self.shared_active_schema.write() {
            let eff = self
                .tabs
                .get(self.active_tab_idx)
                .and_then(|t| t.bound_schema.clone())
                .or_else(|| self.active_schema.clone());
            *guard = eff;
        }
        if let Ok(mut guard) = self.shared_engine.write() {
            *guard = self
                .tabs
                .get(self.active_tab_idx)
                .and_then(|t| self.connection_by_id(t.connection_id))
                .map(|c| c.config.engine())
                .unwrap_or_else(|| self.active_engine());
        }
    }

    pub(super) fn toggle_schema_visibility(&mut self, schema_name: String, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        self.toggle_schema_visibility_for(conn_id, schema_name, cx);
    }

    pub(super) fn toggle_schema_visibility_for(
        &mut self,
        conn_id: Uuid,
        schema_name: String,
        cx: &mut Context<Self>,
    ) {
        self.ensure_schema_visibility_initialized(conn_id);
        let entry = self.hidden_schemas_by_conn.entry(conn_id).or_default();
        let key = schema_name.to_ascii_lowercase();
        if !entry.remove(&key) {
            entry.insert(key);
        }
        self.persist_visibility_preferences();
        if self.active_connection_id == conn_id {
            self.sync_shared_schemas();
        }
        cx.notify();
    }

    pub(super) fn toggle_database_visibility_for(
        &mut self,
        conn_id: Uuid,
        db_name: String,
        cx: &mut Context<Self>,
    ) {
        let entry = self.hidden_databases_by_conn.entry(conn_id).or_default();
        let key = db_name.to_ascii_lowercase();
        if !entry.remove(&key) {
            entry.insert(key);
        }
        self.persist_visibility_preferences();
        cx.notify();
    }

    pub(super) fn set_all_schemas_visibility(
        &mut self,
        conn_id: Uuid,
        visible: bool,
        include_system: bool,
        cx: &mut Context<Self>,
    ) {
        let schemas = self.schemas_for_connection(conn_id);
        self.schema_visibility_configured.insert(conn_id);
        let hidden = self.hidden_schemas_by_conn.entry(conn_id).or_default();
        hidden.clear();
        for s in &schemas {
            let is_sys = Self::is_system_schema_name(&s.name);
            let should_show = if visible {
                include_system || !is_sys
            } else {
                false
            };
            if !should_show {
                hidden.insert(s.name.to_ascii_lowercase());
            }
        }
        self.persist_visibility_preferences();
        if self.active_connection_id == conn_id {
            self.sync_shared_schemas();
        }
        cx.notify();
    }

    pub(super) fn set_all_databases_visibility(
        &mut self,
        conn_id: Uuid,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let dbs = self.databases_for_connection(conn_id);
        let hidden = self.hidden_databases_by_conn.entry(conn_id).or_default();
        hidden.clear();
        if !visible {
            for db in &dbs {
                hidden.insert(db.to_ascii_lowercase());
            }
        }
        self.persist_visibility_preferences();
        cx.notify();
    }

    pub(super) fn open_manage_databases_modal(
        &mut self,
        conn_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.manage_target_conn_id = Some(conn_id);
        self.manage_filter_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.modal_stack.push(NativeDialogKind::ManageDatabases);
        cx.notify();
    }

    pub(super) fn open_manage_schemas_modal(
        &mut self,
        conn_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.manage_target_conn_id = Some(conn_id);
        self.manage_filter_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.modal_stack.push(NativeDialogKind::ManageSchemas);
        cx.notify();
    }

    pub(super) fn select_active_schema(&mut self, schema: Option<String>, cx: &mut Context<Self>) {
        self.active_popover = None;
        self.active_schema = schema.clone();
        self.sync_shared_schemas();

        if let Some(ref name) = schema {
            self.expanded_tables.insert(format!("schema:{name}"));
            self.expanded_tables.insert(format!("folder:{name}:tables"));
        } else {
            for s in &self.schemas {
                self.expanded_tables.insert(format!("schema:{}", s.name));
                self.expanded_tables
                    .insert(format!("folder:{}:tables", s.name));
            }
        }

        self.refresh_active_connection_tab_diagnostics(cx);

        if let Some(schema_name) = schema {
            if let Some(driver) = self.active_driver() {
                let target_conn = self.active_connection_id;
                let schema_for_db = schema_name.clone();
                let started = std::time::Instant::now();
                let rx =
                    runtime::spawn_db(
                        async move { driver.set_active_schema(&schema_for_db).await },
                    );
                self.status_notice = Some(format!("Switching active schema to {schema_name}..."));
                cx.spawn(async move |this, cx| {
                    let Ok(res) = rx.await else {
                        return;
                    };
                    let elapsed_ms = started.elapsed().as_millis() as u64;
                    let _ = this.update(cx, |ws, cx| {
                        if ws.active_connection_id != target_conn {
                            return;
                        }
                        match res {
                            Ok(()) => {
                                ws.record_audit_log(
                                    SqlAuditCategory::Connection,
                                    format!("SET SCHEMA {schema_name}"),
                                    elapsed_ms,
                                    None,
                                    None,
                                );
                                ws.status_notice = Some(format!(
                                    "Active schema set to '{schema_name}' (session + autocomplete)"
                                ));
                            }
                            Err(err) => {
                                ws.record_audit_log(
                                    SqlAuditCategory::Connection,
                                    format!("SET SCHEMA {schema_name}"),
                                    elapsed_ms,
                                    None,
                                    Some(err.to_string()),
                                );
                                ws.status_notice = Some(format!(
                                    "Schema focus set to '{schema_name}' (session switch note: {err})"
                                ));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            } else {
                self.record_audit_log(
                    SqlAuditCategory::Connection,
                    format!("SET SCHEMA {schema_name} (offline)"),
                    0,
                    None,
                    None,
                );
                self.status_notice = Some(format!("Schema focus set to '{schema_name}'"));
            }
        } else {
            self.record_audit_log(
                SqlAuditCategory::Connection,
                "SET SCHEMA ALL".to_string(),
                0,
                None,
                None,
            );
            self.status_notice = Some("Showing all schemas in explorer".to_string());
        }
        cx.notify();
    }

    pub(super) fn preview_table(
        &mut self,
        table: &TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preview_table_with_filter(table, None, window, cx);
    }

    /// Run `SELECT * FROM <table>` directly into a Result tab in the bottom Results pane
    /// without disturbing the user's current SQL console text.
    pub(super) fn quick_select_table_into_result(
        &mut self,
        table: &TableInfo,
        cx: &mut Context<Self>,
    ) {
        let engine = self.active_engine();
        let sql = match engine {
            EngineKind::MongoDb => format!("db.{}.find({{}});", table.name),
            _ => {
                let qname = qualified_table(&table.schema, &table.name, engine);
                format!("SELECT * FROM {qname};")
            }
        };
        self.selected_table = Some(table.qualified_name());
        self.execute_statements_in_active_tab(vec![sql], cx);
    }

    pub(super) fn preview_table_with_filter(
        &mut self,
        table: &TableInfo,
        where_filter: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.active_engine();
        let page_size = self.max_rows.max(1);
        let sql = build_table_query(
            &table.schema,
            &table.name,
            engine,
            where_filter.as_deref(),
            None,
            page_size.saturating_add(1),
            0,
        );
        let title = table.qualified_name();
        self.selected_table = Some(title.clone());

        if let Some(existing_idx) = self.tabs.iter().position(|t| {
            t.kind == TabKind::TableViewer
                && t.title == title
                && t.connection_id == self.active_connection_id
        }) {
            self.active_tab_idx = existing_idx;
            self.active_tab_mut().table_info = Some(table.clone());
            self.active_tab_mut().page_size = page_size;
            self.active_tab_mut().page_index = 0;
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(sql.clone(), window, cx);
            });
        } else {
            let engine = self.active_engine();
            let mut tab = QueryTab::new(
                title,
                TabKind::TableViewer,
                self.active_connection_id,
                engine,
                sql.clone(),
                None,
                Some(table.clone()),
                self.sql_lsp.clone(),
                window,
                cx,
            );
            tab.page_size = page_size;
            let tab_id = tab.id;
            let conn_id = self.active_connection_id;
            self.tabs.push(tab);
            let new_idx = self.tabs.len() - 1;
            self.active_tab_idx = new_idx;
            self.active_tab_by_conn.insert(conn_id, tab_id);
            self.subscribe_tab_events(new_idx, window, cx);
        }

        let filter_text = where_filter.unwrap_or_default();
        self.active_tab().filter_where_input.update(cx, |inp, cx| {
            inp.set_value(filter_text, window, cx);
        });

        self.execute_statements_in_active_tab(vec![sql], cx);
    }

    pub(super) fn export_table_from_explorer(
        &mut self,
        table: TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_loaded = self.active_tab().kind == TabKind::TableViewer
            && self
                .active_tab()
                .table_info
                .as_ref()
                .is_some_and(|t| t.schema == table.schema && t.name == table.name)
            && !self.active_tab().is_running
            && self.active_tab().active_result().is_some();
        if already_loaded {
            self.open_export_modal_all_rows(window, cx);
            return;
        }
        self.preview_table(&table, window, cx);
        self.pending_open_export_tab = Some(self.active_tab().id);
        cx.notify();
    }

    pub(super) fn render_connection_context_menu(
        &self,
        conn_id: Uuid,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let clamped_bulk = clamp_popover_origin(pos, px(235.), px(280.), viewport);
        let clamped_single = clamp_popover_origin(pos, px(225.), px(340.), viewport);
        let Some(entry) = self.connection_by_id(conn_id) else {
            return div().id("conn-ctx-empty");
        };
        let is_bulk_selection = self.selected_connection_ids.len() > 1
            && self.selected_connection_ids.contains(&conn_id);
        if is_bulk_selection {
            let bulk_ids: Vec<Uuid> = self
                .visible_non_demo_connection_ids()
                .into_iter()
                .filter(|id| self.selected_connection_ids.contains(id))
                .collect();
            let bulk_count = bulk_ids.len();
            let folders = self.all_connection_folders();
            let mut bulk_menu = v_flex()
                .id("conn-ctx-card")
                .absolute()
                .left(clamped_bulk.x)
                .top(clamped_bulk.y)
                .w(px(235.))
                .py_1()
                .rounded_md()
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{bulk_count} connections selected")),
                )
                .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
                .child({
                    let ids_root = bulk_ids.clone();
                    h_flex()
                        .id("ctx-bulk-move-root")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.move_connections_to_folder(&ids_root, None, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("📁 Move to Root"),
                        )
                });
            for (fidx, folder) in folders.into_iter().enumerate() {
                let ids_f = bulk_ids.clone();
                let target_f = folder.clone();
                bulk_menu = bulk_menu.child(
                    h_flex()
                        .id(SharedString::from(format!("ctx-bulk-move-f-{fidx}")))
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.move_connections_to_folder(&ids_f, Some(target_f.clone()), cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(format!("📁 Move to {folder}")),
                        ),
                );
            }
            let ids_del = bulk_ids.clone();
            bulk_menu = bulk_menu
                .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
                .child(
                    h_flex()
                        .id("ctx-bulk-delete")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.close_all_modals();
                            ws.confirm_delete_connections = ids_del.clone();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(format!("✕ Delete {bulk_count} Connections…")),
                        ),
                );

            return div()
                .id("conn-ctx-backdrop")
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
                .child(bulk_menu);
        }

        let is_connected = entry.driver.is_some();
        let is_demo = entry.is_demo;
        let conn_name = entry.config.name.clone();

        let mut menu = v_flex()
            .id("conn-ctx-card")
            .absolute()
            .left(clamped_single.x)
            .top(clamped_single.y)
            .w(px(210.))
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .truncate()
                    .child(conn_name),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));

        if is_connected {
            menu = menu
                .child(
                    h_flex()
                        .id("ctx-refresh-schema")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.refresh_connection_metadata(conn_id, window, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⟳ Refresh"),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(self.shortcut(ShortcutId::RefreshSchema)),
                        ),
                )
                .child(
                    h_flex()
                        .id("ctx-reconnect")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.reconnect_connection(conn_id, window, cx);
                        }))
                        .child(div().text_xs().text_color(cx.theme().foreground).child(
                            if is_demo {
                                "↻ Reset Demo DB"
                            } else {
                                "↻ Reconnect"
                            },
                        )),
                )
                .child(
                    h_flex()
                        .id("ctx-disconnect")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.disconnect_connection(conn_id, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⏏ Disconnect"),
                        ),
                )
                .when(!is_demo && entry.config.supports_password_change(), |m| {
                    m.child(
                        h_flex()
                            .id("ctx-change-password")
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_change_active_password_prompt(conn_id, window, cx);
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child("🔑 Change Password..."),
                            ),
                    )
                });
        } else {
            menu = menu
                .child(
                    h_flex()
                        .id("ctx-connect")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.connect_existing_entry(conn_id, window, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⚡ Connect"),
                        ),
                )
                .child(
                    h_flex()
                        .id("ctx-refresh-schema-offline")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.refresh_connection_metadata(conn_id, window, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⟳ Refresh"),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(self.shortcut(ShortcutId::RefreshSchema)),
                        ),
                );
        }

        menu = menu
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("ctx-manage-databases")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_manage_databases_modal(conn_id, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Manage Databases..."),
                    ),
            )
            .child(
                h_flex()
                    .id("ctx-manage-schemas")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_manage_schemas_modal(conn_id, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Manage Schemas..."),
                    ),
            );

        if !is_demo {
            let entry_cfg_for_dup = entry.config.clone();
            menu = menu
                .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
                .child(
                    h_flex()
                        .id("ctx-edit")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_edit_connection_modal(conn_id, window, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("✎ Edit Connection..."),
                        ),
                )
                .child(
                    h_flex()
                        .id("ctx-duplicate")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_new_connection_from_template(
                                entry_cfg_for_dup.clone(),
                                true,
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⧉ Duplicate Connection..."),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(self.shortcut(ShortcutId::Duplicate)),
                        ),
                )
                .child(
                    h_flex()
                        .id("ctx-copy-conn")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.copy_connection_template(conn_id, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⎘ Copy Connection"),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(self.shortcut(ShortcutId::Copy)),
                        ),
                );
        }

        if self.copied_connection_template.is_some() {
            menu = menu.child(
                h_flex()
                    .id("ctx-paste-conn")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.paste_connection_template(window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📋 Paste as New Connection..."),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(self.shortcut(ShortcutId::Paste)),
                    ),
            );
        }

        if !is_demo {
            menu = menu
                .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
                .child(
                    h_flex()
                        .id("ctx-delete")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.close_all_modals();
                            ws.confirm_delete_connections = vec![conn_id];
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child("✕ Delete Connection"),
                        ),
                );
        }

        div()
            .id("conn-ctx-backdrop")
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

    pub(super) fn render_snippets_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self
            .snippets
            .search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let active_engine_tag = self.active_engine().short_tag().to_ascii_lowercase();
        let filtered: Vec<SavedSnippet> = self
            .snippets
            .items
            .iter()
            .filter(|s| {
                if let Some(ref ef) = self.snippets.engine_filter
                    && s.engine
                        .as_deref()
                        .is_some_and(|e| !e.eq_ignore_ascii_case(ef))
                {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                s.title.to_ascii_lowercase().contains(&query)
                    || s.tags.to_ascii_lowercase().contains(&query)
                    || s.sql.to_ascii_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let mut list = v_flex().w_full().gap_1();
        if filtered.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_3()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "No saved snippets match. Click + to save the active query or selection.",
                    ),
            );
        } else {
            for snip in filtered {
                let id = snip.id;
                let sql_ins = snip.sql.clone();
                let sql_tab = snip.sql.clone();
                let tab_title = format!("{}.sql", snip.title.replace(' ', "_").to_lowercase());
                let preview = snip.sql.lines().next().unwrap_or("").trim().to_string();
                list = list.child(
                    v_flex()
                        .id(SharedString::from(format!("snip-{id}")))
                        .w_full()
                        .px_2()
                        .py_1p5()
                        .gap_0p5()
                        .rounded_md()
                        .bg(cx.theme().background.opacity(0.4))
                        .border_1()
                        .border_color(cx.theme().sidebar_border)
                        .hover(|s| s.border_color(cx.theme().primary))
                        .cursor_pointer()
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.insert_snippet_text(sql_ins.clone(), window, cx);
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(snip.title.clone()),
                                )
                                .child(
                                    h_flex()
                                        .gap_0p5()
                                        .items_center()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "snip-open-{id}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("↗")
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                cx.stop_propagation();
                                                ws.open_sql_in_new_tab(
                                                    &tab_title,
                                                    sql_tab.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "snip-del-{id}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("×")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                cx.stop_propagation();
                                                let _ = ws.store.delete_snippet(id);
                                                ws.snippets.items.retain(|s| s.id != id);
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                        .when(!snip.tags.trim().is_empty(), |v| {
                            v.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().info)
                                    .truncate()
                                    .child(snip.tags.clone()),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .truncate()
                                .child(preview),
                        ),
                );
            }
        }

        let eng_filter_active = self.snippets.engine_filter.is_some();
        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .h(px(32.))
                    .px_2p5()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().sidebar_border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child("Snippets"),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("snip-filter-eng")
                                    .xsmall()
                                    .with_variant(if eng_filter_active {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Ghost
                                    })
                                    .label(if eng_filter_active {
                                        active_engine_tag.clone()
                                    } else {
                                        "All".to_string()
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        if ws.snippets.engine_filter.is_some() {
                                            ws.snippets.engine_filter = None;
                                        } else {
                                            ws.snippets.engine_filter =
                                                Some(ws.active_engine().short_tag().to_string());
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                jb_icon_btn(
                                    "snip-toggle-save",
                                    UiIcon::Plus,
                                    13.,
                                    self.snippets.show_save_form,
                                    None,
                                    "Save Active Selection / SQL as Snippet",
                                    None,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        ws.snippets.show_save_form = !ws.snippets.show_save_form;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .p_2()
                    .child(Input::new(&self.snippets.search_input).small()),
            )
            .when(self.snippets.show_save_form, |v| {
                v.child(
                    v_flex()
                        .w_full()
                        .px_2()
                        .pb_2()
                        .gap_1p5()
                        .border_b_1()
                        .border_color(cx.theme().sidebar_border)
                        .child(Input::new(&self.snippets.title_input).small())
                        .child(Input::new(&self.snippets.tags_input).small())
                        .child(
                            h_flex()
                                .w_full()
                                .justify_end()
                                .gap_1()
                                .child(
                                    Button::new("snip-save-cancel")
                                        .ghost()
                                        .xsmall()
                                        .label("Cancel")
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.snippets.show_save_form = false;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("snip-save-confirm")
                                        .primary()
                                        .xsmall()
                                        .label("Save Snippet")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.save_active_selection_as_snippet(window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("snippets-scroll")
                    .flex_1()
                    .w_full()
                    .px_2()
                    .pb_2()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);

        if self.left_tool_window == LeftToolWindow::Snippets {
            return self.render_snippets_sidebar(cx).into_any_element();
        }
        if self.left_tool_window == LeftToolWindow::Files {
            let mut scripts_list = v_flex().w_full().gap_0p5();
            if self.saved_scripts.is_empty() {
                scripts_list = scripts_list.child(
                    v_flex()
                        .w_full()
                        .px_2()
                        .py_3()
                        .gap_1p5()
                        .items_start()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "No .sql files in folder. Press {} to save a script.",
                                    self.shortcut(ShortcutId::SaveScript)
                                )),
                        )
                        .child(
                            Button::new("files-empty-choose-dir")
                                .ghost()
                                .xsmall()
                                .label("Choose Folder…")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.choose_scripts_folder(window, cx);
                                })),
                        ),
                );
            } else {
                for script in &self.saved_scripts {
                    let path = script.path.clone();
                    let path_ctx = script.path.clone();
                    let is_open = self.active_tab().file_path.as_ref() == Some(&path);
                    scripts_list = scripts_list.child(
                        h_flex()
                            .id(SharedString::from(format!("script-{}", script.name)))
                            .w_full()
                            .h(px(24.))
                            .px_2()
                            .rounded_md()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .when(is_open, |el| el.bg(cx.theme().sidebar_accent))
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.open_script_tab(path.clone(), window, cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                    ws.active_popover = Some(ActivePopover::ScriptContext {
                                        path: path_ctx.clone(),
                                        is_scratch: false,
                                        pos: ev.position,
                                    });
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(render_ui_icon(UiIcon::SqlFile, 13., cx.theme().info))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(script.name.clone()),
                            ),
                    );
                }
            }

            return v_flex()
                .size_full()
                .bg(cx.theme().sidebar)
                .border_r_1()
                .border_color(cx.theme().sidebar_border)
                .overflow_hidden()
                .child(
                    h_flex()
                        .w_full()
                        .h(px(32.))
                        .px_2p5()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(cx.theme().sidebar_border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child("Files"),
                        )
                        .child(
                            h_flex()
                                .gap_0p5()
                                .items_center()
                                .child(
                                    jb_icon_btn(
                                        "files-new-tab",
                                        UiIcon::Plus,
                                        13.,
                                        false,
                                        None,
                                        "New SQL Console",
                                        Some(self.shortcut(ShortcutId::NewTab)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.new_console_tab(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "choose-scripts-dir",
                                        UiIcon::Files,
                                        13.,
                                        false,
                                        None,
                                        "Choose Scripts Folder",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.choose_scripts_folder(window, cx);
                                        },
                                    )),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .text_size(px(10.))
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(self.scripts_dir.display().to_string()),
                )
                .child(
                    v_flex()
                        .id("scripts-scroll")
                        .flex_1()
                        .w_full()
                        .px_1p5()
                        .pb_2()
                        .overflow_y_scroll()
                        .child(scripts_list)
                        .child(
                            h_flex()
                                .w_full()
                                .pt_3()
                                .pb_1()
                                .px_0p5()
                                .items_center()
                                .justify_between()
                                .border_t_1()
                                .border_color(cx.theme().sidebar_border)
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().muted_foreground)
                                        .child("SCRATCHES"),
                                )
                                .child(
                                    jb_icon_btn(
                                        "files-new-scratch",
                                        UiIcon::Plus,
                                        12.,
                                        false,
                                        None,
                                        "New Scratch File",
                                        Some(self.shortcut(ShortcutId::NewScratchFile)),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.open_new_scratch_picker(window, cx);
                                        },
                                    )),
                                ),
                        )
                        .child({
                            let mut scratch_list = v_flex().w_full().gap_0p5();
                            if self.saved_scratches.is_empty() {
                                scratch_list = scratch_list.child(
                                    v_flex()
                                        .w_full()
                                        .px_2()
                                        .py_2()
                                        .gap_1p5()
                                        .items_start()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!(
                                                    "No scratch files yet. Press {} to create one.",
                                                    self.shortcut(ShortcutId::NewScratchFile)
                                                )),
                                        )
                                        .child(
                                            Button::new("scratch-empty-new")
                                                .ghost()
                                                .xsmall()
                                                .label("+ New Scratch")
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.open_new_scratch_picker(window, cx);
                                                })),
                                        ),
                                );
                            } else {
                                for scratch in &self.saved_scratches {
                                    let path = scratch.path.clone();
                                    let path_ctx = scratch.path.clone();
                                    let is_open =
                                        self.active_tab().file_path.as_ref() == Some(&path);
                                    let ext = path
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .unwrap_or("txt")
                                        .to_ascii_uppercase();
                                    scratch_list = scratch_list.child(
                                        h_flex()
                                            .id(SharedString::from(format!(
                                                "scratch-file-{}",
                                                scratch.name
                                            )))
                                            .w_full()
                                            .h(px(24.))
                                            .px_2()
                                            .rounded_md()
                                            .items_center()
                                            .justify_between()
                                            .gap_1p5()
                                            .cursor_pointer()
                                            .when(is_open, |el| el.bg(cx.theme().sidebar_accent))
                                            .hover(|s| s.bg(cx.theme().list_hover))
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.open_scratch_file_tab(path.clone(), window, cx);
                                            }))
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(
                                                    move |ws, ev: &MouseDownEvent, _, cx| {
                                                        ws.active_popover =
                                                            Some(ActivePopover::ScriptContext {
                                                                path: path_ctx.clone(),
                                                                is_scratch: true,
                                                                pos: ev.position,
                                                            });
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    },
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().foreground)
                                                    .truncate()
                                                    .child(scratch.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(9.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(ext),
                                            ),
                                    );
                                }
                            }
                            scratch_list
                        }),
                )
                .child(
                    v_flex()
                        .w_full()
                        .p_2()
                        .gap_1p5()
                        .border_t_1()
                        .border_color(cx.theme().sidebar_border)
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child(if self.git_repo_status.is_repo {
                                            format!(
                                                "Git · {} ({})",
                                                self.git_repo_status.branch,
                                                self.git_repo_status.files.len()
                                            )
                                        } else {
                                            "Git (not a repo)".to_string()
                                        }),
                                )
                                .child(
                                    Button::new("git-refresh-btn")
                                        .ghost()
                                        .xsmall()
                                        .label("↻")
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.refresh_git_panel_status(cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(self.git_repo_status.is_repo, |col| {
                            let branches = self.git_branches.clone();
                            let cur_branch = self.git_repo_status.branch.clone();
                            let mut changed = v_flex()
                                .id("git-changed-files-scroll")
                                .w_full()
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .gap_0p5();
                            for (fidx, f) in self.git_repo_status.files.iter().enumerate() {
                                let rel_path = f.path.clone();
                                let status_str = f.status.clone();
                                changed = changed.child(
                                    h_flex()
                                        .id(SharedString::from(format!("git-file-{fidx}")))
                                        .w_full()
                                        .px_1()
                                        .py_0p5()
                                        .rounded_sm()
                                        .gap_1p5()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .text_size(px(10.))
                                        .on_click(cx.listener(move |ws, _, _, cx| {
                                            ws.open_git_diff_for_file(rel_path.clone(), cx);
                                        }))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cx.theme().warning)
                                                .child(status_str),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_color(cx.theme().muted_foreground)
                                                .truncate()
                                                .child(f.path.clone()),
                                        ),
                                );
                            }
                            col.when(branches.len() > 1, |c| {
                                c.child(
                                    h_flex()
                                        .w_full()
                                        .gap_1()
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_size(px(9.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Branch:"),
                                        )
                                        .children(branches.into_iter().take(6).map(|b| {
                                            let is_cur = b == cur_branch;
                                            let b_target = b.clone();
                                            Button::new(SharedString::from(format!("git-br-{b}")))
                                                .xsmall()
                                                .when(is_cur, |btn| btn.primary())
                                                .when(!is_cur, |btn| btn.ghost())
                                                .label(b)
                                                .on_click(cx.listener(move |ws, _, _, cx| {
                                                    if b_target != ws.git_repo_status.branch {
                                                        match git_checkout_branch(
                                                            &ws.scripts_dir,
                                                            &b_target,
                                                        ) {
                                                            Ok(_) => {
                                                                ws.refresh_git_panel_status(cx);
                                                                ws.status_notice = Some(format!(
                                                                    "Switched Git branch to {b_target}"
                                                                ));
                                                            }
                                                            Err(e) => {
                                                                ws.status_notice = Some(format!(
                                                                    "Git checkout failed: {e}"
                                                                ));
                                                            }
                                                        }
                                                        cx.notify();
                                                    }
                                                }))
                                        })),
                                )
                            })
                            .child(changed)
                                .child(Input::new(&self.git_commit_input).small())
                                .child(
                                    Button::new("git-commit-all-btn")
                                        .secondary()
                                        .xsmall()
                                        .w_full()
                                        .label("Stage All & Commit")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            let msg = ws
                                                .git_commit_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            match git_stage_and_commit(&ws.scripts_dir, &msg) {
                                                Ok(_) => {
                                                    ws.git_commit_input.update(cx, |i, cx| {
                                                        i.set_value("", window, cx);
                                                    });
                                                    ws.refresh_git_panel_status(cx);
                                                    ws.status_notice =
                                                        Some("Committed SQL scripts".to_string());
                                                }
                                                Err(e) => {
                                                    ws.status_notice =
                                                        Some(format!("Git commit failed: {e}"));
                                                }
                                            }
                                            cx.notify();
                                        })),
                                )
                        }),
                )
                .into_any_element();
        }

        let schema_filter = self
            .schema_filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let mut schema_tree = v_flex().w_full().gap_0p5();
        if self.schemas.is_empty() {
            let is_offline = self.active_driver().is_none();
            let empty_msg = if is_offline {
                format!(
                    "Offline — right-click → Connect or press {} to refresh.",
                    self.shortcut(ShortcutId::RefreshSchema)
                )
            } else {
                "No database objects found.".to_string()
            };
            let active_id = self.active_connection_id;
            schema_tree = schema_tree.child(
                v_flex()
                    .w_full()
                    .px_2()
                    .py_2()
                    .gap_1p5()
                    .items_start()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(empty_msg),
                    )
                    .child(
                        Button::new("schema-empty-cta")
                            .secondary()
                            .xsmall()
                            .label(if is_offline { "Connect" } else { "Refresh" })
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                if is_offline {
                                    ws.switch_connection(active_id, window, cx);
                                } else {
                                    ws.refresh_schema(cx);
                                }
                            })),
                    ),
            );
        } else {
            // Show all visible (non-hidden) schemas in the explorer tree.
            let active_conn_id = self.active_connection_id;
            let visible_schemas: Vec<(usize, &SchemaInfo)> = self
                .schemas
                .iter()
                .enumerate()
                .filter(|(_, s)| !self.is_schema_hidden(active_conn_id, &s.name))
                .collect();

            for (schema_ix, schema) in visible_schemas {
                let schema_key = format!("schema:{}", schema.name);
                let filtering = !schema_filter.is_empty();
                let schema_expanded = filtering || self.expanded_tables.contains(&schema_key);
                let schema_key_toggle = schema_key.clone();

                let tables: Vec<(usize, &TableInfo)> = schema
                    .tables
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.kind == TableKind::Table)
                    .filter(|(_, t)| {
                        !filtering
                            || t.name.to_ascii_lowercase().contains(&schema_filter)
                            || t.columns
                                .iter()
                                .any(|c| c.name.to_ascii_lowercase().contains(&schema_filter))
                            || t.indexes
                                .iter()
                                .any(|ix| ix.name.to_ascii_lowercase().contains(&schema_filter))
                            || t.triggers
                                .iter()
                                .any(|tr| tr.name.to_ascii_lowercase().contains(&schema_filter))
                    })
                    .collect();
                let views: Vec<(usize, &TableInfo)> = schema
                    .tables
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.kind != TableKind::Table)
                    .filter(|(_, t)| !filtering || explorer_view_matches_filter(t, &schema_filter))
                    .collect();
                let routines: Vec<_> = schema
                    .routines
                    .iter()
                    .filter(|r| !filtering || r.name.to_ascii_lowercase().contains(&schema_filter))
                    .collect();
                let sequences: Vec<_> = schema
                    .sequences
                    .iter()
                    .filter(|s| !filtering || s.name.to_ascii_lowercase().contains(&schema_filter))
                    .collect();

                if filtering
                    && tables.is_empty()
                    && views.is_empty()
                    && routines.is_empty()
                    && sequences.is_empty()
                    && !schema.name.to_ascii_lowercase().contains(&schema_filter)
                {
                    continue;
                }

                let schema_sel =
                    self.selected_explorer_node.as_deref() == Some(schema_key.as_str());
                let schema_key_row = schema_key.clone();
                let schema_key_chev_sel = schema_key.clone();
                let schema_name_ctx = schema.name.clone();
                let schema_key_ctx = schema_key.clone();
                let mut schema_block = v_flex().w_full().gap_0p5().child(
                    h_flex()
                        .id(SharedString::from(format!("schema-hdr-{}", schema.name)))
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .when(schema_sel, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.sidebar_focus_handle.focus(window, cx);
                            ws.selected_explorer_node = Some(schema_key_row.clone());
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                ws.selected_explorer_node = Some(schema_key_ctx.clone());
                                ws.active_popover = Some(ActivePopover::SchemaNodeContext {
                                    kind: ExplorerNodeMenuKind::Schema,
                                    schema: schema_name_ctx.clone(),
                                    name: schema_name_ctx.clone(),
                                    table_name: None,
                                    pos: ev.position,
                                });
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "chev-schema-{}",
                                            schema.name
                                        )))
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.sidebar_focus_handle.focus(window, cx);
                                            ws.selected_explorer_node =
                                                Some(schema_key_chev_sel.clone());
                                            if !ws.expanded_tables.remove(&schema_key_toggle) {
                                                ws.expanded_tables
                                                    .insert(schema_key_toggle.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(render_tree_chevron(
                                            schema_expanded,
                                            cx.theme().muted_foreground,
                                        )),
                                )
                                .child(render_object_icon(
                                    SchemaObjectIcon::Schema,
                                    12.,
                                    cx.theme().info,
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(schema.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{} obj",
                                    tables.len() + views.len() + routines.len() + sequences.len()
                                )),
                        ),
                );

                if schema_expanded {
                    let mut folder_list = v_flex().w_full().pl_2().gap_0p5();

                    // 1. Tables / Collections / Keys folder (DataGrip-style per engine)
                    let active_engine = self.active_engine();
                    let primary_folder_label = match active_engine {
                        EngineKind::MongoDb => "Collections",
                        EngineKind::Redis => "Keys",
                        _ => "Tables",
                    };
                    let tables_folder_key = format!("folder:{}:tables", schema.name);
                    let tables_expanded =
                        filtering || self.expanded_tables.contains(&tables_folder_key);
                    let tables_key_toggle = tables_folder_key.clone();
                    let tables_sel =
                        self.selected_explorer_node.as_deref() == Some(tables_folder_key.as_str());
                    let tables_key_row = tables_folder_key.clone();
                    let tables_key_chev_sel = tables_folder_key.clone();
                    let mut tables_folder = v_flex().w_full().child(
                        h_flex()
                            .id(SharedString::from(format!("fld-tbl-{}", schema.name)))
                            .w_full()
                            .px_1p5()
                            .py_0p5()
                            .rounded_md()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .when(tables_sel, |el| el.bg(cx.theme().sidebar_accent))
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.sidebar_focus_handle.focus(window, cx);
                                ws.selected_explorer_node = Some(tables_key_row.clone());
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "chev-tbl-{}",
                                                schema.name
                                            )))
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                cx.stop_propagation();
                                                ws.sidebar_focus_handle.focus(window, cx);
                                                ws.selected_explorer_node =
                                                    Some(tables_key_chev_sel.clone());
                                                if !ws.expanded_tables.remove(&tables_key_toggle) {
                                                    ws.expanded_tables
                                                        .insert(tables_key_toggle.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(render_tree_chevron(
                                                tables_expanded,
                                                cx.theme().muted_foreground,
                                            )),
                                    )
                                    .child(render_object_icon(
                                        SchemaObjectIcon::Folder,
                                        11.,
                                        cx.theme().muted_foreground,
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().muted_foreground)
                                            .child(primary_folder_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{}", tables.len())),
                            ),
                    );
                    if tables_expanded {
                        tables_folder = tables_folder
                            .child(self.render_sidebar_table_list(schema_ix, &tables, cx));
                    }
                    folder_list = folder_list.child(tables_folder);

                    // 2. Views folder (if any views / materialized views)
                    if !views.is_empty() {
                        let views_folder_key = format!("folder:{}:views", schema.name);
                        let views_expanded =
                            filtering || self.expanded_tables.contains(&views_folder_key);
                        let views_key_toggle = views_folder_key.clone();
                        let views_sel = self.selected_explorer_node.as_deref()
                            == Some(views_folder_key.as_str());
                        let views_key_row = views_folder_key.clone();
                        let views_key_chev_sel = views_folder_key.clone();
                        let mut views_folder = v_flex().w_full().child(
                            h_flex()
                                .id(SharedString::from(format!("fld-view-{}", schema.name)))
                                .w_full()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .when(views_sel, |el| el.bg(cx.theme().sidebar_accent))
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.sidebar_focus_handle.focus(window, cx);
                                    ws.selected_explorer_node = Some(views_key_row.clone());
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "chev-view-{}",
                                                    schema.name
                                                )))
                                                .on_click(cx.listener(move |ws, _, window, cx| {
                                                    cx.stop_propagation();
                                                    ws.sidebar_focus_handle.focus(window, cx);
                                                    ws.selected_explorer_node =
                                                        Some(views_key_chev_sel.clone());
                                                    if !ws.expanded_tables.remove(&views_key_toggle)
                                                    {
                                                        ws.expanded_tables
                                                            .insert(views_key_toggle.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(render_tree_chevron(
                                                    views_expanded,
                                                    cx.theme().muted_foreground,
                                                )),
                                        )
                                        .child(render_object_icon(
                                            SchemaObjectIcon::View,
                                            11.,
                                            cx.theme().info,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Views"),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("{}", views.len())),
                                ),
                        );
                        if views_expanded {
                            views_folder = views_folder
                                .child(self.render_sidebar_table_list(schema_ix, &views, cx));
                        }
                        folder_list = folder_list.child(views_folder);
                    }

                    // 3. Functions & Procedures folder (clickable to inspect DDL)
                    if !routines.is_empty() {
                        let r_key = format!("folder:{}:routines", schema.name);
                        let r_expanded = filtering || self.expanded_tables.contains(&r_key);
                        let r_toggle = r_key.clone();
                        let r_sel = self.selected_explorer_node.as_deref() == Some(r_key.as_str());
                        let r_key_row = r_key.clone();
                        let r_key_chev_sel = r_key.clone();
                        let mut r_folder = v_flex().w_full().child(
                            h_flex()
                                .id(SharedString::from(format!("fld-rout-{}", schema.name)))
                                .w_full()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .when(r_sel, |el| el.bg(cx.theme().sidebar_accent))
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.sidebar_focus_handle.focus(window, cx);
                                    ws.selected_explorer_node = Some(r_key_row.clone());
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "chev-rout-{}",
                                                    schema.name
                                                )))
                                                .on_click(cx.listener(move |ws, _, window, cx| {
                                                    cx.stop_propagation();
                                                    ws.sidebar_focus_handle.focus(window, cx);
                                                    ws.selected_explorer_node =
                                                        Some(r_key_chev_sel.clone());
                                                    if !ws.expanded_tables.remove(&r_toggle) {
                                                        ws.expanded_tables.insert(r_toggle.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(render_tree_chevron(
                                                    r_expanded,
                                                    cx.theme().muted_foreground,
                                                )),
                                        )
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Routine,
                                            11.,
                                            cx.theme().info,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Routines"),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("{}", routines.len())),
                                ),
                        );
                        if r_expanded {
                            let mut list = v_flex().w_full().pl_4().pr_1().gap_0p5();
                            for r in routines {
                                let ret = r.return_type.clone().unwrap_or_default();
                                let r_schema = schema.name.clone();
                                let r_name = r.name.clone();
                                let r_kind = r.kind.clone();
                                list = list.child(
                                    h_flex()
                                        .id(SharedString::from(format!(
                                            "rout-{}-{}",
                                            schema.name, r.name
                                        )))
                                        .w_full()
                                        .px_1()
                                        .py_0p5()
                                        .rounded_sm()
                                        .justify_between()
                                        .items_center()
                                        .gap_1()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .on_click(cx.listener({
                                            let r_schema = r_schema.clone();
                                            let r_name = r_name.clone();
                                            let r_kind = r_kind.clone();
                                            move |ws, _, window, cx| {
                                                ws.open_object_ddl_modal(
                                                    r_schema.clone(),
                                                    r_name.clone(),
                                                    r_kind.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                                ws.active_popover =
                                                    Some(ActivePopover::SchemaNodeContext {
                                                        kind: ExplorerNodeMenuKind::Routine,
                                                        schema: r_schema.clone(),
                                                        name: r_name.clone(),
                                                        table_name: None,
                                                        pos: ev.position,
                                                    });
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1()
                                                .items_center()
                                                .overflow_hidden()
                                                .child(render_object_icon(
                                                    SchemaObjectIcon::Routine,
                                                    11.,
                                                    cx.theme().info,
                                                ))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().foreground)
                                                        .truncate()
                                                        .child(format!(
                                                            "{}({})",
                                                            r.name, r.arguments
                                                        )),
                                                ),
                                        )
                                        .when(!ret.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .truncate()
                                                    .child(ret),
                                            )
                                        }),
                                );
                            }
                            r_folder = r_folder.child(list);
                        }
                        folder_list = folder_list.child(r_folder);
                    }

                    // 4. Sequences folder (clickable to inspect DDL)
                    if !sequences.is_empty() {
                        let s_key = format!("folder:{}:sequences", schema.name);
                        let s_expanded = filtering || self.expanded_tables.contains(&s_key);
                        let s_toggle = s_key.clone();
                        let s_sel = self.selected_explorer_node.as_deref() == Some(s_key.as_str());
                        let s_key_row = s_key.clone();
                        let s_key_chev_sel = s_key.clone();
                        let mut s_folder = v_flex().w_full().child(
                            h_flex()
                                .id(SharedString::from(format!("fld-seq-{}", schema.name)))
                                .w_full()
                                .px_1p5()
                                .py_0p5()
                                .rounded_md()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .when(s_sel, |el| el.bg(cx.theme().sidebar_accent))
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.sidebar_focus_handle.focus(window, cx);
                                    ws.selected_explorer_node = Some(s_key_row.clone());
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "chev-seq-{}",
                                                    schema.name
                                                )))
                                                .on_click(cx.listener(move |ws, _, window, cx| {
                                                    cx.stop_propagation();
                                                    ws.sidebar_focus_handle.focus(window, cx);
                                                    ws.selected_explorer_node =
                                                        Some(s_key_chev_sel.clone());
                                                    if !ws.expanded_tables.remove(&s_toggle) {
                                                        ws.expanded_tables.insert(s_toggle.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(render_tree_chevron(
                                                    s_expanded,
                                                    cx.theme().muted_foreground,
                                                )),
                                        )
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Sequence,
                                            11.,
                                            cx.theme().warning,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Sequences"),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("{}", sequences.len())),
                                ),
                        );
                        if s_expanded {
                            let mut list = v_flex().w_full().pl_4().pr_1().gap_0p5();
                            for seq in sequences {
                                let seq_schema = schema.name.clone();
                                let seq_name = seq.name.clone();
                                list = list.child(
                                    h_flex()
                                        .id(SharedString::from(format!(
                                            "seq-{}-{}",
                                            schema.name, seq.name
                                        )))
                                        .w_full()
                                        .px_1()
                                        .py_0p5()
                                        .rounded_sm()
                                        .gap_1()
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .on_click(cx.listener({
                                            let seq_schema = seq_schema.clone();
                                            let seq_name = seq_name.clone();
                                            move |ws, _, window, cx| {
                                                ws.open_object_ddl_modal(
                                                    seq_schema.clone(),
                                                    seq_name.clone(),
                                                    "SEQUENCE".to_string(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                                ws.active_popover =
                                                    Some(ActivePopover::SchemaNodeContext {
                                                        kind: ExplorerNodeMenuKind::Sequence,
                                                        schema: seq_schema.clone(),
                                                        name: seq_name.clone(),
                                                        table_name: None,
                                                        pos: ev.position,
                                                    });
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Sequence,
                                            11.,
                                            cx.theme().warning,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(seq.name.clone()),
                                        ),
                                );
                            }
                            s_folder = s_folder.child(list);
                        }
                        folder_list = folder_list.child(s_folder);
                    }

                    schema_block = schema_block.child(folder_list);
                }

                schema_tree = schema_tree.child(schema_block);
            }
        }

        // On multi-database servers (PostgreSQL), wrap schemas inside the full Database tree
        // so all databases on the server are always visible and clickable to browse.
        if !self.databases.is_empty() {
            let active_db_tree = schema_tree;
            let mut db_tree = v_flex().w_full().gap_1();
            let filtering = !schema_filter.is_empty();
            let mut active_tree_opt = Some(active_db_tree);

            for db_name in &self.databases {
                if self.is_database_hidden(self.active_connection_id, db_name) {
                    continue;
                }
                let is_active_db = self
                    .active_database
                    .as_deref()
                    .is_some_and(|cur| cur == db_name);
                if filtering
                    && !is_active_db
                    && !db_name.to_ascii_lowercase().contains(&schema_filter)
                {
                    continue;
                }
                let db_key = format!("db:{db_name}");
                let db_expanded =
                    is_active_db && (filtering || self.expanded_tables.contains(&db_key));
                let db_selected = self.selected_explorer_node.as_deref() == Some(db_key.as_str());
                let db_click_name = db_name.clone();
                let db_key_toggle = db_key.clone();
                let db_key_row = db_key.clone();
                let db_key_chev_sel = db_key.clone();
                let db_name_ctx = db_name.clone();
                let db_key_ctx = db_key.clone();

                let mut db_block = v_flex().w_full().gap_0p5().child(
                    h_flex()
                        .id(SharedString::from(format!("pg-db-node-{db_name}")))
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .when(db_selected, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.sidebar_focus_handle.focus(window, cx);
                            ws.selected_explorer_node = Some(db_key_row.clone());
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                ws.selected_explorer_node = Some(db_key_ctx.clone());
                                ws.active_popover = Some(ActivePopover::SchemaNodeContext {
                                    kind: ExplorerNodeMenuKind::Database,
                                    schema: String::new(),
                                    name: db_name_ctx.clone(),
                                    table_name: None,
                                    pos: ev.position,
                                });
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("chev-db-{db_name}")))
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.sidebar_focus_handle.focus(window, cx);
                                            ws.selected_explorer_node =
                                                Some(db_key_chev_sel.clone());
                                            if is_active_db {
                                                if !ws.expanded_tables.remove(&db_key_toggle) {
                                                    ws.expanded_tables
                                                        .insert(db_key_toggle.clone());
                                                }
                                                cx.notify();
                                            } else {
                                                ws.switch_active_database(
                                                    db_click_name.clone(),
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(render_tree_chevron(
                                            db_expanded,
                                            cx.theme().muted_foreground,
                                        )),
                                )
                                .child(render_object_icon(
                                    SchemaObjectIcon::Database,
                                    12.,
                                    cx.theme().primary,
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(if is_active_db {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if is_active_db {
                                            cx.theme().foreground
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .truncate()
                                        .child(db_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if is_active_db {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(if is_active_db {
                                    format!("{} sch", self.schemas.len())
                                } else {
                                    "open".to_string()
                                }),
                        ),
                );

                let is_switching_this_db =
                    self.switching_database_name.as_deref() == Some(db_name.as_str());
                let is_loading_this_db =
                    is_switching_this_db || (is_active_db && self.is_loading_schema);

                if is_loading_this_db {
                    let elapsed = Self::format_elapsed_secs(self.conn_op_started_at);
                    db_block = db_block.child(
                        h_flex()
                            .w_full()
                            .ml_2p5()
                            .pl_2()
                            .py_1()
                            .gap_1p5()
                            .items_center()
                            .border_l_1()
                            .border_color(tokens.tree_guide)
                            .child(jb_loader_pill(
                                SharedString::from(format!("db-sub-loader-{db_name}")),
                                if is_switching_this_db {
                                    format!("Switching… {elapsed}")
                                } else {
                                    "Loading schemas…".to_string()
                                },
                                cx,
                            ))
                            .when(is_switching_this_db, |row| {
                                row.child(
                                    div()
                                        .id(SharedString::from(format!("db-sub-cancel-{db_name}")))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().danger.opacity(0.16))
                                        .hover(|s| s.bg(cx.theme().danger.opacity(0.28)))
                                        .cursor_pointer()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().danger)
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.cancel_active_conn_op(cx);
                                        }))
                                        .child("Cancel"),
                                )
                            }),
                    );
                } else if db_expanded && let Some(tree) = active_tree_opt.take() {
                    db_block = db_block.child(div().w_full().pl_2().child(tree));
                }
                db_tree = db_tree.child(db_block);
            }
            schema_tree = db_tree;
        }

        // Single unified DataGrip Database Explorer tree:
        // Nested Folders (including persisted empty folders) -> Connections -> Databases -> Schemas -> Objects
        let root_folder = build_conn_folder_tree(
            &self.connection_folders,
            self.connections
                .iter()
                .enumerate()
                .map(|(idx, entry)| (idx, entry.is_demo, entry.config.folder.as_deref())),
            self.show_demo_connection,
        );

        let mut active_subtree_opt = Some(schema_tree);
        let filtering = !schema_filter.is_empty();
        let mut unified_tree = v_flex().w_full().gap_0p5();
        self.render_conn_folder_contents(
            &root_folder,
            "",
            filtering,
            &schema_filter,
            &tokens,
            &mut active_subtree_opt,
            &mut unified_tree,
            cx,
        );

        // Root drop zone + empty-space right-click menu ("New Folder", "New Connection")
        unified_tree = unified_tree.child(
            div()
                .id("conn-root-drop-zone")
                .w_full()
                .min_h(px(64.))
                .mt_1()
                .px_2()
                .py_1p5()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().transparent)
                .drag_over::<ExplorerDragItem>(|style, _, _, cx| {
                    style
                        .bg(cx.theme().primary.opacity(0.12))
                        .border_color(cx.theme().primary)
                })
                .on_drop(cx.listener(|ws, item: &ExplorerDragItem, _, cx| {
                    ws.handle_explorer_drop(item, None, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                        ws.active_popover = Some(ActivePopover::SidebarEmptyContext(ev.position));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
        );

        v_flex()
            .size_full()
            .key_context("DatabaseExplorer")
            .track_focus(&self.sidebar_focus_handle)
            .on_action(cx.listener(|ws, _: &CopyConnection, _, cx| {
                ws.copy_connection_template(ws.active_connection_id, cx);
            }))
            .on_action(cx.listener(|ws, _: &PasteConnection, window, cx| {
                ws.paste_connection_template(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &DuplicateConnection, window, cx| {
                if let Some(entry) = ws.active_entry().filter(|e| !e.is_demo).cloned() {
                    ws.open_new_connection_from_template(entry.config, true, window, cx);
                } else {
                    ws.status_notice = Some("Select a saved connection to duplicate".to_string());
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &ExplorerUp, _, cx| {
                ws.explorer_move_selection(-1, cx);
            }))
            .on_action(cx.listener(|ws, _: &ExplorerDown, _, cx| {
                ws.explorer_move_selection(1, cx);
            }))
            .on_action(cx.listener(|ws, _: &ExplorerRight, window, cx| {
                ws.explorer_expand_or_descend(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ExplorerLeft, _, cx| {
                ws.explorer_collapse_or_ascend(cx);
            }))
            .on_action(cx.listener(|ws, _: &ExplorerEnter, window, cx| {
                ws.explorer_activate_selected(window, cx);
            }))
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .h(px(32.))
                    .px_2p5()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().sidebar_border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child("Database Explorer"),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(
                                jb_icon_btn(
                                    "new-connection-btn",
                                    UiIcon::Plus,
                                    13.,
                                    matches!(
                                        self.active_popover,
                                        Some(ActivePopover::NewExplorerMenu(_))
                                    ),
                                    None,
                                    "New Connection or Folder",
                                    Some(self.shortcut(ShortcutId::ToggleConnect)),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, ev: &ClickEvent, _, cx| {
                                        if matches!(
                                            ws.active_popover,
                                            Some(ActivePopover::NewExplorerMenu(_))
                                        ) {
                                            ws.active_popover = None;
                                        } else {
                                            ws.active_popover =
                                                Some(ActivePopover::NewExplorerMenu(ev.position()));
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "db-explorer-refresh",
                                    UiIcon::Refresh,
                                    13.,
                                    false,
                                    None,
                                    "Refresh Schema",
                                    Some(self.shortcut(ShortcutId::RefreshSchema)),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        ws.refresh_schema(cx);
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "transfer-connections-btn",
                                    UiIcon::Transfer,
                                    13.,
                                    false,
                                    None,
                                    "Import / Export Connections",
                                    None,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        ws.open_transfer_modal(cx);
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "db-explorer-collapse",
                                    UiIcon::CollapseAll,
                                    13.,
                                    false,
                                    None,
                                    "Collapse All",
                                    None,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, _, cx| {
                                        ws.expanded_tables.clear();
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .child(Input::new(&self.schema_filter_input).xsmall()),
            )
            .child(
                v_flex()
                    .id("schema-scroll")
                    .track_scroll(&self.explorer_scroll_handle)
                    .flex_1()
                    .w_full()
                    .px_1p5()
                    .pb_2()
                    .overflow_y_scroll()
                    .child(unified_tree),
            )
            .into_any_element()
    }

    pub(super) fn render_table_context_menu(
        &self,
        table: &TableInfo,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let engine = self.active_engine();
        let qname = table.qualified_name();
        let quoted_tbl = qualified_table(&table.schema, &table.name, engine);
        let is_table = table.kind == TableKind::Table;
        let clamped_tbl = clamp_popover_origin(pos, px(240.), px(460.), viewport);

        let tbl_open = table.clone();
        let tbl_alter = table.clone();
        let tbl_copy_conn = table.clone();
        let tbl_export = table.clone();
        let tbl_ddl = table.clone();
        let tbl_copy_ddl = table.clone();
        let tbl_import = table.clone();
        let qname_copy = qname.clone();

        let cols_select = if table.columns.is_empty() {
            "*".to_string()
        } else {
            table
                .columns
                .iter()
                .map(|c| quote_ident_for(&c.name, engine))
                .collect::<Vec<_>>()
                .join(",\n    ")
        };
        let columns = format!("\n    {cols_select}\n");
        let select_sql = format!("{}\n", limited_select(&columns, &quoted_tbl, 500, engine));
        let select_title = format!("select_{}.sql", table.name);

        let insert_cols = table
            .columns
            .iter()
            .map(|c| quote_ident_for(&c.name, engine))
            .collect::<Vec<_>>()
            .join(", ");
        let insert_vals = table
            .columns
            .iter()
            .map(|c| {
                let dt = c.data_type.to_ascii_uppercase();
                if dt.contains("BOOL") {
                    "false"
                } else if dt.contains("INT")
                    || dt.contains("SERIAL")
                    || dt.contains("NUM")
                    || dt.contains("DEC")
                    || dt.contains("FLOAT")
                    || dt.contains("DOUBLE")
                {
                    "0"
                } else if c.nullable {
                    "NULL"
                } else {
                    "''"
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let insert_sql =
            format!("INSERT INTO {quoted_tbl} ({insert_cols})\nVALUES ({insert_vals});\n");
        let insert_title = format!("insert_{}.sql", table.name);

        let mut menu = v_flex()
            .id("table-ctx-card")
            .absolute()
            .left(clamped_tbl.x)
            .top(clamped_tbl.y)
            .w(px(240.))
            .max_h((viewport.height - px(16.)).max(px(160.)))
            .overflow_y_scroll()
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .truncate()
                    .child(qname.clone()),
            )
            .child(div().my_0p5().w_full().h(px(1.)).bg(cx.theme().border))
            .child(
                h_flex()
                    .id("tbl-ctx-open")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.preview_table(&tbl_open, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child("▶ Open Data"),
                    ),
            )
            .when(table.kind != TableKind::Table, |m| {
                let is_mv = table.kind == TableKind::MaterializedView;
                let view_schema = table.schema.clone();
                let view_name = table.name.clone();
                let view_kind = if is_mv { "MATERIALIZED VIEW" } else { "VIEW" };
                let refresh_sql = match engine {
                    EngineKind::Oracle => {
                        format!(
                            "BEGIN DBMS_MVIEW.REFRESH('{}'); END;",
                            table.name.replace('\'', "''")
                        )
                    }
                    _ => format!(
                        "REFRESH MATERIALIZED VIEW {};",
                        qualified_table(&table.schema, &table.name, engine)
                    ),
                };
                let mv_title = format!("refresh_{}.sql", table.name);
                m.child(
                    h_flex()
                        .id("tbl-ctx-edit-view-source")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_object_source_in_console(
                                view_schema.clone(),
                                view_name.clone(),
                                view_kind.to_string(),
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Edit Source in Console"),
                        ),
                )
                .when(is_mv, |mm| {
                    mm.child(
                        h_flex()
                            .id("tbl-ctx-refresh-mv")
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_sql_in_new_tab(&mv_title, refresh_sql.clone(), window, cx);
                                ws.run_active_tab_smart(cx);
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child("Refresh Materialized View"),
                            ),
                    )
                })
            })
            .when(is_table, |m| {
                m.child(
                    h_flex()
                        .id("tbl-ctx-modify-alter")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_alter_table_designer(&tbl_alter, window, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Modify Table (ALTER)..."),
                        ),
                )
                .child(
                    h_flex()
                        .id("tbl-ctx-copy-conn")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.close_all_modals();
                            ws.copy_table_source = Some(tbl_copy_conn.clone());
                            ws.copy_table_status = None;
                            ws.modal_stack.push(NativeDialogKind::CopyTable);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Copy Table to Connection..."),
                        ),
                )
                .child({
                    let tbl_er = table.clone();
                    h_flex()
                        .id("tbl-ctx-show-er-1hop")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.active_popover = None;
                            ws.er.focus_table = Some(tbl_er.qualified_name());
                            ws.er.focus_hops = 1;
                            ws.er.page = 0;
                            ws.er.pan = (0.0, 0.0);
                            ws.open_er_modal(cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Show in ER Diagram (1-hop)"),
                        )
                })
            })
            .child(
                h_flex()
                    .id("tbl-ctx-export")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.export_table_from_explorer(tbl_export.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⬇ Export Data…"),
                    ),
            )
            .child(div().my_0p5().w_full().h(px(1.)).bg(cx.theme().border))
            .child(
                h_flex()
                    .id("tbl-ctx-gen-select")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_sql_in_new_tab(
                            select_title.clone(),
                            select_sql.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Generate SELECT in Console"),
                    ),
            );

        if is_table && !table.columns.is_empty() {
            menu = menu.child(
                h_flex()
                    .id("tbl-ctx-gen-insert")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_sql_in_new_tab(
                            insert_title.clone(),
                            insert_sql.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Generate INSERT in Console"),
                    ),
            );
        }

        menu = menu
            .child(div().my_0p5().w_full().h(px(1.)).bg(cx.theme().border))
            .child(
                h_flex()
                    .id("tbl-ctx-copy-name")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(qname_copy.clone()));
                        ws.status_notice = Some(format!("Copied `{qname_copy}`"));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Copy Name"),
                    ),
            )
            .child(
                h_flex()
                    .id("tbl-ctx-view-ddl")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_ddl_modal(tbl_ddl.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("View DDL…"),
                    ),
            )
            .child(
                h_flex()
                    .id("tbl-ctx-copy-ddl")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        if tbl_copy_ddl.kind == TableKind::Table {
                            let ddl = generate_table_ddl(&tbl_copy_ddl, engine);
                            cx.write_to_clipboard(ClipboardItem::new_string(ddl));
                            ws.status_notice =
                                Some(format!("Copied DDL for {}", tbl_copy_ddl.qualified_name()));
                            cx.notify();
                        } else if let Some(driver) = ws.active_driver() {
                            let sc = tbl_copy_ddl.schema.clone();
                            let nm = tbl_copy_ddl.name.clone();
                            let qn = tbl_copy_ddl.qualified_name();
                            let kind_str = if tbl_copy_ddl.kind == TableKind::MaterializedView {
                                "MATERIALIZED VIEW"
                            } else {
                                "VIEW"
                            };
                            let rx = runtime::spawn_db(async move {
                                driver.load_object_ddl(&sc, &nm, kind_str).await
                            });
                            cx.spawn(async move |this, cx| {
                                let Ok(res) = rx.await else { return };
                                let _ = this.update(cx, |ws, cx| {
                                    match res {
                                        Ok(ddl) => {
                                            cx.write_to_clipboard(ClipboardItem::new_string(ddl));
                                            ws.status_notice = Some(format!("Copied DDL for {qn}"));
                                        }
                                        Err(e) => {
                                            ws.status_notice =
                                                Some(format!("Copy DDL failed for {qn}: {e}"));
                                        }
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        } else {
                            ws.status_notice = Some("Connect to copy view DDL".to_string());
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Copy DDL"),
                    ),
            );

        if is_table {
            menu = menu
                .child(div().my_0p5().w_full().h(px(1.)).bg(cx.theme().border))
                .child(
                    h_flex()
                        .id("tbl-ctx-import-csv")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.preview_table(&tbl_import, window, cx);
                            ws.import_csv_into_active_table(window, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⬆ Import CSV…"),
                        ),
                );
        }

        menu = menu
            .child(popover_divider(cx))
            .child(
                popover_item(
                    "tbl-ctx-count-rows",
                    Some(UiIcon::Chart),
                    "Count Rows (COUNT(*))",
                    None,
                    false,
                    cx,
                )
                .on_click({
                    let sql = format!("SELECT COUNT(*) AS row_count FROM {quoted_tbl};");
                    let title = format!("count_{}.sql", table.name);
                    cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_sql_in_new_tab(&title, sql.clone(), window, cx);
                        ws.run_active_tab_smart(cx);
                    })
                }),
            )
            .child(
                popover_item(
                    "tbl-ctx-gen-update",
                    Some(UiIcon::Edit),
                    "Generate UPDATE in Console",
                    None,
                    false,
                    cx,
                )
                .on_click({
                    let sets = table
                        .columns
                        .iter()
                        .filter(|c| !c.is_primary_key)
                        .take(12)
                        .map(|c| format!("{} = ?", quote_ident_for(&c.name, engine)))
                        .collect::<Vec<_>>()
                        .join(",\n    ");
                    let where_pk = table
                        .columns
                        .iter()
                        .find(|c| c.is_primary_key)
                        .or_else(|| table.columns.first())
                        .map(|c| format!("{} = ?", quote_ident_for(&c.name, engine)))
                        .unwrap_or_else(|| "id = ?".to_string());
                    let sets = if sets.is_empty() {
                        "col = ?".to_string()
                    } else {
                        sets
                    };
                    let sql = format!("UPDATE {quoted_tbl}\nSET {sets}\nWHERE {where_pk};\n");
                    let title = format!("update_{}.sql", table.name);
                    cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_sql_in_new_tab(&title, sql.clone(), window, cx);
                    })
                }),
            )
            .child(
                popover_item(
                    "tbl-ctx-gen-delete",
                    Some(UiIcon::Trash),
                    "Generate DELETE in Console",
                    None,
                    false,
                    cx,
                )
                .on_click({
                    let where_pk = table
                        .columns
                        .iter()
                        .find(|c| c.is_primary_key)
                        .or_else(|| table.columns.first())
                        .map(|c| format!("{} = ?", quote_ident_for(&c.name, engine)))
                        .unwrap_or_else(|| "id = ?".to_string());
                    let sql = format!("DELETE FROM {quoted_tbl}\nWHERE {where_pk};\n");
                    let title = format!("delete_{}.sql", table.name);
                    cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_sql_in_new_tab(&title, sql.clone(), window, cx);
                    })
                }),
            )
            .when(table.kind != TableKind::Table, |m| {
                let is_mv = table.kind == TableKind::MaterializedView;
                let view_schema = table.schema.clone();
                let view_name = table.name.clone();
                let view_kind = if is_mv { "MATERIALIZED VIEW" } else { "VIEW" };
                let refresh_sql = match engine {
                    EngineKind::Oracle => {
                        format!(
                            "BEGIN DBMS_MVIEW.REFRESH('{}'); END;",
                            table.name.replace('\'', "''")
                        )
                    }
                    _ => format!(
                        "REFRESH MATERIALIZED VIEW {};",
                        qualified_table(&table.schema, &table.name, engine)
                    ),
                };
                let mv_title = format!("refresh_{}.sql", table.name);
                m.child(
                    h_flex()
                        .id("tbl-ctx-edit-view-source")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_object_source_in_console(
                                view_schema.clone(),
                                view_name.clone(),
                                view_kind.to_string(),
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Edit Source in Console"),
                        ),
                )
                .when(is_mv, |mm| {
                    mm.child(
                        h_flex()
                            .id("tbl-ctx-refresh-mv")
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_sql_in_new_tab(&mv_title, refresh_sql.clone(), window, cx);
                                ws.run_active_tab_smart(cx);
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child("Refresh Materialized View"),
                            ),
                    )
                })
            })
            .when(is_table, |m| {
                let rename_sql = format!(
                    "ALTER TABLE {quoted_tbl} RENAME TO {};\n",
                    quote_ident_for(&format!("{}_new", table.name), engine)
                );
                let trunc_sql = format!("TRUNCATE TABLE {quoted_tbl};\n");
                let drop_sql = format!("DROP TABLE {quoted_tbl};\n");
                let rename_title = format!("rename_{}.sql", table.name);
                let maint_title = format!("ddl_{}.sql", table.name);
                m.child(popover_divider(cx))
                    .child(
                        popover_item(
                            "tbl-ctx-rename",
                            Some(UiIcon::Edit),
                            "Rename Table… (SQL)",
                            None,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_sql_in_new_tab(&rename_title, rename_sql.clone(), window, cx);
                        })),
                    )
                    .child(
                        popover_item(
                            "tbl-ctx-truncate",
                            Some(UiIcon::Minus),
                            "Truncate Table… (SQL)",
                            None,
                            true,
                            cx,
                        )
                        .on_click({
                            let t = maint_title.clone();
                            cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_sql_in_new_tab(&t, trunc_sql.clone(), window, cx);
                            })
                        }),
                    )
                    .child(
                        popover_item(
                            "tbl-ctx-drop",
                            Some(UiIcon::Trash),
                            "Drop Table… (SQL)",
                            None,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_sql_in_new_tab(&maint_title, drop_sql.clone(), window, cx);
                        })),
                    )
            })
            .child(popover_divider(cx))
            .child(
                popover_item(
                    "tbl-ctx-refresh",
                    Some(UiIcon::Refresh),
                    "Refresh Schema",
                    Some(self.shortcut(ShortcutId::RefreshSchema)),
                    false,
                    cx,
                )
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    ws.refresh_schema(cx);
                })),
            );

        div()
            .id("table-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|ws, _, _, cx| {
                ws.active_popover = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    pub(super) fn visible_non_demo_connection_ids(&self) -> Vec<Uuid> {
        fn collect_node(
            node: &ConnFolderNode,
            parent_path: &str,
            connections: &[ConnectionEntry],
            expanded_tables: &HashSet<String>,
            out: &mut Vec<Uuid>,
        ) {
            for (folder_name, child_node) in &node.subfolders {
                let full_path = if parent_path.is_empty() {
                    folder_name.clone()
                } else {
                    format!("{parent_path}/{folder_name}")
                };
                let is_expanded = !expanded_tables.contains(&conn_folder_collapsed_key(&full_path));
                if is_expanded {
                    collect_node(child_node, &full_path, connections, expanded_tables, out);
                }
            }
            for &idx in &node.connection_indices {
                if let Some(entry) = connections.get(idx)
                    && !entry.is_demo
                {
                    out.push(entry.config.id);
                }
            }
        }

        let tree = build_conn_folder_tree(
            &self.connection_folders,
            self.connections
                .iter()
                .enumerate()
                .map(|(i, c)| (i, c.is_demo, c.config.folder.as_deref())),
            self.show_demo_connection,
        );
        let mut out = Vec::new();
        collect_node(
            &tree,
            "",
            &self.connections,
            &self.expanded_tables,
            &mut out,
        );
        out
    }

    pub(super) fn handle_explorer_drop(
        &mut self,
        item: &ExplorerDragItem,
        target_folder: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let dest = normalize_folder_path(target_folder.as_deref());
        match item {
            ExplorerDragItem::Connections { ids, .. } => {
                self.move_connections_to_folder(ids, dest, cx);
            }
            ExplorerDragItem::Folder { path: src_path, .. } => {
                // Rewrite persisted empty/explicit folders first
                let mut folder_moved = false;
                let mut updated_folders = Vec::with_capacity(self.connection_folders.len());
                for f in &self.connection_folders {
                    if let Some(new_f) =
                        rewrite_folder_path_on_move(Some(f.as_str()), src_path, dest.as_deref())
                    {
                        updated_folders.push(new_f);
                        folder_moved = true;
                    } else {
                        updated_folders.push(f.clone());
                    }
                }
                if folder_moved {
                    updated_folders.sort();
                    updated_folders.dedup();
                    self.connection_folders = updated_folders;
                    self.persist_connection_folders();
                }

                let mut ids_to_update: Vec<(Uuid, String)> = Vec::new();
                for entry in &self.connections {
                    if entry.is_demo {
                        continue;
                    }
                    if let Some(new_folder) = rewrite_folder_path_on_move(
                        entry.config.folder.as_deref(),
                        src_path,
                        dest.as_deref(),
                    ) {
                        ids_to_update.push((entry.config.id, new_folder));
                    }
                }
                if ids_to_update.is_empty() && !folder_moved {
                    return;
                }
                let moved_count = ids_to_update.len();
                for (cid, new_folder) in ids_to_update {
                    self.ensure_connection_hydrated(cid);
                    if let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == cid) {
                        entry.config.folder = Some(new_folder);
                        let cfg_clone = entry.config.clone();
                        let _ = self.store.save_connection(&cfg_clone);
                    }
                }
                self.status_notice = Some(match dest {
                    Some(ref d) => format!(
                        "Moved folder '{src_path}' into '{d}' ({moved_count} connection(s))"
                    ),
                    None => {
                        format!("Moved folder '{src_path}' to Root ({moved_count} connection(s))")
                    }
                });
                cx.notify();
            }
        }
    }

    pub(super) fn render_manage_databases_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let conn_id = self
            .manage_target_conn_id
            .unwrap_or(self.active_connection_id);
        let conn_name = self
            .connection_by_id(conn_id)
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Connection".to_string());
        let all_dbs = self.databases_for_connection(conn_id);
        let filter = self
            .manage_filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered: Vec<&String> = all_dbs
            .iter()
            .filter(|db| filter.is_empty() || db.to_ascii_lowercase().contains(&filter))
            .collect();
        let visible_count = all_dbs
            .iter()
            .filter(|db| !self.is_database_hidden(conn_id, db))
            .count();

        let mut list = v_flex().w_full().gap_0p5();
        if all_dbs.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "No databases loaded yet. Connect or Refresh ({}) this connection first.",
                        self.shortcut(ShortcutId::RefreshSchema)
                    )),
            );
        } else if filtered.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No databases match your filter."),
            );
        } else {
            for db in filtered {
                let db_name = db.clone();
                let is_visible = !self.is_database_hidden(conn_id, &db_name);
                let db_click = db_name.clone();
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("mgr-db-{db_name}")))
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.toggle_database_visibility_for(conn_id, db_click.clone(), cx);
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(if is_visible {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(if is_visible { "☑" } else { "☐" }),
                                )
                                .child(render_object_icon(
                                    SchemaObjectIcon::Database,
                                    13.,
                                    cx.theme().primary,
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if is_visible {
                                            cx.theme().foreground
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .truncate()
                                        .child(db_name),
                                ),
                        ),
                );
            }
        }

        v_flex()
            .w_full()
            .h_full()
            .p_4()
            .gap_3()
            .bg(cx.theme().popover)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child(format!("Databases — {conn_name}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{visible_count} / {} visible", all_dbs.len())),
                    ),
            )
            .child(Input::new(&self.manage_filter_input).small())
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("mgr-db-select-all")
                            .secondary()
                            .xsmall()
                            .label("Select All")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.set_all_databases_visibility(conn_id, true, cx);
                            })),
                    )
                    .child(
                        Button::new("mgr-db-deselect-all")
                            .secondary()
                            .xsmall()
                            .label("Deselect All")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.set_all_databases_visibility(conn_id, false, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("mgr-db-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_1()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                h_flex().w_full().justify_end().child(
                    Button::new("mgr-db-done")
                        .primary()
                        .small()
                        .label("Done")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.modal_stack.remove(NativeDialogKind::ManageDatabases);
                            ws.manage_target_conn_id = None;
                            cx.notify();
                        })),
                ),
            )
    }

    pub(super) fn render_manage_schemas_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let conn_id = self
            .manage_target_conn_id
            .unwrap_or(self.active_connection_id);
        let conn_name = self
            .connection_by_id(conn_id)
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Connection".to_string());
        let all_schemas = self.schemas_for_connection(conn_id);
        let filter = self
            .manage_filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered: Vec<&SchemaInfo> = all_schemas
            .iter()
            .filter(|s| filter.is_empty() || s.name.to_ascii_lowercase().contains(&filter))
            .collect();
        let visible_count = all_schemas
            .iter()
            .filter(|s| !self.is_schema_hidden(conn_id, &s.name))
            .count();

        let mut list = v_flex().w_full().gap_0p5();
        if all_schemas.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "No schemas loaded yet. Connect or Refresh ({}) this connection first.",
                        self.shortcut(ShortcutId::RefreshSchema)
                    )),
            );
        } else if filtered.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No schemas match your filter."),
            );
        } else {
            for schema in filtered {
                let name = schema.name.clone();
                let is_visible = !self.is_schema_hidden(conn_id, &name);
                let is_system = Self::is_system_schema_name(&name);
                let obj_count = schema.tables.len();
                let click_name = name.clone();
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("mgr-schema-{name}")))
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.toggle_schema_visibility_for(conn_id, click_name.clone(), cx);
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(if is_visible {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(if is_visible { "☑" } else { "☐" }),
                                )
                                .child(render_object_icon(
                                    SchemaObjectIcon::Schema,
                                    12.,
                                    if is_system {
                                        cx.theme().muted_foreground
                                    } else {
                                        cx.theme().info
                                    },
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if is_visible {
                                            cx.theme().foreground
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .truncate()
                                        .child(name),
                                )
                                .when(is_system, |row| {
                                    row.child(
                                        div()
                                            .px_1()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(cx.theme().secondary)
                                            .text_size(px(9.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child("system"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .flex_shrink_0()
                                .child(format!("{obj_count} obj")),
                        ),
                );
            }
        }

        v_flex()
            .w_full()
            .h_full()
            .p_4()
            .gap_3()
            .bg(cx.theme().popover)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child(format!("Schemas — {conn_name}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{visible_count} / {} visible", all_schemas.len())),
                    ),
            )
            .child(Input::new(&self.manage_filter_input).small())
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("mgr-schema-select-all")
                            .secondary()
                            .xsmall()
                            .label("Select All")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.set_all_schemas_visibility(conn_id, true, true, cx);
                            })),
                    )
                    .child(
                        Button::new("mgr-schema-user-only")
                            .secondary()
                            .xsmall()
                            .label("User Only")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.set_all_schemas_visibility(conn_id, true, false, cx);
                            })),
                    )
                    .child(
                        Button::new("mgr-schema-deselect-all")
                            .secondary()
                            .xsmall()
                            .label("Deselect All")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.set_all_schemas_visibility(conn_id, false, false, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("mgr-schema-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_1()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                h_flex().w_full().justify_end().child(
                    Button::new("mgr-schema-done")
                        .primary()
                        .small()
                        .label("Done")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.modal_stack.remove(NativeDialogKind::ManageSchemas);
                            ws.manage_target_conn_id = None;
                            cx.notify();
                        })),
                ),
            )
    }

    pub(super) fn render_folder_context_menu(
        &self,
        folder_path: String,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let clamped_folder = clamp_popover_origin(pos, px(210.), px(280.), viewport);
        let f_new_conn = folder_path.clone();
        let f_sub = folder_path.clone();
        let f_rename = folder_path.clone();
        let f_copy = folder_path.clone();
        let f_dup = folder_path.clone();
        let f_paste_folder = folder_path.clone();
        let f_paste_conn = folder_path.clone();
        let f_del = folder_path.clone();
        let dup_parent = folder_path.rsplit_once('/').map(|(p, _)| p.to_string());
        let copied_folder = self.copied_folder_path.clone();
        let has_copied_conn = self.copied_connection_template.is_some();

        let mut menu = v_flex()
            .id("folder-context-menu")
            .w(px(210.))
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .truncate()
                    .child(folder_path),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("ctx-folder-new-conn")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_new_connection_modal_in_folder(
                            Some(f_new_conn.clone()),
                            window,
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⚡ New Connection Here…"),
                    ),
            )
            .child(
                h_flex()
                    .id("ctx-folder-new-sub")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_new_folder_modal(Some(f_sub.clone()), window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📁 New Subfolder…"),
                    ),
            )
            .child(
                h_flex()
                    .id("ctx-folder-rename")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_rename_folder_modal(f_rename.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("✎ Rename Folder…"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(self.shortcut(ShortcutId::RenameFolder)),
                    ),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("ctx-folder-copy")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.copy_folder_template(&f_copy, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⎘ Copy Folder"),
                    ),
            )
            .child(
                h_flex()
                    .id("ctx-folder-dup")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.duplicate_connection_folder(&f_dup, dup_parent.as_deref(), cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⧉ Duplicate Folder"),
                    ),
            );

        if let Some(src_copied) = copied_folder {
            menu = menu.child(
                h_flex()
                    .id("ctx-folder-paste-folder")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.duplicate_connection_folder(
                            &src_copied,
                            Some(f_paste_folder.as_str()),
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📋 Paste Folder Here"),
                    ),
            );
        }
        if has_copied_conn {
            menu = menu.child(
                h_flex()
                    .id("ctx-folder-paste-conn")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        if let Some(mut tmpl) = ws.copied_connection_template.clone() {
                            tmpl.folder = Some(f_paste_conn.clone());
                            ws.open_new_connection_from_template(tmpl, true, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📋 Paste Connection Here…"),
                    ),
            );
        }

        menu = menu
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("ctx-folder-delete")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.delete_connection_folder(&f_del, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child("✕ Delete Folder"),
                    ),
            );

        div()
            .id("folder-ctx-backdrop")
            .absolute()
            .inset_0()
            .size_full()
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
            .child(
                div()
                    .absolute()
                    .left(clamped_folder.x)
                    .top(clamped_folder.y)
                    .child(menu),
            )
    }

    pub(super) fn render_sidebar_empty_context_menu(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let clamped_empty = clamp_popover_origin(pos, px(200.), px(180.), viewport);
        let copied_folder = self.copied_folder_path.clone();
        let has_copied_conn = self.copied_connection_template.is_some();

        let mut menu = v_flex()
            .id("sidebar-empty-ctx-menu")
            .w(px(200.))
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .id("ctx-empty-new-conn")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_new_connection_modal(window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⚡ New Connection…"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(self.shortcut(ShortcutId::ToggleConnect)),
                    ),
            )
            .child(
                h_flex()
                    .id("ctx-empty-new-folder")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_new_folder_modal(None, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📁 New Folder…"),
                    ),
            );

        if has_copied_conn || copied_folder.is_some() {
            menu = menu.child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));
        }
        if has_copied_conn {
            menu = menu.child(
                h_flex()
                    .id("ctx-empty-paste-conn")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.paste_connection_template(window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📋 Paste Connection…"),
                    ),
            );
        }
        if let Some(src_copied) = copied_folder {
            menu = menu.child(
                h_flex()
                    .id("ctx-empty-paste-folder")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.active_popover = None;
                        ws.duplicate_connection_folder(&src_copied, None, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📋 Paste Folder to Root"),
                    ),
            );
        }

        div()
            .id("sidebar-empty-ctx-backdrop")
            .absolute()
            .inset_0()
            .size_full()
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
            .child(
                div()
                    .absolute()
                    .left(clamped_empty.x)
                    .top(clamped_empty.y)
                    .child(menu),
            )
    }

    pub(super) fn render_new_explorer_menu(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let clamped_new =
            clamp_popover_origin(point(pos.x, pos.y + px(8.)), px(195.), px(110.), viewport);
        let menu = v_flex()
            .id("new-explorer-dropdown")
            .w(px(195.))
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .id("new-menu-conn")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_new_connection_modal(window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⚡ New Connection…"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(self.shortcut(ShortcutId::ToggleConnect)),
                    ),
            )
            .child(
                h_flex()
                    .id("new-menu-folder")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_new_folder_modal(None, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("📁 New Folder…"),
                    ),
            );

        div()
            .id("new-explorer-backdrop")
            .absolute()
            .inset_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(clamped_new.x)
                    .top(clamped_new.y)
                    .child(menu),
            )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_schema_node_context_menu(
        &self,
        kind: ExplorerNodeMenuKind,
        schema: &str,
        name: &str,
        table_name: Option<&str>,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let engine = self.active_engine();
        let schema_s = schema.to_string();
        let name_s = name.to_string();
        let qualified = if schema.is_empty() {
            name.to_string()
        } else {
            format!("{schema}.{name}")
        };
        let q_copy = qualified.clone();
        let routine_meta = if kind == ExplorerNodeMenuKind::Routine {
            self.schemas
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(schema))
                .and_then(|s| {
                    s.routines
                        .iter()
                        .find(|r| r.name.eq_ignore_ascii_case(name))
                })
        } else {
            None
        };
        let resolved_routine_kind = routine_meta
            .map(|r| r.kind.clone())
            .unwrap_or_else(|| "ROUTINE".to_string());
        let resolved_routine_args = routine_meta
            .map(|r| r.arguments.clone())
            .unwrap_or_default();
        let kind_label = match kind {
            ExplorerNodeMenuKind::Database => "DATABASE",
            ExplorerNodeMenuKind::Schema => "SCHEMA",
            ExplorerNodeMenuKind::Column => "COLUMN",
            ExplorerNodeMenuKind::Index => "INDEX",
            ExplorerNodeMenuKind::Trigger => "TRIGGER",
            ExplorerNodeMenuKind::Routine => resolved_routine_kind.as_str(),
            ExplorerNodeMenuKind::Sequence => "SEQUENCE",
        };
        let mut menu = popover_card(
            "schema-node-ctx-card",
            pos,
            px(225.),
            px(220.),
            viewport,
            cx,
        )
        .child(popover_section_header(format!("{kind_label} · {name}"), cx));

        match kind {
            ExplorerNodeMenuKind::Database => {
                let db_name = name_s.clone();
                menu = menu.child(
                    popover_item(
                        "snode-db-open-console",
                        Some(UiIcon::SqlFile),
                        "New SQL Console",
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.switch_active_database(db_name.clone(), cx);
                        ws.new_console_tab(window, cx);
                    })),
                );
            }
            ExplorerNodeMenuKind::Schema => {
                let sch = name_s.clone();
                menu = menu
                    .child(
                        popover_item(
                            "snode-sch-console",
                            Some(UiIcon::SqlFile),
                            "New Console in Schema",
                            None,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.select_active_schema(Some(sch.clone()), cx);
                            ws.new_console_tab(window, cx);
                        })),
                    )
                    .child(
                        popover_item(
                            "snode-sch-new-table",
                            Some(UiIcon::Plus),
                            "New Table…",
                            Some(self.shortcut(ShortcutId::OpenTableDesigner)),
                            false,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_create_table_designer(window, cx);
                        })),
                    )
                    .child({
                        let sch = name_s.clone();
                        let tpl = format!(
                            "CREATE VIEW {} AS\nSELECT 1 AS id;\n",
                            qualified_table(&sch, "new_view", engine)
                        );
                        popover_item("snode-sch-new-view", Some(UiIcon::Plus), "New View…", None, false, cx)
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_sql_in_new_tab("new_view.sql", tpl.clone(), window, cx);
                            }))
                    })
                    .child({
                        let sch = name_s.clone();
                        let tpl = format!(
                            "CREATE INDEX {} ON {} (column_name);\n",
                            quote_ident_for("idx_new", engine),
                            qualified_table(&sch, "table_name", engine)
                        );
                        popover_item("snode-sch-new-index", Some(UiIcon::Plus), "New Index…", None, false, cx)
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_sql_in_new_tab("new_index.sql", tpl.clone(), window, cx);
                            }))
                    })
                    .child({
                        let sch = name_s.clone();
                        let tpl = format!(
                            "CREATE SEQUENCE {} START WITH 1 INCREMENT BY 1;\n",
                            qualified_table(&sch, "new_seq", engine)
                        );
                        popover_item("snode-sch-new-seq", Some(UiIcon::Plus), "New Sequence…", None, false, cx)
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_sql_in_new_tab("new_sequence.sql", tpl.clone(), window, cx);
                            }))
                    })
                    .child({
                        let sch = name_s.clone();
                        let qfn = qualified_table(&sch, "new_fn", engine);
                        let tpl = match engine {
                            EngineKind::Postgres => format!(
                                "CREATE OR REPLACE FUNCTION {qfn}()\nRETURNS integer\nLANGUAGE sql\nAS $$\n    SELECT 1;\n$$;\n"
                            ),
                            EngineKind::MySql => format!(
                                "CREATE FUNCTION {qfn}()\nRETURNS INT DETERMINISTIC\nRETURN 1;\n"
                            ),
                            _ => format!("-- Define routine {qfn}\nCREATE PROCEDURE {qfn}() AS BEGIN SELECT 1; END;\n"),
                        };
                        popover_item("snode-sch-new-routine", Some(UiIcon::Plus), "New Routine…", None, false, cx)
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.active_popover = None;
                                ws.open_sql_in_new_tab("new_routine.sql", tpl.clone(), window, cx);
                            }))
                    });
            }
            ExplorerNodeMenuKind::Routine
            | ExplorerNodeMenuKind::Trigger
            | ExplorerNodeMenuKind::Index
            | ExplorerNodeMenuKind::Sequence => {
                let (sc, nm) = (schema_s.clone(), name_s.clone());
                let kl = kind_label.to_string();
                menu = menu.child(
                    popover_item(
                        "snode-obj-ddl",
                        Some(UiIcon::SqlFile),
                        "View DDL…",
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_object_ddl_modal(sc.clone(), nm.clone(), kl.clone(), window, cx);
                    })),
                );
                let (sc_e, nm_e, kl_e) = (schema_s.clone(), name_s.clone(), kind_label.to_string());
                menu = menu.child(
                    popover_item(
                        "snode-obj-edit-source",
                        Some(UiIcon::Edit),
                        "Edit Source in Console",
                        None,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.active_popover = None;
                        ws.open_object_source_in_console(
                            sc_e.clone(),
                            nm_e.clone(),
                            kl_e.clone(),
                            window,
                            cx,
                        );
                    })),
                );
                if kind == ExplorerNodeMenuKind::Routine {
                    let (sc_r, nm_r, kl_r, args_r) = (
                        schema_s.clone(),
                        name_s.clone(),
                        resolved_routine_kind.clone(),
                        resolved_routine_args.clone(),
                    );
                    menu = menu.child(
                        popover_item(
                            "snode-rout-exec",
                            Some(UiIcon::Play),
                            "Execute Routine…",
                            None,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_execute_routine_modal(
                                sc_r.clone(),
                                nm_r.clone(),
                                kl_r.clone(),
                                args_r.clone(),
                                window,
                                cx,
                            );
                        })),
                    );
                }
                if kind == ExplorerNodeMenuKind::Trigger {
                    let trg_tbl = table_name.unwrap_or("").to_string();
                    let qtrg = quote_ident_for(&name_s, engine);
                    let qtbl = qualified_table(&schema_s, &trg_tbl, engine);
                    let (en_sql, dis_sql, supported) = match engine {
                        EngineKind::Postgres => (
                            format!("ALTER TABLE {qtbl} ENABLE TRIGGER {qtrg};"),
                            format!("ALTER TABLE {qtbl} DISABLE TRIGGER {qtrg};"),
                            !trg_tbl.is_empty(),
                        ),
                        EngineKind::MsSql => (
                            format!("ENABLE TRIGGER {qtrg} ON {qtbl};"),
                            format!("DISABLE TRIGGER {qtrg} ON {qtbl};"),
                            !trg_tbl.is_empty(),
                        ),
                        EngineKind::Oracle => (
                            format!(
                                "ALTER TRIGGER {} ENABLE;",
                                qualified_table(&schema_s, &name_s, engine)
                            ),
                            format!(
                                "ALTER TRIGGER {} DISABLE;",
                                qualified_table(&schema_s, &name_s, engine)
                            ),
                            true,
                        ),
                        _ => (String::new(), String::new(), false),
                    };
                    if supported {
                        menu = menu
                            .child(
                                popover_item(
                                    "snode-trg-enable",
                                    Some(UiIcon::Play),
                                    "Enable Trigger",
                                    None,
                                    false,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |ws, _, window, cx| {
                                        ws.active_popover = None;
                                        ws.open_sql_in_new_tab(
                                            "enable_trigger.sql",
                                            en_sql.clone(),
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            )
                            .child(
                                popover_item(
                                    "snode-trg-disable",
                                    Some(UiIcon::Stop),
                                    "Disable Trigger",
                                    None,
                                    false,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |ws, _, window, cx| {
                                        ws.active_popover = None;
                                        ws.open_sql_in_new_tab(
                                            "disable_trigger.sql",
                                            dis_sql.clone(),
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            );
                    }
                }
                let qobj = qualified_table(&schema_s, &name_s, engine);
                let drop_sql = match kind {
                    ExplorerNodeMenuKind::Routine => {
                        format!("DROP {kind_label} IF EXISTS {qobj};")
                    }
                    ExplorerNodeMenuKind::Trigger => {
                        let trg_tbl = table_name.unwrap_or("");
                        if matches!(engine, EngineKind::Postgres | EngineKind::MsSql)
                            && !trg_tbl.is_empty()
                        {
                            format!(
                                "DROP TRIGGER IF EXISTS {} ON {};",
                                quote_ident_for(&name_s, engine),
                                qualified_table(&schema_s, trg_tbl, engine)
                            )
                        } else {
                            format!("DROP TRIGGER IF EXISTS {qobj};")
                        }
                    }
                    ExplorerNodeMenuKind::Index => format!("DROP INDEX IF EXISTS {qobj};"),
                    ExplorerNodeMenuKind::Sequence => format!("DROP SEQUENCE IF EXISTS {qobj};"),
                    _ => String::new(),
                };
                if !drop_sql.is_empty() {
                    let drop_title = format!("drop_{name_s}.sql");
                    menu = menu.child(popover_divider(cx)).child(
                        popover_item(
                            "snode-obj-drop",
                            Some(UiIcon::Trash),
                            "Drop…",
                            None,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.active_popover = None;
                            ws.open_sql_in_new_tab(&drop_title, drop_sql.clone(), window, cx);
                        })),
                    );
                }
            }
            ExplorerNodeMenuKind::Column => {
                if let Some(tbl) = table_name {
                    let qual_col = format!("{}.{name}", qualified_table(schema, tbl, engine));
                    let filter_sql = format!(
                        "{}\n",
                        limited_select("*", &qualified_table(schema, tbl, engine), 100, engine,)
                    );
                    let title = format!("filter_{tbl}_{name}.sql");
                    menu = menu
                        .child(
                            popover_item(
                                "snode-col-copy-qual",
                                Some(UiIcon::Copy),
                                "Copy Qualified Column",
                                None,
                                false,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |ws, _, _, cx| {
                                    ws.active_popover = None;
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        qual_col.clone(),
                                    ));
                                    ws.status_notice = Some(format!("Copied {qual_col}"));
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            popover_item(
                                "snode-col-query",
                                Some(UiIcon::Play),
                                "Query Table in Console",
                                None,
                                false,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |ws, _, window, cx| {
                                    ws.active_popover = None;
                                    ws.open_sql_in_new_tab(&title, filter_sql.clone(), window, cx);
                                },
                            )),
                        );
                }
            }
        }

        menu = menu.child(popover_divider(cx)).child(
            popover_item(
                "snode-copy-name",
                Some(UiIcon::Copy),
                "Copy Name",
                None,
                false,
                cx,
            )
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.active_popover = None;
                cx.write_to_clipboard(ClipboardItem::new_string(q_copy.clone()));
                ws.status_notice = Some(format!("Copied {q_copy}"));
                cx.notify();
            })),
        );

        div()
            .id("schema-node-ctx-backdrop")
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

    pub(super) fn render_script_context_menu(
        &self,
        path: &std::path::Path,
        is_scratch: bool,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p_open = path.to_path_buf();
        let p_copy = path.display().to_string();
        let p_del = path.to_path_buf();
        let menu = popover_card("script-ctx-card", pos, px(215.), px(160.), viewport, cx)
            .child(
                popover_item(
                    "scr-ctx-open",
                    Some(UiIcon::SqlFile),
                    "Open in Editor",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.active_popover = None;
                    if is_scratch {
                        ws.open_scratch_file_tab(p_open.clone(), window, cx);
                    } else {
                        ws.open_script_tab(p_open.clone(), window, cx);
                    }
                })),
            )
            .child(
                popover_item(
                    "scr-ctx-copy-path",
                    Some(UiIcon::Copy),
                    "Copy File Path",
                    None,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(p_copy.clone()));
                    ws.status_notice = Some("Copied file path to clipboard".to_string());
                    cx.notify();
                })),
            )
            .child(popover_divider(cx))
            .child(
                popover_item(
                    "scr-ctx-delete",
                    Some(UiIcon::Trash),
                    "Delete File",
                    None,
                    true,
                    cx,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.active_popover = None;
                    if std::fs::remove_file(&p_del).is_ok() {
                        ws.status_notice = Some(format!("Deleted {}", p_del.display()));
                        if is_scratch {
                            ws.reload_scratches();
                        } else {
                            ws.reload_scripts(cx);
                        }
                    } else {
                        ws.status_notice = Some(format!("Failed to delete {}", p_del.display()));
                    }
                    cx.notify();
                })),
            );

        div()
            .id("script-ctx-backdrop")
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn collect_visible_explorer_items_for_folder(
        &self,
        node: &ConnFolderNode,
        parent_path: &str,
        parent_key: Option<&str>,
        filtering: bool,
        schema_filter: &str,
        out: &mut Vec<(String, Option<String>, bool, bool, ExplorerNavAction)>,
    ) {
        let connection_ids: Vec<Uuid> = self.connections.iter().map(|c| c.config.id).collect();
        let active_conn_id = self.active_connection_id;
        let nav_ctx = ExplorerNavContext {
            connection_ids: &connection_ids,
            active_connection_id: active_conn_id,
            expanded_tables: &self.expanded_tables,
            schemas: &self.schemas,
            databases: &self.databases,
            active_database: self.active_database.as_deref(),
            hidden_schemas: self.hidden_schemas_by_conn.get(&active_conn_id),
            schema_visibility_configured: self
                .schema_visibility_configured
                .contains(&active_conn_id),
            hidden_databases: self.hidden_databases_by_conn.get(&active_conn_id),
        };
        collect_explorer_items_for_folder(
            &nav_ctx,
            node,
            parent_path,
            parent_key,
            filtering,
            schema_filter,
            out,
        );
    }

    pub(super) fn visible_explorer_items(
        &self,
        cx: &App,
    ) -> Vec<(String, Option<String>, bool, bool, ExplorerNavAction)> {
        let schema_filter = self
            .schema_filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtering = !schema_filter.is_empty();
        let root_folder = build_conn_folder_tree(
            &self.connection_folders,
            self.connections
                .iter()
                .enumerate()
                .map(|(idx, entry)| (idx, entry.is_demo, entry.config.folder.as_deref())),
            self.show_demo_connection,
        );
        let mut items = Vec::new();
        self.collect_visible_explorer_items_for_folder(
            &root_folder,
            "",
            None,
            filtering,
            &schema_filter,
            &mut items,
        );
        items
    }

    pub(super) fn explorer_move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.visible_explorer_items(cx);
        if items.is_empty() {
            return;
        }
        let next_idx = match self
            .selected_explorer_node
            .as_deref()
            .and_then(|sel| items.iter().position(|(k, ..)| k == sel))
        {
            Some(cur) => {
                if delta < 0 {
                    cur.saturating_sub((-delta) as usize)
                } else {
                    (cur + delta as usize).min(items.len() - 1)
                }
            }
            None => 0,
        };
        self.selected_explorer_node = Some(items[next_idx].0.clone());
        cx.notify();
    }

    pub(super) fn explorer_expand_or_descend(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.visible_explorer_items(cx);
        let Some(idx) = self
            .selected_explorer_node
            .as_deref()
            .and_then(|sel| items.iter().position(|(k, ..)| k == sel))
        else {
            if let Some(first) = items.first() {
                self.selected_explorer_node = Some(first.0.clone());
                cx.notify();
            }
            return;
        };
        let (key, _, is_expandable, is_expanded, action) = items[idx].clone();
        if !is_expandable {
            return;
        }
        if is_expanded {
            if let Some(next) = items.get(idx + 1)
                && next.1.as_deref() == Some(key.as_str())
            {
                self.selected_explorer_node = Some(next.0.clone());
                cx.notify();
            }
            return;
        }
        match action {
            ExplorerNavAction::Folder(collapsed_key) => {
                self.expanded_tables.remove(&collapsed_key);
                cx.notify();
            }
            ExplorerNavAction::Connection(id, collapsed_key) => {
                self.expanded_tables.remove(&collapsed_key);
                if self.active_connection_id != id {
                    self.switch_connection(id, window, cx);
                } else {
                    cx.notify();
                }
            }
            ExplorerNavAction::Database(db_name, is_active_db) => {
                let db_key = format!("db:{db_name}");
                if is_active_db {
                    self.expanded_tables.insert(db_key);
                    cx.notify();
                } else {
                    self.switch_active_database(db_name, cx);
                }
            }
            ExplorerNavAction::Table(tbl) => {
                let qname = tbl.qualified_name();
                self.expanded_tables.insert(format!("tbl:{qname}"));
                self.expanded_tables.insert(format!("tbl:{qname}:cols"));
                cx.notify();
            }
            ExplorerNavAction::ToggleKey(k) => {
                self.expanded_tables.insert(k);
                cx.notify();
            }
        }
    }

    pub(super) fn explorer_collapse_or_ascend(&mut self, cx: &mut Context<Self>) {
        let items = self.visible_explorer_items(cx);
        let Some(idx) = self
            .selected_explorer_node
            .as_deref()
            .and_then(|sel| items.iter().position(|(k, ..)| k == sel))
        else {
            return;
        };
        let (_, parent_key, _, is_expanded, action) = items[idx].clone();
        if is_expanded {
            match action {
                ExplorerNavAction::Folder(collapsed_key)
                | ExplorerNavAction::Connection(_, collapsed_key) => {
                    self.expanded_tables.insert(collapsed_key);
                }
                ExplorerNavAction::Database(db_name, _) => {
                    self.expanded_tables.remove(&format!("db:{db_name}"));
                }
                ExplorerNavAction::Table(tbl) => {
                    self.expanded_tables
                        .remove(&format!("tbl:{}", tbl.qualified_name()));
                }
                ExplorerNavAction::ToggleKey(k) => {
                    self.expanded_tables.remove(&k);
                }
            }
            cx.notify();
        } else if let Some(parent) = parent_key {
            self.selected_explorer_node = Some(parent);
            cx.notify();
        }
    }

    pub(super) fn explorer_activate_selected(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.visible_explorer_items(cx);
        let Some(idx) = self
            .selected_explorer_node
            .as_deref()
            .and_then(|sel| items.iter().position(|(k, ..)| k == sel))
        else {
            return;
        };
        match items[idx].4.clone() {
            ExplorerNavAction::Table(table) => {
                self.quick_select_table_into_result(&table, cx);
            }
            ExplorerNavAction::Connection(id, collapsed_key) => {
                if self.active_connection_id != id {
                    self.switch_connection(id, window, cx);
                    self.expanded_tables.insert(collapsed_key);
                }
                cx.notify();
            }
            ExplorerNavAction::Database(db_name, is_active_db) if !is_active_db => {
                self.switch_active_database(db_name, cx);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_conn_folder_contents(
        &self,
        node: &ConnFolderNode,
        parent_path: &str,
        filtering: bool,
        schema_filter: &str,
        tokens: &DataGripTokens,
        active_subtree_opt: &mut Option<Div>,
        out: &mut Div,
        cx: &mut Context<Self>,
    ) {
        let conn_names: Vec<&str> = self
            .connections
            .iter()
            .map(|c| c.config.name.as_str())
            .collect();
        let active_idx = self
            .connections
            .iter()
            .position(|c| c.config.id == self.active_connection_id);
        // 1. Render nested real folders first (alphabetically)
        for (folder_name, child_node) in &node.subfolders {
            if filtering
                && !folder_matches_explorer_filter(
                    child_node,
                    folder_name,
                    &conn_names,
                    active_idx,
                    schema_filter,
                )
            {
                continue;
            }
            let full_path = if parent_path.is_empty() {
                folder_name.clone()
            } else {
                format!("{parent_path}/{folder_name}")
            };
            let collapsed_key = conn_folder_collapsed_key(&full_path);
            let is_expanded = filtering || !self.expanded_tables.contains(&collapsed_key);
            let collapsed_key_toggle = collapsed_key.clone();
            let drag_path = full_path.clone();
            let drag_name = folder_name.clone();
            let drop_target = full_path.clone();
            let ctx_folder_path = full_path.clone();
            let total_count = child_node.total_connections();

            let folder_sel_key = format!("conn-folder:{full_path}");
            let folder_selected =
                self.selected_explorer_node.as_deref() == Some(folder_sel_key.as_str());
            let folder_sel_row = folder_sel_key.clone();
            let folder_sel_chev = folder_sel_key.clone();
            let mut folder_block = v_flex().w_full().gap_0p5().child(
                div()
                    .id(SharedString::from(format!("conn-folder-{full_path}")))
                    .w_full()
                    .h(px(24.))
                    .px_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().transparent)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .when(folder_selected, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                            ws.active_popover = Some(ActivePopover::FolderContext(
                                ctx_folder_path.clone(),
                                ev.position,
                            ));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_drag(
                        ExplorerDragItem::Folder {
                            path: drag_path,
                            name: drag_name,
                        },
                        |item, _pos, _window, cx| {
                            let label = match item {
                                ExplorerDragItem::Folder { name, .. } => name.clone(),
                                ExplorerDragItem::Connections { label, .. } => label.clone(),
                            };
                            cx.new(|_| ExplorerDragGhost {
                                label,
                                engine: None,
                            })
                        },
                    )
                    .drag_over::<ExplorerDragItem>(|style, _, _, cx| {
                        style
                            .bg(cx.theme().primary.opacity(0.16))
                            .border_color(cx.theme().primary)
                    })
                    .on_drop(cx.listener(move |ws, item: &ExplorerDragItem, _, cx| {
                        ws.handle_explorer_drop(item, Some(drop_target.clone()), cx);
                    }))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.sidebar_focus_handle.focus(window, cx);
                        ws.selected_explorer_node = Some(folder_sel_row.clone());
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "chev-folder-{full_path}"
                                            )))
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                cx.stop_propagation();
                                                ws.sidebar_focus_handle.focus(window, cx);
                                                ws.selected_explorer_node =
                                                    Some(folder_sel_chev.clone());
                                                if !ws.expanded_tables.remove(&collapsed_key_toggle)
                                                {
                                                    ws.expanded_tables
                                                        .insert(collapsed_key_toggle.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(render_tree_chevron(
                                                is_expanded,
                                                cx.theme().muted_foreground,
                                            )),
                                    )
                                    .child(render_object_icon(
                                        SchemaObjectIcon::Folder,
                                        13.,
                                        cx.theme().warning_foreground,
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(folder_name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .flex_shrink_0()
                                    .child(format!("{total_count}")),
                            ),
                    ),
            );

            if is_expanded {
                let mut children_box = v_flex()
                    .w_full()
                    .pl_1p5()
                    .gap_0p5()
                    .border_l_1()
                    .border_color(tokens.tree_guide);
                self.render_conn_folder_contents(
                    child_node,
                    &full_path,
                    filtering,
                    schema_filter,
                    tokens,
                    active_subtree_opt,
                    &mut children_box,
                    cx,
                );
                folder_block = folder_block.child(div().w_full().pl_2().child(children_box));
            }

            *out = std::mem::replace(out, v_flex().w_full().gap_0p5()).child(folder_block);
        }

        // 2. Render connections directly inside this folder (or root)
        for &conn_idx in &node.connection_indices {
            let entry = &self.connections[conn_idx];
            let id = entry.config.id;
            let is_active = id == self.active_connection_id;
            let is_connected = entry.driver.is_some();
            let is_demo = entry.is_demo;
            let engine = entry.config.engine();
            let conn_name = entry.config.name.clone();
            if filtering && !conn_matches_explorer_filter(&conn_name, is_active, schema_filter) {
                continue;
            }
            let collapsed_key = format!("conn-collapsed:{id}");
            let is_expanded =
                is_active && (filtering || !self.expanded_tables.contains(&collapsed_key));
            let collapsed_key_toggle = collapsed_key.clone();
            let collapsed_key_row = collapsed_key.clone();
            let conn_sel_key = format!("conn:{id}");
            let conn_selected =
                self.selected_explorer_node.as_deref() == Some(conn_sel_key.as_str());
            let conn_sel_row = conn_sel_key.clone();
            let conn_sel_chev = conn_sel_key.clone();

            let is_connecting_this = self.connecting_connection_id == Some(id);
            let is_loading_dbs_under_conn =
                is_active && is_connected && self.is_loading_schema && self.databases.is_empty();
            let show_conn_expanded = is_expanded || is_connecting_this || is_loading_dbs_under_conn;

            let is_multi_selected = !is_demo && self.selected_connection_ids.contains(&id);
            let is_bulk_highlighted = is_multi_selected && self.selected_connection_ids.len() > 1;
            let drag_name = conn_name.clone();
            let drag_payload = if is_bulk_highlighted {
                let ids: Vec<Uuid> = self
                    .visible_non_demo_connection_ids()
                    .into_iter()
                    .filter(|cid| self.selected_connection_ids.contains(cid))
                    .collect();
                let n = ids.len();
                ExplorerDragItem::Connections {
                    ids,
                    label: format!("Move {n} connections"),
                    engine: None,
                }
            } else {
                ExplorerDragItem::Connections {
                    ids: vec![id],
                    label: drag_name,
                    engine: Some(engine),
                }
            };
            let mut row = div()
                .id(SharedString::from(format!("conn-{id}")))
                .w_full()
                .h(px(24.))
                .px_1p5()
                .rounded_md()
                .cursor_pointer()
                .flex()
                .items_center()
                .when(is_bulk_highlighted, |el| {
                    el.bg(tokens.selection_bg)
                        .border_l_2()
                        .border_color(cx.theme().primary)
                })
                .when(!is_bulk_highlighted && conn_selected, |el| {
                    el.bg(cx.theme().sidebar_accent)
                })
                .hover(|s| s.bg(cx.theme().list_hover))
                .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                    ws.sidebar_focus_handle.focus(window, cx);
                    ws.selected_explorer_node = Some(conn_sel_row.clone());
                    let mods = ev.modifiers();
                    let toggle_mod = if cfg!(target_os = "macos") {
                        mods.platform
                    } else {
                        mods.control
                    };
                    if mods.shift && !is_demo {
                        let visible = ws.visible_non_demo_connection_ids();
                        let range = compute_connection_range_selection(
                            &visible,
                            ws.selection_anchor_conn_id,
                            id,
                        );
                        ws.selected_connection_ids = range.into_iter().collect();
                        if ws.selection_anchor_conn_id.is_none() {
                            ws.selection_anchor_conn_id = Some(id);
                        }
                    } else if toggle_mod && !is_demo {
                        if ws.selected_connection_ids.is_empty()
                            && let Some(anchor) = ws.selection_anchor_conn_id
                            && anchor != id
                        {
                            ws.selected_connection_ids.insert(anchor);
                        }
                        if !ws.selected_connection_ids.remove(&id) {
                            ws.selected_connection_ids.insert(id);
                        }
                        ws.selection_anchor_conn_id = Some(id);
                    } else {
                        ws.selected_connection_ids.clear();
                        if !is_demo {
                            ws.selected_connection_ids.insert(id);
                            ws.selection_anchor_conn_id = Some(id);
                        } else {
                            ws.selection_anchor_conn_id = None;
                        }
                        if !is_active {
                            // Switch active connection without auto-expanding its tree
                            // (only clicking the arrow or pressing Right expands it).
                            ws.switch_connection(id, window, cx);
                            ws.expanded_tables.insert(collapsed_key_row.clone());
                        }
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                        if !ws.selected_connection_ids.contains(&id) {
                            ws.selected_connection_ids.clear();
                            if !is_demo {
                                ws.selected_connection_ids.insert(id);
                                ws.selection_anchor_conn_id = Some(id);
                            }
                        }
                        ws.active_popover = Some(ActivePopover::ConnectionContext(id, ev.position));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );

            if !is_demo {
                row = row.on_drag(drag_payload, |item, _pos, _window, cx| {
                    let (label, eng) = match item {
                        ExplorerDragItem::Connections { label, engine, .. } => {
                            (label.clone(), *engine)
                        }
                        ExplorerDragItem::Folder { name, .. } => (name.clone(), None),
                    };
                    cx.new(|_| ExplorerDragGhost { label, engine: eng })
                });
            }

            let mut conn_node = v_flex().w_full().gap_0p5().child(
                row.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap_1()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("chev-conn-{id}")))
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.sidebar_focus_handle.focus(window, cx);
                                            ws.selected_explorer_node = Some(conn_sel_chev.clone());
                                            if is_active {
                                                if !ws.expanded_tables.remove(&collapsed_key_toggle)
                                                {
                                                    ws.expanded_tables
                                                        .insert(collapsed_key_toggle.clone());
                                                }
                                                cx.notify();
                                            } else {
                                                ws.expanded_tables.remove(&collapsed_key_toggle);
                                                ws.switch_connection(id, window, cx);
                                            }
                                        }))
                                        .child(render_tree_chevron(
                                            show_conn_expanded,
                                            cx.theme().muted_foreground,
                                        )),
                                )
                                .child(render_engine_icon(engine, 14.))
                                .child(
                                    div()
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
                        .child(div().w(px(6.)).h(px(6.)).rounded_full().flex_shrink_0().bg(
                            if is_connected {
                                tokens.run_green
                            } else {
                                cx.theme().muted_foreground.opacity(0.35)
                            },
                        )),
                ),
            );

            if is_connecting_this || is_loading_dbs_under_conn {
                let elapsed = Self::format_elapsed_secs(self.conn_op_started_at);
                conn_node = conn_node.child(
                    div().w_full().pl_2().child(
                        h_flex()
                            .w_full()
                            .pl_1p5()
                            .py_1()
                            .gap_1p5()
                            .items_center()
                            .border_l_1()
                            .border_color(tokens.tree_guide)
                            .child(jb_loader_pill(
                                SharedString::from(format!("conn-sub-loader-{id}")),
                                if is_connecting_this {
                                    format!("Connecting… {elapsed}")
                                } else {
                                    "Loading databases…".to_string()
                                },
                                cx,
                            ))
                            .when(is_connecting_this, |row| {
                                row.child(
                                    div()
                                        .id(SharedString::from(format!("conn-sub-cancel-{id}")))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().danger.opacity(0.16))
                                        .hover(|s| s.bg(cx.theme().danger.opacity(0.28)))
                                        .cursor_pointer()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().danger)
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.cancel_active_conn_op(cx);
                                        }))
                                        .child("Cancel"),
                                )
                            }),
                    ),
                );
            } else if is_expanded {
                let subtree: Option<AnyElement> = if let Some(sub) = active_subtree_opt.take() {
                    Some(sub.into_any_element())
                } else if is_connected {
                    // Multi-connection expansion: render cached schema tree for non-active connected DBs
                    let db_key = entry.cached_active_database.as_deref().unwrap_or("");
                    let cache_map = entry.schema_cache(&self.store);
                    cache_map
                        .get(db_key)
                        .or_else(|| cache_map.get(""))
                        .filter(|s| !s.is_empty())
                        .map(|schemas| {
                            let mut compact = v_flex().w_full().gap_0p5();
                            for sch in schemas.iter().take(20) {
                                let tbl_count = sch
                                    .tables
                                    .iter()
                                    .filter(|t| t.kind == TableKind::Table)
                                    .count();
                                compact = compact.child(
                                    h_flex()
                                        .w_full()
                                        .h(px(21.))
                                        .px_1()
                                        .gap_1p5()
                                        .items_center()
                                        .rounded_sm()
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Schema,
                                            12.,
                                            cx.theme().info,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(sch.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("({tbl_count})")),
                                        ),
                                );
                            }
                            compact.into_any_element()
                        })
                } else {
                    None
                };
                if let Some(sub) = subtree {
                    conn_node = conn_node.child(
                        div().w_full().pl_2().child(
                            div()
                                .w_full()
                                .pl_1p5()
                                .border_l_1()
                                .border_color(tokens.tree_guide)
                                .child(sub),
                        ),
                    );
                }
            }

            *out = std::mem::replace(out, v_flex().w_full().gap_0p5()).child(conn_node);
        }
    }

    /// Table / view rows of one schema folder. Runs of collapsed rows are virtualized so only the
    /// ones on screen are built; expanded tables have variable height and are rendered directly.
    pub(super) fn render_sidebar_table_list(
        &self,
        schema_ix: usize,
        tables: &[(usize, &TableInfo)],
        cx: &mut Context<Self>,
    ) -> Div {
        let mut rows = v_flex().w_full().pl_2().gap_0p5();
        for run in split_table_virtual_runs(tables, &self.expanded_tables) {
            match run {
                TableVirtualRun::Collapsed(run_ixs) => {
                    rows = rows.child(Self::virtual_table_rows(schema_ix, run_ixs, cx));
                }
                TableVirtualRun::Expanded { list_idx, .. } => {
                    let (_, table) = tables[list_idx];
                    rows = rows.child(self.render_sidebar_table_node(table, cx));
                }
            }
        }
        rows
    }

    fn virtual_table_rows(
        schema_ix: usize,
        table_ixs: Vec<usize>,
        cx: &mut Context<Self>,
    ) -> VirtualRows {
        let workspace = cx.entity();
        VirtualRows::new(
            table_ixs.len(),
            px(TREE_ROW_HEIGHT),
            px(2.),
            move |range, _, cx| {
                workspace.update(cx, |ws, cx| {
                    table_ixs[range]
                        .iter()
                        .filter_map(|&ix| ws.schemas.get(schema_ix)?.tables.get(ix))
                        .map(|table| ws.render_sidebar_table_node(table, cx).into_any_element())
                        .collect()
                })
            },
        )
    }

    pub(super) fn render_sidebar_table_node(
        &self,
        table: &TableInfo,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let qname = table.qualified_name();
        let node_key = format!("tbl:{qname}");
        let cols_key = format!("tbl:{qname}:cols");
        let keys_key = format!("tbl:{qname}:keys");
        let idx_key = format!("tbl:{qname}:idx");
        let trg_key = format!("tbl:{qname}:trg");

        let expanded = self.expanded_tables.contains(&node_key);
        let selected = self.selected_explorer_node.as_deref() == Some(node_key.as_str());
        let table_for_dblclick = table.clone();
        let table_for_ctx = table.clone();
        let node_key_toggle = node_key.clone();
        let node_key_row = node_key.clone();
        let node_key_chev = node_key.clone();
        let cols_key_auto = cols_key.clone();

        let active_engine = self.active_engine();

        let mut table_block = v_flex().w_full().child(
            h_flex()
                .id(SharedString::from(format!("tbl-{qname}")))
                .w_full()
                .h(px(TREE_ROW_HEIGHT))
                .px_1p5()
                .rounded_md()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .when(selected, |el| el.bg(cx.theme().sidebar_accent))
                .hover(|s| s.bg(cx.theme().list_hover))
                .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                    ws.sidebar_focus_handle.focus(window, cx);
                    ws.selected_explorer_node = Some(node_key_row.clone());
                    if ev.click_count() >= 2 {
                        ws.quick_select_table_into_result(&table_for_dblclick, cx);
                    } else {
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                        ws.selected_table = Some(table_for_ctx.qualified_name());
                        ws.selected_explorer_node =
                            Some(format!("tbl:{}", table_for_ctx.qualified_name()));
                        ws.active_popover = Some(ActivePopover::TableContext(
                            table_for_ctx.clone(),
                            ev.position,
                        ));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .items_center()
                        .overflow_hidden()
                        .child(
                            div()
                                .id(SharedString::from(format!("chev-tbl-{qname}")))
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    cx.stop_propagation();
                                    ws.sidebar_focus_handle.focus(window, cx);
                                    ws.selected_explorer_node = Some(node_key_chev.clone());
                                    if !ws.expanded_tables.remove(&node_key_toggle) {
                                        ws.expanded_tables.insert(node_key_toggle.clone());
                                        ws.expanded_tables.insert(cols_key_auto.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(render_tree_chevron(expanded, cx.theme().muted_foreground)),
                        )
                        .child(render_object_icon(
                            if table.kind == TableKind::Table {
                                SchemaObjectIcon::Table
                            } else {
                                SchemaObjectIcon::View
                            },
                            12.,
                            if table.kind == TableKind::Table {
                                cx.theme().primary
                            } else {
                                cx.theme().info
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(table.name.clone()),
                        ),
                ),
        );

        if expanded {
            let mut sub = v_flex().w_full().pl_3().pr_1().py_0p5().gap_0p5();

            // Subfolder 1: Columns / Fields
            let cols_folder_label = match active_engine {
                EngineKind::MongoDb | EngineKind::Redis => "Fields",
                _ => "Columns",
            };
            let cols_expanded = self.expanded_tables.contains(&cols_key);
            let cols_selected = self.selected_explorer_node.as_deref() == Some(cols_key.as_str());
            let cols_toggle = cols_key.clone();
            let cols_row = cols_key.clone();
            let cols_chev = cols_key.clone();
            let mut cols_group = v_flex().w_full().child(
                h_flex()
                    .id(SharedString::from(format!("sub-cols-{qname}")))
                    .w_full()
                    .px_1()
                    .py_0p5()
                    .rounded_sm()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(cols_selected, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.sidebar_focus_handle.focus(window, cx);
                        ws.selected_explorer_node = Some(cols_row.clone());
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("chev-cols-{qname}")))
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        cx.stop_propagation();
                                        ws.sidebar_focus_handle.focus(window, cx);
                                        ws.selected_explorer_node = Some(cols_chev.clone());
                                        if !ws.expanded_tables.remove(&cols_toggle) {
                                            ws.expanded_tables.insert(cols_toggle.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(render_tree_chevron(
                                        cols_expanded,
                                        cx.theme().muted_foreground,
                                    )),
                            )
                            .child(render_object_icon(
                                SchemaObjectIcon::Column,
                                10.,
                                cx.theme().muted_foreground,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(cols_folder_label),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{}", table.columns.len())),
                    ),
            );
            if cols_expanded {
                let mut cols_list = v_flex().w_full().pl_3().gap_0p5();
                for col in &table.columns {
                    let is_fk = table.foreign_key_for_column(&col.name).is_some();
                    let col_schema = table.schema.clone();
                    let col_tbl = table.name.clone();
                    let col_name = col.name.clone();
                    cols_list = cols_list.child(
                        h_flex()
                            .id(SharedString::from(format!("col-{qname}-{}", col.name)))
                            .w_full()
                            .px_1()
                            .rounded_sm()
                            .justify_between()
                            .items_center()
                            .gap_1()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                    ws.active_popover = Some(ActivePopover::SchemaNodeContext {
                                        kind: ExplorerNodeMenuKind::Column,
                                        schema: col_schema.clone(),
                                        name: col_name.clone(),
                                        table_name: Some(col_tbl.clone()),
                                        pos: ev.position,
                                    });
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .overflow_hidden()
                                    .when(col.is_primary_key, |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cx.theme().warning)
                                                .child("PK"),
                                        )
                                    })
                                    .when(is_fk, |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cx.theme().info)
                                                .child("FK"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(col.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(col.data_type.to_lowercase()),
                            ),
                    );
                }
                cols_group = cols_group.child(cols_list);
            }
            sub = sub.child(cols_group);

            // Subfolder 2: Keys (Primary + Foreign Keys)
            let pk_cols: Vec<&str> = table
                .columns
                .iter()
                .filter(|c| c.is_primary_key)
                .map(|c| c.name.as_str())
                .collect();
            let key_count = usize::from(!pk_cols.is_empty()) + table.foreign_keys.len();
            if key_count > 0 {
                let keys_expanded = self.expanded_tables.contains(&keys_key);
                let keys_selected =
                    self.selected_explorer_node.as_deref() == Some(keys_key.as_str());
                let keys_toggle = keys_key.clone();
                let keys_row = keys_key.clone();
                let keys_chev = keys_key.clone();
                let mut keys_group = v_flex().w_full().child(
                    h_flex()
                        .id(SharedString::from(format!("sub-keys-{qname}")))
                        .w_full()
                        .px_1()
                        .py_0p5()
                        .rounded_sm()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .when(keys_selected, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.sidebar_focus_handle.focus(window, cx);
                            ws.selected_explorer_node = Some(keys_row.clone());
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("chev-keys-{qname}")))
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.sidebar_focus_handle.focus(window, cx);
                                            ws.selected_explorer_node = Some(keys_chev.clone());
                                            if !ws.expanded_tables.remove(&keys_toggle) {
                                                ws.expanded_tables.insert(keys_toggle.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(render_tree_chevron(
                                            keys_expanded,
                                            cx.theme().muted_foreground,
                                        )),
                                )
                                .child(render_object_icon(
                                    SchemaObjectIcon::Key,
                                    10.,
                                    cx.theme().warning,
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Keys"),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{key_count}")),
                        ),
                );
                if keys_expanded {
                    let mut list = v_flex().w_full().pl_3().gap_0p5();
                    if !pk_cols.is_empty() {
                        list = list.child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(cx.theme().warning)
                                        .child("PK"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(format!("({})", pk_cols.join(", "))),
                                ),
                        );
                    }
                    for fk in &table.foreign_keys {
                        list = list.child(
                            h_flex()
                                .w_full()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(cx.theme().info)
                                        .child("FK"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(format!(
                                            "{} → {}.{}",
                                            fk.column, fk.target_table, fk.target_column
                                        )),
                                ),
                        );
                    }
                    keys_group = keys_group.child(list);
                }
                sub = sub.child(keys_group);
            }

            // Subfolder 3: Indexes
            if !table.indexes.is_empty() {
                let idx_expanded = self.expanded_tables.contains(&idx_key);
                let idx_selected = self.selected_explorer_node.as_deref() == Some(idx_key.as_str());
                let idx_toggle = idx_key.clone();
                let idx_row = idx_key.clone();
                let idx_chev = idx_key.clone();
                let mut idx_group = v_flex().w_full().child(
                    h_flex()
                        .id(SharedString::from(format!("sub-idx-{qname}")))
                        .w_full()
                        .px_1()
                        .py_0p5()
                        .rounded_sm()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .when(idx_selected, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.sidebar_focus_handle.focus(window, cx);
                            ws.selected_explorer_node = Some(idx_row.clone());
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("chev-idx-{qname}")))
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.sidebar_focus_handle.focus(window, cx);
                                            ws.selected_explorer_node = Some(idx_chev.clone());
                                            if !ws.expanded_tables.remove(&idx_toggle) {
                                                ws.expanded_tables.insert(idx_toggle.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(render_tree_chevron(
                                            idx_expanded,
                                            cx.theme().muted_foreground,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Indexes"),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{}", table.indexes.len())),
                        ),
                );
                if idx_expanded {
                    let mut list = v_flex().w_full().pl_3().gap_0p5();
                    for ix in &table.indexes {
                        let badge = if ix.is_primary {
                            "PK"
                        } else if ix.is_unique {
                            "UQ"
                        } else {
                            "IX"
                        };
                        let cols_str = if ix.columns.is_empty() {
                            String::new()
                        } else {
                            format!("({})", ix.columns.join(", "))
                        };
                        let ix_schema = table.schema.clone();
                        let ix_name = ix.name.clone();
                        list = list.child(
                            h_flex()
                                .id(SharedString::from(format!("ix-{qname}-{}", ix.name)))
                                .w_full()
                                .px_1()
                                .py_0p5()
                                .rounded_sm()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener({
                                    let ix_schema = ix_schema.clone();
                                    let ix_name = ix_name.clone();
                                    move |ws, _, window, cx| {
                                        ws.open_object_ddl_modal(
                                            ix_schema.clone(),
                                            ix_name.clone(),
                                            "INDEX".to_string(),
                                            window,
                                            cx,
                                        );
                                    }
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                        ws.active_popover =
                                            Some(ActivePopover::SchemaNodeContext {
                                                kind: ExplorerNodeMenuKind::Index,
                                                schema: ix_schema.clone(),
                                                name: ix_name.clone(),
                                                table_name: None,
                                                pos: ev.position,
                                            });
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .overflow_hidden()
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Index,
                                            10.,
                                            if ix.is_primary {
                                                cx.theme().warning
                                            } else if ix.is_unique {
                                                cx.theme().success
                                            } else {
                                                cx.theme().info
                                            },
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(if ix.is_primary {
                                                    cx.theme().warning
                                                } else if ix.is_unique {
                                                    cx.theme().success
                                                } else {
                                                    cx.theme().info
                                                })
                                                .child(badge),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(ix.name.clone()),
                                        ),
                                )
                                .when(!cols_str.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(cols_str),
                                    )
                                }),
                        );
                    }
                    idx_group = idx_group.child(list);
                }
                sub = sub.child(idx_group);
            }

            // Subfolder 4: Triggers
            if !table.triggers.is_empty() {
                let trg_expanded = self.expanded_tables.contains(&trg_key);
                let trg_selected = self.selected_explorer_node.as_deref() == Some(trg_key.as_str());
                let trg_toggle = trg_key.clone();
                let trg_row = trg_key.clone();
                let trg_chev = trg_key.clone();
                let mut trg_group = v_flex().w_full().child(
                    h_flex()
                        .id(SharedString::from(format!("sub-trg-{qname}")))
                        .w_full()
                        .px_1()
                        .py_0p5()
                        .rounded_sm()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .when(trg_selected, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.sidebar_focus_handle.focus(window, cx);
                            ws.selected_explorer_node = Some(trg_row.clone());
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("chev-trg-{qname}")))
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.sidebar_focus_handle.focus(window, cx);
                                            ws.selected_explorer_node = Some(trg_chev.clone());
                                            if !ws.expanded_tables.remove(&trg_toggle) {
                                                ws.expanded_tables.insert(trg_toggle.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(render_tree_chevron(
                                            trg_expanded,
                                            cx.theme().muted_foreground,
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Triggers"),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{}", table.triggers.len())),
                        ),
                );
                if trg_expanded {
                    let mut list = v_flex().w_full().pl_3().gap_0p5();
                    for trg in &table.triggers {
                        let trg_schema = table.schema.clone();
                        let trg_name = trg.name.clone();
                        let trg_table_name = table.name.clone();
                        list = list.child(
                            h_flex()
                                .id(SharedString::from(format!("trg-{qname}-{}", trg.name)))
                                .w_full()
                                .px_1()
                                .py_0p5()
                                .rounded_sm()
                                .justify_between()
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener({
                                    let trg_schema = trg_schema.clone();
                                    let trg_name = trg_name.clone();
                                    move |ws, _, window, cx| {
                                        ws.open_object_ddl_modal(
                                            trg_schema.clone(),
                                            trg_name.clone(),
                                            "TRIGGER".to_string(),
                                            window,
                                            cx,
                                        );
                                    }
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                        ws.active_popover =
                                            Some(ActivePopover::SchemaNodeContext {
                                                kind: ExplorerNodeMenuKind::Trigger,
                                                schema: trg_schema.clone(),
                                                name: trg_name.clone(),
                                                table_name: Some(trg_table_name.clone()),
                                                pos: ev.position,
                                            });
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .overflow_hidden()
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Trigger,
                                            10.,
                                            cx.theme().warning,
                                        ))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(trg.name.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(format!("{} {}", trg.timing, trg.event)),
                                ),
                        );
                    }
                    trg_group = trg_group.child(list);
                }
                sub = sub.child(trg_group);
            }

            table_block = table_block.child(sub);
        }

        table_block
    }

    pub(super) fn render_schema_dropdown(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_w = px(250.);
        let origin =
            clamp_popover_origin(point(pos.x, pos.y + px(14.)), menu_w, px(360.), viewport);
        let menu_left = origin.x;
        let menu_top = origin.y.max(px(44.));

        let all_selected = self.active_schema.is_none();
        let mut menu = v_flex()
            .id("schema-dropdown-card")
            .absolute()
            .left(menu_left)
            .top(menu_top)
            .w(menu_w)
            .max_h(px(360.))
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
                    .child("ACTIVE SCHEMA (SESSION + EXPLORER)"),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("schema-opt-all")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(all_selected, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.select_active_schema(None, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if all_selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(cx.theme().foreground)
                            .child(format!("All Schemas ({})", self.schemas.len())),
                    )
                    .when(all_selected, |row| {
                        row.child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(cx.theme().primary)
                                .child("✓"),
                        )
                    }),
            );

        for schema in &self.schemas {
            let name = schema.name.clone();
            let is_active = self
                .active_schema
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(&name));
            let obj_summary = format!(
                "{} tbl",
                schema
                    .tables
                    .iter()
                    .filter(|t| t.kind == TableKind::Table)
                    .count()
            );
            let name_for_click = name.clone();
            let name_for_vis = name.clone();
            let is_hidden = self.is_schema_hidden(self.active_connection_id, &name);
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("schema-opt-{name}")))
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.select_active_schema(Some(name_for_click.clone()), cx);
                    }))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .overflow_hidden()
                            .child(
                                div()
                                    .id(SharedString::from(format!("schema-vis-{name}")))
                                    .text_xs()
                                    .text_color(if is_hidden {
                                        cx.theme().muted_foreground
                                    } else {
                                        cx.theme().primary
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |ws, _, _, cx| {
                                            ws.toggle_schema_visibility(name_for_vis.clone(), cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(if is_hidden { "☐" } else { "☑" }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_hidden {
                                        cx.theme().muted_foreground
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .truncate()
                                    .child(name),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(obj_summary),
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

        div()
            .id("schema-dropdown-backdrop")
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

    pub(super) fn render_database_dropdown(
        &self,
        pos: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_w = px(250.);
        let origin =
            clamp_popover_origin(point(pos.x, pos.y + px(14.)), menu_w, px(360.), viewport);
        let menu_left = origin.x;
        let menu_top = origin.y.max(px(44.));

        let visible_dbs: Vec<&String> = self
            .databases
            .iter()
            .filter(|db| !self.is_database_hidden(self.active_connection_id, db))
            .collect();
        let mut menu = v_flex()
            .id("database-dropdown-card")
            .absolute()
            .left(menu_left)
            .top(menu_top)
            .w(menu_w)
            .max_h(px(360.))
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
                    .child(format!("DATABASES ({})", visible_dbs.len())),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));

        for db in visible_dbs {
            let db_name = db.clone();
            let is_active = self.active_database.as_deref() == Some(db.as_str());
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("db-opt-{db}")))
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.switch_active_database(db_name.clone(), cx);
                    }))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .overflow_hidden()
                            .child(render_object_icon(
                                SchemaObjectIcon::Database,
                                12.,
                                cx.theme().primary,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(db.clone()),
                            ),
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
            );
        }

        div()
            .id("database-dropdown-backdrop")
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
}

#[cfg(test)]
mod tests {
    use super::{
        ExplorerNavContext, TableVirtualRun, build_conn_folder_tree,
        collect_explorer_items_for_folder, conn_folder_collapsed_key, conn_matches_explorer_filter,
        explorer_view_matches_filter, folder_matches_explorer_filter,
        resolve_table_for_select_in_schemas, split_table_virtual_runs,
    };
    use crate::workspace::{ExplorerNavAction, OpenGripWorkspace};
    use opengrip_core::{
        ColumnInfo, EngineKind, IndexInfo, RoutineInfo, SchemaInfo, SequenceInfo, TableInfo,
        TableKind, TriggerInfo,
    };
    use std::collections::HashSet;
    use std::prelude::v1::test;
    use uuid::Uuid;

    fn sample_table(schema: &str, name: &str, kind: TableKind) -> TableInfo {
        TableInfo {
            schema: schema.to_string(),
            name: name.to_string(),
            kind,
            columns: vec![ColumnInfo {
                name: "id".to_string(),
                data_type: "INTEGER".to_string(),
                nullable: false,
                default_value: None,
                is_primary_key: true,
                comment: None,
                enum_values: Vec::new(),
            }],
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        }
    }

    #[test]
    fn system_schema_name_detection_covers_system_and_user_schemas() {
        for sys in [
            "pg_catalog",
            "PG_CATALOG",
            "information_schema",
            "Information_Schema",
            "mysql",
            "performance_schema",
            "sys",
            "system",
            "pg_toast",
            "pg_toast_temp_1",
            "pg_temp_3",
            "PG_TEMP_9",
        ] {
            assert!(
                OpenGripWorkspace::is_system_schema_name(sys),
                "expected '{sys}' to be recognized as system schema"
            );
        }
        for normal in [
            "public",
            "main",
            "analytics",
            "sales",
            "pg_custom",
            "sys_app",
        ] {
            assert!(
                !OpenGripWorkspace::is_system_schema_name(normal),
                "expected '{normal}' to be recognized as user schema"
            );
        }
    }

    #[test]
    fn resolve_table_for_select_matches_case_insensitively_and_skips_views() {
        let schemas = vec![
            SchemaInfo {
                name: "public".into(),
                tables: vec![
                    sample_table("public", "Users", TableKind::Table),
                    sample_table("public", "active_users", TableKind::View),
                ]
                .into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
            SchemaInfo {
                name: "billing".into(),
                tables: vec![sample_table("billing", "Users", TableKind::Table)].into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
        ];

        // Case-insensitive table match without schema
        let hit = resolve_table_for_select_in_schemas(
            &schemas,
            "SELECT * FROM users",
            EngineKind::Postgres,
        )
        .expect("should resolve users table");
        assert_eq!(hit.schema, "public");
        assert_eq!(hit.name, "Users");

        // Case-insensitive schema + table match
        let hit_billing = resolve_table_for_select_in_schemas(
            &schemas,
            "SELECT id FROM BILLING.USERS",
            EngineKind::Postgres,
        )
        .expect("should resolve billing.Users");
        assert_eq!(hit_billing.schema, "billing");
        assert_eq!(hit_billing.name, "Users");

        // Views are not returned as editable tables
        assert!(
            resolve_table_for_select_in_schemas(
                &schemas,
                "SELECT * FROM active_users",
                EngineKind::Postgres
            )
            .is_none()
        );

        // Multi-table JOIN does not resolve to a single table
        assert!(
            resolve_table_for_select_in_schemas(
                &schemas,
                "SELECT * FROM users u JOIN billing.users b ON u.id = b.id",
                EngineKind::Postgres
            )
            .is_none()
        );
    }

    #[test]
    fn build_conn_folder_tree_handles_empty_folders_nesting_and_demo_visibility() {
        let folders = vec![
            "Cloud/AWS/Prod".to_string(),
            "  / Empty /  ".to_string(),
            " / ".to_string(),
        ];
        let entries = [
            (0, true, None),
            (1, false, Some("Cloud/AWS")),
            (2, false, Some("Cloud / AWS / Prod")),
            (3, false, None),
        ];

        let tree_with_demo = build_conn_folder_tree(&folders, entries, true);
        assert_eq!(tree_with_demo.connection_indices, vec![0, 3]);
        assert!(tree_with_demo.subfolders.contains_key("Empty"));
        assert_eq!(tree_with_demo.subfolders["Empty"].total_connections(), 0);
        let cloud = &tree_with_demo.subfolders["Cloud"];
        let aws = &cloud.subfolders["AWS"];
        assert_eq!(aws.connection_indices, vec![1]);
        assert_eq!(aws.subfolders["Prod"].connection_indices, vec![2]);
        assert_eq!(tree_with_demo.total_connections(), 4);

        let tree_without_demo = build_conn_folder_tree(&folders, entries, false);
        assert_eq!(tree_without_demo.connection_indices, vec![3]);
        assert_eq!(tree_without_demo.total_connections(), 3);
    }

    #[test]
    fn split_table_virtual_runs_batches_collapsed_and_isolates_expanded() {
        let t0 = sample_table("main", "alpha", TableKind::Table);
        let t1 = sample_table("main", "beta", TableKind::Table);
        let t2 = sample_table("main", "gamma", TableKind::Table);
        let t3 = sample_table("main", "delta", TableKind::Table);
        let tables = vec![(0, &t0), (2, &t1), (5, &t2), (9, &t3)];

        // All collapsed -> single virtual run
        let empty = HashSet::new();
        assert_eq!(
            split_table_virtual_runs(&tables, &empty),
            vec![TableVirtualRun::Collapsed(vec![0, 2, 5, 9])]
        );

        // Middle item expanded -> collapsed, expanded, collapsed
        let mut expanded = HashSet::new();
        expanded.insert(format!("tbl:{}", t1.qualified_name()));
        assert_eq!(
            split_table_virtual_runs(&tables, &expanded),
            vec![
                TableVirtualRun::Collapsed(vec![0]),
                TableVirtualRun::Expanded {
                    list_idx: 1,
                    table_ix: 2,
                },
                TableVirtualRun::Collapsed(vec![5, 9]),
            ]
        );

        // First & last expanded -> expanded, collapsed, expanded
        let mut edges = HashSet::new();
        edges.insert(format!("tbl:{}", t0.qualified_name()));
        edges.insert(format!("tbl:{}", t3.qualified_name()));
        assert_eq!(
            split_table_virtual_runs(&tables, &edges),
            vec![
                TableVirtualRun::Expanded {
                    list_idx: 0,
                    table_ix: 0,
                },
                TableVirtualRun::Collapsed(vec![2, 5]),
                TableVirtualRun::Expanded {
                    list_idx: 3,
                    table_ix: 9,
                },
            ]
        );
    }

    #[test]
    fn folder_collapse_key_regression_hides_children_when_collapsed() {
        let conn_a = Uuid::new_v4();
        let conn_b = Uuid::new_v4();
        let connection_ids = vec![conn_a, conn_b];
        let folders = vec!["Prod/EU".to_string()];
        let root =
            build_conn_folder_tree(&folders, [(0, false, Some("Prod")), (1, false, None)], true);

        // Regression test: collapsing via `conn-folder-collapsed:Prod` (as render_conn_folder_contents
        // and submit_new_folder_modal do) must collapse the folder in collect_explorer_items_for_folder
        // and return the exact same key in ExplorerNavAction::Folder.
        let mut expanded_tables = HashSet::new();
        expanded_tables.insert(conn_folder_collapsed_key("Prod"));

        let ctx = ExplorerNavContext {
            connection_ids: &connection_ids,
            active_connection_id: conn_b,
            expanded_tables: &expanded_tables,
            schemas: &[],
            databases: &[],
            active_database: None,
            hidden_schemas: None,
            schema_visibility_configured: false,
            hidden_databases: None,
        };

        let mut items = Vec::new();
        collect_explorer_items_for_folder(&ctx, &root, "", None, false, "", &mut items);

        // Prod is collapsed so neither Prod/EU nor conn_a appear; only Prod and root conn_b appear.
        let keys: Vec<&str> = items.iter().map(|(k, ..)| k.as_str()).collect();
        assert_eq!(keys, vec!["conn-folder:Prod", &format!("conn:{conn_b}")]);
        assert!(!items[0].3, "Prod folder should report is_expanded=false");
        match &items[0].4 {
            ExplorerNavAction::Folder(key) => {
                assert_eq!(key, "conn-folder-collapsed:Prod");
            }
            _ => panic!("expected ExplorerNavAction::Folder"),
        }

        // When filtering is active, collapsed folders expand automatically to reveal matching children.
        let mut filtered_items = Vec::new();
        collect_explorer_items_for_folder(&ctx, &root, "", None, true, "eu", &mut filtered_items);
        let filtered_keys: Vec<&str> = filtered_items.iter().map(|(k, ..)| k.as_str()).collect();
        assert!(filtered_keys.contains(&"conn-folder:Prod/EU"));
        assert!(filtered_keys.contains(&format!("conn:{conn_a}").as_str()));
    }

    #[test]
    fn collect_explorer_items_flattens_active_db_schema_tables_and_metadata() {
        let conn_id = Uuid::new_v4();
        let connection_ids = vec![conn_id];
        let root = build_conn_folder_tree(&[], [(0, false, None)], true);

        let mut orders = sample_table("public", "orders", TableKind::Table);
        orders.indexes.push(IndexInfo {
            name: "idx_orders_id".into(),
            columns: vec!["id".into()],
            is_unique: true,
            is_primary: true,
        });
        orders.triggers.push(TriggerInfo {
            name: "trg_orders".into(),
            timing: "AFTER".into(),
            event: "INSERT".into(),
        });
        let schemas = vec![
            SchemaInfo {
                name: "pg_catalog".into(),
                tables: vec![sample_table("pg_catalog", "pg_class", TableKind::Table)].into(),
                routines: vec![].into(),
                sequences: vec![].into(),
            },
            SchemaInfo {
                name: "public".into(),
                tables: vec![
                    orders.clone(),
                    sample_table("public", "v_orders", TableKind::View),
                ]
                .into(),
                routines: vec![RoutineInfo {
                    name: "calc_total".into(),
                    kind: "FUNCTION".into(),
                    return_type: Some("numeric".into()),
                    arguments: String::new(),
                }]
                .into(),
                sequences: vec![SequenceInfo {
                    name: "orders_seq".into(),
                }]
                .into(),
            },
        ];

        let mut expanded_tables = HashSet::new();
        expanded_tables.insert("db:app".into());
        expanded_tables.insert("schema:public".into());
        expanded_tables.insert("folder:public:tables".into());
        expanded_tables.insert(format!("tbl:{}", orders.qualified_name()));

        let databases = vec!["app".to_string(), "hidden_db".to_string()];
        let hidden_dbs = HashSet::from(["hidden_db".to_string()]);

        let ctx = ExplorerNavContext {
            connection_ids: &connection_ids,
            active_connection_id: conn_id,
            expanded_tables: &expanded_tables,
            schemas: &schemas,
            databases: &databases,
            active_database: Some("app"),
            hidden_schemas: None,
            schema_visibility_configured: false,
            hidden_databases: Some(&hidden_dbs),
        };

        let mut items = Vec::new();
        collect_explorer_items_for_folder(&ctx, &root, "", None, false, "", &mut items);

        let keys: Vec<&str> = items.iter().map(|(k, ..)| k.as_str()).collect();
        // pg_catalog is hidden by default, hidden_db is hidden via hidden_databases.
        assert!(!keys.iter().any(|k| k.contains("pg_catalog")));
        assert!(!keys.iter().any(|k| k.contains("hidden_db")));
        assert!(keys.contains(&"db:app"));
        assert!(keys.contains(&"schema:public"));
        assert!(keys.contains(&"folder:public:tables"));
        assert!(keys.contains(&"tbl:public.orders"));
        assert!(keys.contains(&"tbl:public.orders:cols"));
        assert!(keys.contains(&"tbl:public.orders:keys"));
        assert!(keys.contains(&"tbl:public.orders:idx"));
        assert!(keys.contains(&"tbl:public.orders:trg"));
        assert!(keys.contains(&"folder:public:views"));
        assert!(keys.contains(&"folder:public:routines"));
        assert!(keys.contains(&"folder:public:sequences"));
    }

    #[test]
    fn explorer_filter_matches_connection_names_folders_and_view_columns() {
        let view = TableInfo {
            schema: "public".into(),
            name: "active_orders".into(),
            kind: TableKind::View,
            columns: vec![ColumnInfo {
                name: "customer_email".into(),
                data_type: "text".into(),
                nullable: true,
                is_primary_key: false,
                default_value: None,
                comment: None,
                enum_values: Vec::new(),
            }],
            foreign_keys: Vec::new(),
            indexes: Vec::new(),
            triggers: Vec::new(),
            row_estimate: None,
            comment: None,
            check_constraints: Vec::new(),
        };
        assert!(explorer_view_matches_filter(&view, "active"));
        assert!(explorer_view_matches_filter(&view, "email"));
        assert!(!explorer_view_matches_filter(&view, "invoice"));

        assert!(conn_matches_explorer_filter(
            "Prod Analytics",
            false,
            "prod"
        ));
        assert!(conn_matches_explorer_filter("Local", true, "missing"));
        assert!(!conn_matches_explorer_filter("Staging", false, "prod"));

        let tree = build_conn_folder_tree(
            &["Cloud/AWS".to_string(), "Empty".to_string()],
            [(0, false, Some("Cloud/AWS")), (1, false, None)],
            false,
        );
        let names = ["Prod DB", "Staging DB"];
        let cloud = tree.subfolders.get("Cloud").unwrap();
        assert!(folder_matches_explorer_filter(
            cloud, "Cloud", &names, None, "prod"
        ));
        assert!(folder_matches_explorer_filter(
            cloud, "Cloud", &names, None, "aws"
        ));
        assert!(!folder_matches_explorer_filter(
            cloud, "Cloud", &names, None, "staging"
        ));
    }
}
