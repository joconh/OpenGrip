use crate::palette::{PaletteAction, PaletteItem, build_palette_items};
use crate::runtime;
use crate::tabs::{QueryTab, StatementResult, TabKind};
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Editor, Input, InputEvent, InputState};
use gpui_kit::component::table::DataTable;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, ThemeMode, h_flex, h_resizable, resizable_panel, v_flex,
    v_resizable,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_core::{
    ConnectionConfig, ConnectionTarget, DatabaseDriver, EngineKind, EnvironmentTag, SchemaInfo,
    SshAuth, SshTunnelConfig, SslMode, TableInfo,
};
use opengrip_sql::{SafetyWarning, analyze_sql, split_statements, statement_at_offset};
use opengrip_storage::{
    NewHistoryEntry, QueryHistoryEntry, SavedScript, WorkspaceStore, default_scripts_dir,
    list_scripts, read_script, write_script,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

const DEFAULT_MAX_ROWS: usize = 5_000;
const SCRIPTS_DIR_SETTING_KEY: &str = "scripts_dir";

const DEMO_INITIAL_SQL: &str = r#"-- Welcome to OpenGrip v0.3!
-- Cmd+Enter runs the statement under cursor (or selection).
-- Cmd+Shift+Enter runs the entire script with multi-result tabs.
-- Press Cmd+K for the Command Palette, Cmd+T for a new tab, Cmd+S to save as .sql.
SELECT
    o.name AS organization,
    p.slug AS project,
    p.language,
    p.monthly_requests,
    p.p99_latency_ms,
    COUNT(d.id) AS deployments
FROM projects p
JOIN organizations o ON o.id = p.org_id
LEFT JOIN deployments d ON d.project_id = p.id
GROUP BY p.id
ORDER BY p.monthly_requests DESC;

SELECT
    role,
    COUNT(*) AS member_count
FROM users
GROUP BY role
ORDER BY member_count DESC;
"#;

actions!(
    opengrip,
    [
        RunQuery,
        RunScript,
        CancelQuery,
        TogglePalette,
        ToggleConnect,
        NewTab,
        CloseTab,
        SaveScript,
        RefreshSchema,
        DismissOverlay,
        PaletteUp,
        PaletteDown,
        PaletteConfirm,
        Quit
    ]
);

#[derive(Clone)]
struct ConnectionEntry {
    config: ConnectionConfig,
    driver: Option<Arc<dyn DatabaseDriver>>,
    is_demo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectFormEngine {
    Postgres,
    Sqlite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BottomTab {
    Results,
    History,
}

pub struct OpenGripWorkspace {
    focus_handle: FocusHandle,
    store: Arc<WorkspaceStore>,
    connections: Vec<ConnectionEntry>,
    active_connection_id: Uuid,
    schemas: Vec<SchemaInfo>,
    expanded_tables: HashSet<String>,
    selected_table: Option<String>,

    scripts_dir: PathBuf,
    saved_scripts: Vec<SavedScript>,

    tabs: Vec<QueryTab>,
    active_tab_idx: usize,
    next_console_num: usize,

    status_notice: Option<String>,
    bottom_tab: BottomTab,
    history_entries: Vec<QueryHistoryEntry>,
    history_search_input: Entity<InputState>,

    show_palette: bool,
    palette_input: Entity<InputState>,
    palette_items: Vec<PaletteItem>,
    palette_selected: usize,

    show_connect_panel: bool,
    connect_engine: ConnectFormEngine,
    connect_read_only: bool,
    connect_save: bool,
    connect_env: EnvironmentTag,
    connect_ssl: SslMode,
    connect_use_ssh: bool,
    connect_ssh_use_agent: bool,
    connect_name_input: Entity<InputState>,
    connect_folder_input: Entity<InputState>,
    connect_uri_input: Entity<InputState>,
    connect_ssh_host_input: Entity<InputState>,
    connect_ssh_user_input: Entity<InputState>,
    connect_ssh_key_input: Entity<InputState>,
    connect_error: Option<String>,
    is_connecting: bool,

    is_dark: bool,
    _subscriptions: Vec<Subscription>,
}

impl OpenGripWorkspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = Arc::new(
            WorkspaceStore::open_default().unwrap_or_else(|err| {
                tracing::warn!("Falling back to in-memory WorkspaceStore: {err}");
                WorkspaceStore::open_in_memory().expect("In-memory workspace store must open")
            }),
        );

        let scripts_dir = store
            .get_setting(SCRIPTS_DIR_SETTING_KEY)
            .ok()
            .flatten()
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| {
                default_scripts_dir().unwrap_or_else(|_| PathBuf::from("/tmp/opengrip-scripts"))
            });
        let saved_scripts = list_scripts(&scripts_dir).unwrap_or_default();

        let demo_config = ConnectionConfig::demo_sqlite();
        let demo_id = demo_config.id;
        let demo_driver = opengrip_drivers::connect_demo()
            .expect("Built-in SQLite demo database must initialize");

        let mut connections = vec![ConnectionEntry {
            config: demo_config,
            driver: Some(demo_driver),
            is_demo: true,
        }];

        if let Ok(saved) = store.list_connections() {
            for cfg in saved {
                connections.push(ConnectionEntry {
                    config: cfg,
                    driver: None,
                    is_demo: false,
                });
            }
        }

        let history_entries = store.list_history(None, 100).unwrap_or_default();

        let first_tab = QueryTab::new(
            "console-1.sql",
            TabKind::Console,
            demo_id,
            DEMO_INITIAL_SQL,
            None,
            window,
            cx,
        );

        let history_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter history by SQL or connection...")
        });
        let palette_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Jump to table, connection, script, or command...")
        });

        let connect_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Connection name (e.g. Prod Postgres)")
                .default_value("Local Postgres")
        });
        let connect_folder_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Folder (optional)"));
        let connect_uri_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("postgres://user:pass@localhost:5432/postgres?sslmode=prefer")
                .default_value("postgres://postgres@localhost:5432/postgres")
        });
        let connect_ssh_host_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("bastion.example.com:22"));
        let connect_ssh_user_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("SSH username")
                .default_value(std::env::var("USER").unwrap_or_else(|_| "ubuntu".to_string()))
        });
        let connect_ssh_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("~/.ssh/id_ed25519")
                .default_value("~/.ssh/id_ed25519")
        });

        let hist_sub = cx.subscribe(&history_search_input, |ws, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                ws.reload_history(cx);
            }
        });
        let pal_sub = cx.subscribe_in(
            &palette_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => ws.refresh_palette_items(cx),
                InputEvent::PressEnter { .. } => ws.confirm_palette_selection(window, cx),
                _ => {}
            },
        );

        let saved_count = connections.len().saturating_sub(1);
        let init_notice = if saved_count > 0 {
            format!("Ready — Demo SQLite · {saved_count} saved connection(s) · ⌘K Palette")
        } else {
            "Ready — Demo SQLite active · Press ⌘K for Command Palette".to_string()
        };

        let mut workspace = Self {
            focus_handle: cx.focus_handle(),
            store,
            connections,
            active_connection_id: demo_id,
            schemas: Vec::new(),
            expanded_tables: HashSet::new(),
            selected_table: None,
            scripts_dir,
            saved_scripts,
            tabs: vec![first_tab],
            active_tab_idx: 0,
            next_console_num: 2,
            status_notice: Some(init_notice),
            bottom_tab: BottomTab::Results,
            history_entries,
            history_search_input,
            show_palette: false,
            palette_input,
            palette_items: Vec::new(),
            palette_selected: 0,
            show_connect_panel: false,
            connect_engine: ConnectFormEngine::Postgres,
            connect_read_only: false,
            connect_save: true,
            connect_env: EnvironmentTag::Development,
            connect_ssl: SslMode::Prefer,
            connect_use_ssh: false,
            connect_ssh_use_agent: false,
            connect_name_input,
            connect_folder_input,
            connect_uri_input,
            connect_ssh_host_input,
            connect_ssh_user_input,
            connect_ssh_key_input,
            connect_error: None,
            is_connecting: false,
            is_dark: true,
            _subscriptions: vec![hist_sub, pal_sub],
        };

        workspace.refresh_schema(cx);
        workspace.run_active_tab_smart(cx);
        workspace
    }

    fn active_tab(&self) -> &QueryTab {
        &self.tabs[self.active_tab_idx]
    }

    fn active_tab_mut(&mut self) -> &mut QueryTab {
        &mut self.tabs[self.active_tab_idx]
    }

    fn tab_idx_by_id(&self, tab_id: Uuid) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab_id)
    }

    fn connection_by_id(&self, id: Uuid) -> Option<&ConnectionEntry> {
        self.connections.iter().find(|c| c.config.id == id)
    }

    fn active_entry(&self) -> Option<&ConnectionEntry> {
        self.connection_by_id(self.active_connection_id)
    }

    fn active_driver(&self) -> Option<Arc<dyn DatabaseDriver>> {
        self.active_entry().and_then(|c| c.driver.clone())
    }

    fn active_engine(&self) -> EngineKind {
        self.active_entry()
            .map(|c| c.config.engine())
            .unwrap_or(EngineKind::Sqlite)
    }

    fn reload_scripts(&mut self, cx: &mut Context<Self>) {
        self.saved_scripts = list_scripts(&self.scripts_dir).unwrap_or_default();
        cx.notify();
    }

    fn reload_history(&mut self, cx: &mut Context<Self>) {
        let query = self.history_search_input.read(cx).value().to_string();
        let filter = (!query.trim().is_empty()).then_some(query.as_str());
        if let Ok(entries) = self.store.list_history(filter, 100) {
            self.history_entries = entries;
        }
        cx.notify();
    }

    fn refresh_palette_items(&mut self, cx: &mut Context<Self>) {
        let query = self.palette_input.read(cx).value().to_string();
        let configs: Vec<ConnectionConfig> = self
            .connections
            .iter()
            .map(|c| c.config.clone())
            .collect();
        self.palette_items = build_palette_items(&query, &configs, &self.schemas, &self.saved_scripts);
        self.palette_selected = 0;
        cx.notify();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_palette = true;
        self.palette_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
            inp.focus(window, cx);
        });
        self.refresh_palette_items(cx);
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_palette = false;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn confirm_palette_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.palette_items.get(self.palette_selected).cloned() else {
            return;
        };
        self.close_palette(window, cx);
        self.execute_palette_action(item.action, window, cx);
    }

    fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PaletteAction::PreviewTable(table) => self.preview_table(&table, window, cx),
            PaletteAction::SwitchConnection(id) => self.switch_connection(id, cx),
            PaletteAction::OpenScript(path) => self.open_script_tab(path, window, cx),
            PaletteAction::NewTab => self.new_console_tab(window, cx),
            PaletteAction::RunScript => self.run_active_tab_full_script(cx),
            PaletteAction::SaveScript => self.save_active_tab_script(window, cx),
            PaletteAction::ToggleConnect => {
                self.show_connect_panel = !self.show_connect_panel;
                self.connect_error = None;
                cx.notify();
            }
            PaletteAction::RefreshSchema => self.refresh_schema(cx),
            PaletteAction::ReconnectActive => self.reconnect_active_connection(cx),
            PaletteAction::ShowHistory => {
                self.bottom_tab = BottomTab::History;
                self.reload_history(cx);
            }
            PaletteAction::ToggleTheme => self.toggle_theme(window, cx),
        }
    }

    fn new_console_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = format!("console-{}.sql", self.next_console_num);
        self.next_console_num += 1;
        let tab = QueryTab::new(
            title,
            TabKind::Console,
            self.active_connection_id,
            "-- New SQL console\n",
            None,
            window,
            cx,
        );
        self.tabs.push(tab);
        self.active_tab_idx = self.tabs.len() - 1;
        cx.notify();
    }

    fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return;
        }
        if let Some(cancel) = self.tabs[idx].active_cancel.take() {
            cancel.cancel();
        }
        self.tabs.remove(idx);
        if self.active_tab_idx >= self.tabs.len() {
            self.active_tab_idx = self.tabs.len() - 1;
        }
        let next_conn = self.active_tab().connection_id;
        if next_conn != self.active_connection_id {
            self.active_connection_id = next_conn;
            self.refresh_schema(cx);
        }
        cx.notify();
    }

    fn select_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.active_tab_idx = idx;
        let tab_conn = self.tabs[idx].connection_id;
        if tab_conn != self.active_connection_id {
            self.active_connection_id = tab_conn;
            self.refresh_schema(cx);
        }
        cx.notify();
    }

    fn open_script_tab(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(existing_idx) = self
            .tabs
            .iter()
            .position(|t| t.file_path.as_ref() == Some(&path))
        {
            self.select_tab(existing_idx, cx);
            return;
        }

        match read_script(&path) {
            Ok(contents) => {
                let title = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "script.sql".to_string());
                let tab = QueryTab::new(
                    title,
                    TabKind::Console,
                    self.active_connection_id,
                    contents,
                    Some(path.clone()),
                    window,
                    cx,
                );
                self.tabs.push(tab);
                self.active_tab_idx = self.tabs.len() - 1;
                self.status_notice = Some(format!("Opened {}", path.display()));
                cx.notify();
            }
            Err(err) => {
                self.status_notice = Some(format!("Failed to open script: {err}"));
                cx.notify();
            }
        }
    }

    fn save_active_tab_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab_id = self.active_tab().id;
        let contents = self.active_tab().editor_state.read(cx).value().to_string();
        if let Some(existing_path) = self.active_tab().file_path.clone() {
            match write_script(&existing_path, &contents) {
                Ok(()) => {
                    self.status_notice = Some(format!("Saved {}", existing_path.display()));
                    self.reload_scripts(cx);
                }
                Err(err) => {
                    self.status_notice = Some(format!("Save failed: {err}"));
                    cx.notify();
                }
            }
            return;
        }

        let suggested = self.active_tab().title.clone();
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("sql");
            }
            let write_res = write_script(&path, &contents);
            let _ = this.update(cx, |ws, cx| {
                match write_res {
                    Ok(()) => {
                        if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                            let name = path
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "script.sql".to_string());
                            ws.tabs[idx].title = name;
                            ws.tabs[idx].file_path = Some(path.clone());
                        }
                        ws.status_notice = Some(format!("Saved {}", path.display()));
                        ws.reload_scripts(cx);
                    }
                    Err(err) => {
                        ws.status_notice = Some(format!("Save failed: {err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn choose_scripts_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose SQL Scripts Folder (Git-friendly)".into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.scripts_dir = dir.clone();
                let _ = ws
                    .store
                    .set_setting(SCRIPTS_DIR_SETTING_KEY, &dir.display().to_string());
                ws.status_notice = Some(format!("Scripts folder: {}", dir.display()));
                ws.reload_scripts(cx);
            });
        })
        .detach();
    }

    fn refresh_schema(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            return;
        };
        let target_id = self.active_connection_id;
        let rx = runtime::spawn_db(async move { driver.load_schema().await });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if ws.active_connection_id != target_id {
                    return;
                }
                match outcome {
                    Ok(schemas) => {
                        ws.schemas = schemas;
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

    /// Runs the selected SQL if a selection exists, otherwise runs only the statement under the cursor.
    fn run_active_tab_smart(&mut self, cx: &mut Context<Self>) {
        let (selected, full_sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (
                ed.selected_text().to_string(),
                ed.value().to_string(),
                ed.cursor(),
            )
        };

        let target_sql = if !selected.trim().is_empty() {
            selected.trim().to_string()
        } else {
            statement_at_offset(&full_sql, cursor).to_string()
        };

        if !target_sql.is_empty() {
            self.execute_statements_in_active_tab(vec![target_sql], cx);
        }
    }

    /// Runs every statement in the active tab sequentially, creating multi-result tabs.
    fn run_active_tab_full_script(&mut self, cx: &mut Context<Self>) {
        let full_sql = self.active_tab().editor_state.read(cx).value().to_string();
        let statements: Vec<String> = split_statements(&full_sql)
            .into_iter()
            .map(str::to_string)
            .collect();
        if statements.is_empty() {
            return;
        }
        self.execute_statements_in_active_tab(statements, cx);
    }

    fn execute_statements_in_active_tab(&mut self, statements: Vec<String>, cx: &mut Context<Self>) {
        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            self.active_tab_mut().last_error = Some("No active database connection".to_string());
            cx.notify();
            return;
        };
        let Some(driver) = entry.driver else {
            self.active_tab_mut().last_error =
                Some("Connection is disconnected — click it in the sidebar to connect.".to_string());
            cx.notify();
            return;
        };

        let engine = entry.config.engine();
        let conn_name = entry.config.name.clone();
        let mut combined_warnings = Vec::new();
        let mut any_write = false;
        for sql in &statements {
            let analysis = analyze_sql(sql, engine);
            any_write |= analysis.is_write;
            combined_warnings.extend(analysis.warnings);
        }

        let stmt_count = statements.len();
        {
            let tab = self.active_tab_mut();
            tab.safety_warnings = combined_warnings;
            tab.is_running = true;
            tab.last_error = None;
            tab.active_cancel = driver.cancel_handle();
        }
        self.bottom_tab = BottomTab::Results;
        self.status_notice = Some(if stmt_count > 1 {
            format!("Running {stmt_count} statements...")
        } else {
            "Running query...".to_string()
        });
        cx.notify();

        let rx = runtime::spawn_db(async move {
            let mut outcomes = Vec::with_capacity(statements.len());
            for (idx, sql) in statements.into_iter().enumerate() {
                match driver.execute_query(&sql, DEFAULT_MAX_ROWS).await {
                    Ok(res) => outcomes.push((idx + 1, sql, Ok(res))),
                    Err(err) => {
                        outcomes.push((idx + 1, sql, Err(err.to_string())));
                        break;
                    }
                }
            }
            outcomes
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcomes) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                let mut results = Vec::new();
                let mut total_ms = 0u64;
                let mut err_out: Option<String> = None;

                for (num, sql, res) in outcomes {
                    match res {
                        Ok(qres) => {
                            total_ms += qres.elapsed_ms;
                            let row_count = qres
                                .rows_affected
                                .or_else(|| Some(qres.rows.len() as u64));
                            let _ = ws.store.record_history(&NewHistoryEntry {
                                connection_id: conn_id,
                                connection_name: conn_name.clone(),
                                engine,
                                sql,
                                elapsed_ms: qres.elapsed_ms,
                                row_count,
                                succeeded: true,
                                error_message: None,
                            });
                            let label = if stmt_count == 1 {
                                "Result".to_string()
                            } else {
                                format!("Result {num}")
                            };
                            results.push(StatementResult {
                                label,
                                result: qres,
                            });
                        }
                        Err(err_str) => {
                            let _ = ws.store.record_history(&NewHistoryEntry {
                                connection_id: conn_id,
                                connection_name: conn_name.clone(),
                                engine,
                                sql,
                                elapsed_ms: 0,
                                row_count: None,
                                succeeded: false,
                                error_message: Some(err_str.clone()),
                            });
                            err_out = Some(err_str);
                        }
                    }
                }

                if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                    let tab = &mut ws.tabs[tab_idx];
                    tab.is_running = false;
                    tab.active_cancel = None;
                    tab.last_error = err_out.clone();
                    if !results.is_empty() {
                        tab.results = results;
                        tab.active_result_idx = 0;
                        tab.sync_active_result_to_table(cx);
                    }
                }

                if let Some(err) = err_out {
                    ws.status_notice = Some(format!("Query failed: {err}"));
                } else if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                    let count = ws.tabs[tab_idx].results.len();
                    if count > 1 {
                        ws.status_notice =
                            Some(format!("Executed {count} statements in {total_ms} ms"));
                    } else if let Some(res) = ws.tabs[tab_idx].active_result() {
                        ws.status_notice = Some(if let Some(affected) = res.rows_affected {
                            format!(
                                "Executed OK — {affected} row(s) affected in {} ms",
                                res.elapsed_ms
                            )
                        } else if res.truncated {
                            format!(
                                "Showing first {} rows (truncated) · {} ms",
                                res.rows.len(),
                                res.elapsed_ms
                            )
                        } else {
                            format!(
                                "{} row(s) · {} col(s) · {} ms",
                                res.rows.len(),
                                res.columns.len(),
                                res.elapsed_ms
                            )
                        });
                    }
                    if any_write {
                        ws.refresh_schema(cx);
                    }
                }

                ws.reload_history(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_active_query(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.active_tab_mut().active_cancel.take() {
            cancel.cancel();
            self.status_notice = Some("Cancelling query...".to_string());
            cx.notify();
        }
    }

    fn preview_table(&mut self, table: &TableInfo, window: &mut Window, cx: &mut Context<Self>) {
        let qname = match self.active_engine() {
            EngineKind::Sqlite => format!("\"{}\"", table.name.replace('"', "\"\"")),
            EngineKind::Postgres => {
                if table.schema.is_empty() {
                    format!("\"{}\"", table.name.replace('"', "\"\""))
                } else {
                    format!(
                        "\"{}\".\"{}\"",
                        table.schema.replace('"', "\"\""),
                        table.name.replace('"', "\"\"")
                    )
                }
            }
        };

        let sql = format!("SELECT * FROM {qname} LIMIT 200;");
        let title = table.qualified_name();
        self.selected_table = Some(title.clone());

        if let Some(existing_idx) = self.tabs.iter().position(|t| {
            t.kind == TabKind::TableViewer
                && t.title == title
                && t.connection_id == self.active_connection_id
        }) {
            self.active_tab_idx = existing_idx;
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(sql.clone(), window, cx);
            });
        } else {
            let tab = QueryTab::new(
                title,
                TabKind::TableViewer,
                self.active_connection_id,
                sql.clone(),
                None,
                window,
                cx,
            );
            self.tabs.push(tab);
            self.active_tab_idx = self.tabs.len() - 1;
        }

        self.execute_statements_in_active_tab(vec![sql], cx);
    }

    fn switch_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };

        if entry.driver.is_some() {
            self.active_connection_id = id;
            self.active_tab_mut().connection_id = id;
            self.schemas.clear();
            self.expanded_tables.clear();
            self.selected_table = None;
            self.active_tab_mut().last_error = None;
            self.status_notice = Some(format!("Switched to {}", entry.config.name));
            self.refresh_schema(cx);
            cx.notify();
            return;
        }

        self.connect_existing_entry(id, cx);
    }

    fn reconnect_active_connection(&mut self, cx: &mut Context<Self>) {
        let id = self.active_connection_id;
        if let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == id) {
            if entry.is_demo {
                if let Ok(driver) = opengrip_drivers::connect_demo() {
                    entry.driver = Some(driver);
                    self.status_notice = Some("Reset built-in Demo SQLite database".to_string());
                    self.refresh_schema(cx);
                    cx.notify();
                }
                return;
            }
            entry.driver = None;
        }
        self.connect_existing_entry(id, cx);
    }

    fn connect_existing_entry(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };
        let cfg = entry.config.clone();
        let name = cfg.name.clone();
        self.is_connecting = true;
        self.active_tab_mut().last_error = None;
        self.status_notice = Some(format!("Connecting to {name}..."));
        cx.notify();

        let rx = runtime::spawn_db(async move {
            let driver = opengrip_drivers::connect(&cfg).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(driver)
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_connecting = false;
                match outcome {
                    Ok(driver) => {
                        if let Some(slot) = ws.connections.iter_mut().find(|c| c.config.id == id) {
                            slot.driver = Some(driver);
                        }
                        ws.active_connection_id = id;
                        ws.active_tab_mut().connection_id = id;
                        ws.schemas.clear();
                        ws.expanded_tables.clear();
                        ws.selected_table = None;
                        ws.active_tab_mut().last_error = None;
                        ws.status_notice = Some(format!("Connected to {name}"));
                        ws.refresh_schema(cx);
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error =
                            Some(format!("Failed to connect to {name}: {err}"));
                        ws.status_notice = Some(format!("Connection failed ({name})"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_saved_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self
            .connections
            .iter()
            .find(|c| c.config.id == id)
            .is_some_and(|e| e.is_demo)
        {
            return;
        }
        let _ = self.store.delete_connection(id);
        self.connections.retain(|c| c.config.id != id);
        if self.active_connection_id == id {
            if let Some(first_id) = self.connections.first().map(|c| c.config.id) {
                self.switch_connection(first_id, cx);
            }
        }
        self.status_notice = Some("Removed saved connection & Keychain entry".to_string());
        cx.notify();
    }

    fn switch_connect_engine(
        &mut self,
        engine: ConnectFormEngine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_engine = engine;
        self.connect_error = None;
        match engine {
            ConnectFormEngine::Postgres => {
                self.connect_name_input.update(cx, |inp, cx| {
                    inp.set_value("Local Postgres", window, cx);
                });
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value("postgres://postgres@localhost:5432/postgres", window, cx);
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
        cx.notify();
    }

    fn browse_sqlite_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select SQLite Database".into()),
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
                .unwrap_or_else(|| "SQLite DB".to_string());
            let path_str = path.display().to_string();

            let _ = this.update_in(cx, |ws, window, cx| {
                ws.connect_engine = ConnectFormEngine::Sqlite;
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

    fn browse_ssh_key_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn handle_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for path in paths.paths() {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();

            if ext == "sql" {
                self.open_script_tab(path.clone(), window, cx);
                return;
            }

            if matches!(ext.as_str(), "sqlite" | "sqlite3" | "db" | "db3") {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "SQLite DB".to_string());
                let cfg = ConnectionConfig::sqlite_file(name, path.clone());
                self.connect_and_add(cfg, true, cx);
                return;
            }
        }
    }

    fn submit_new_connection(&mut self, cx: &mut Context<Self>) {
        let name = self.connect_name_input.read(cx).value().trim().to_string();
        let folder = self
            .connect_folder_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let target_str = self.connect_uri_input.read(cx).value().trim().to_string();

        if target_str.is_empty() {
            self.connect_error = Some("Please enter a PostgreSQL URI or SQLite file path.".into());
            cx.notify();
            return;
        }

        let display_name = if name.is_empty() {
            match self.connect_engine {
                ConnectFormEngine::Postgres => "PostgreSQL".to_string(),
                ConnectFormEngine::Sqlite => "SQLite".to_string(),
            }
        } else {
            name
        };

        let mut cfg = match self.connect_engine {
            ConnectFormEngine::Postgres => {
                match ConnectionConfig::from_postgres_uri(display_name, &target_str) {
                    Ok(mut c) => {
                        if let ConnectionTarget::Postgres {
                            ref mut ssl_mode, ..
                        } = c.target
                        {
                            *ssl_mode = self.connect_ssl;
                        }
                        c
                    }
                    Err(msg) => {
                        self.connect_error = Some(msg);
                        cx.notify();
                        return;
                    }
                }
            }
            ConnectFormEngine::Sqlite => ConnectionConfig::sqlite_file(display_name, target_str),
        };

        cfg.read_only = self.connect_read_only;
        cfg.environment = self.connect_env;
        cfg.folder = (!folder.is_empty()).then_some(folder);

        if self.connect_engine == ConnectFormEngine::Postgres && self.connect_use_ssh {
            let ssh_host_raw = self
                .connect_ssh_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let ssh_user = self
                .connect_ssh_user_input
                .read(cx)
                .value()
                .trim()
                .to_string();

            if ssh_host_raw.is_empty() || ssh_user.is_empty() {
                self.connect_error = Some("SSH tunnel requires host and username.".into());
                cx.notify();
                return;
            }

            let (ssh_host, ssh_port) = match ssh_host_raw.rsplit_once(':') {
                Some((h, p)) => match p.parse::<u16>() {
                    Ok(port) => (h.to_string(), port),
                    Err(_) => {
                        self.connect_error = Some(format!("Invalid SSH port: {p}"));
                        cx.notify();
                        return;
                    }
                },
                None => (ssh_host_raw, 22),
            };

            let auth = if self.connect_ssh_use_agent {
                SshAuth::Agent
            } else {
                let key_path = self
                    .connect_ssh_key_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                if key_path.is_empty() {
                    self.connect_error =
                        Some("Provide an SSH key path or enable ssh-agent.".into());
                    cx.notify();
                    return;
                }
                SshAuth::KeyFile {
                    path: PathBuf::from(key_path),
                    passphrase: String::new(),
                }
            };

            cfg.ssh_tunnel = Some(SshTunnelConfig {
                host: ssh_host,
                port: ssh_port,
                username: ssh_user,
                auth,
            });
        }

        let persist = self.connect_save;
        self.connect_and_add(cfg, persist, cx);
    }

    fn connect_and_add(&mut self, cfg: ConnectionConfig, persist: bool, cx: &mut Context<Self>) {
        self.is_connecting = true;
        self.connect_error = None;
        self.status_notice = Some(format!("Connecting to {}...", cfg.name));
        cx.notify();

        let cfg_clone = cfg.clone();
        let rx = runtime::spawn_db(async move {
            let driver = opengrip_drivers::connect(&cfg_clone).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(driver)
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_connecting = false;
                match outcome {
                    Ok(driver) => {
                        if persist {
                            if let Err(err) = ws.store.save_connection(&cfg) {
                                tracing::warn!("Failed to persist connection: {err}");
                            }
                        }
                        let new_id = cfg.id;
                        let name = cfg.name.clone();
                        ws.connections.push(ConnectionEntry {
                            config: cfg,
                            driver: Some(driver),
                            is_demo: false,
                        });
                        ws.show_connect_panel = false;
                        ws.connect_error = None;
                        ws.switch_connection(new_id, cx);
                        ws.status_notice = Some(if persist {
                            format!("Connected & saved {name} (secrets in macOS Keychain)")
                        } else {
                            format!("Connected to {name}")
                        });
                    }
                    Err(err) => {
                        ws.connect_error = Some(err.to_string());
                        ws.status_notice = Some("Connection failed".to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy_results_csv(&mut self, cx: &mut Context<Self>) {
        if let Some(res) = self.active_tab().active_result() {
            let csv = res.to_csv();
            let count = res.rows.len();
            cx.write_to_clipboard(ClipboardItem::new_string(csv));
            self.status_notice = Some(format!("Copied {count} rows as CSV"));
            cx.notify();
        }
    }

    fn copy_results_json(&mut self, cx: &mut Context<Self>) {
        if let Some(res) = self.active_tab().active_result() {
            let json = res.to_json_pretty();
            let count = res.rows.len();
            cx.write_to_clipboard(ClipboardItem::new_string(json));
            self.status_notice = Some(format!("Copied {count} rows as JSON"));
            cx.notify();
        }
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_dark = !self.is_dark;
        let mode = if self.is_dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        cx.notify();
    }

    fn env_colors(&self, env: EnvironmentTag, cx: &App) -> (Hsla, Hsla) {
        match env {
            EnvironmentTag::Production => (cx.theme().danger, cx.theme().danger_foreground),
            EnvironmentTag::Staging => (cx.theme().warning, cx.theme().background),
            EnvironmentTag::Development => (cx.theme().info, cx.theme().background),
            EnvironmentTag::Local => (cx.theme().muted, cx.theme().muted_foreground),
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_entry();
        let active_name = active
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let engine_badge = active
            .map(|e| e.config.engine().display_name())
            .unwrap_or("None");
        let env_tag = active
            .map(|e| e.config.environment)
            .unwrap_or(EnvironmentTag::Local);
        let is_read_only = active.is_some_and(|e| e.config.read_only);
        let has_ssh = active.is_some_and(|e| e.config.ssh_tunnel.is_some());
        let tab = self.active_tab();
        let has_rows = tab.active_result().is_some_and(|r| !r.rows.is_empty());
        let (env_bg, env_fg) = self.env_colors(env_tag, cx);

        h_flex()
            .w_full()
            .h(px(46.))
            .px_3()
            .gap_2()
            .items_center()
            .justify_between()
            .bg(cx.theme().title_bar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(cx.theme().foreground)
                            .child("OpenGrip"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(cx.theme().secondary)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().secondary_foreground)
                            .child(engine_badge),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(active_name),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(env_bg)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(env_fg)
                            .child(env_tag.label()),
                    )
                    .when(has_ssh, |this| {
                        this.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .text_color(cx.theme().info)
                                .child("SSH"),
                        )
                    })
                    .when(is_read_only, |this| {
                        this.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().warning)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().background)
                                .child("READ-ONLY"),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new("run-smart")
                            .primary()
                            .small()
                            .label(if tab.is_running {
                                "Running..."
                            } else {
                                "▶ Run (⌘↵)"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| ws.run_active_tab_smart(cx))),
                    )
                    .child(
                        Button::new("run-all")
                            .secondary()
                            .small()
                            .label("▶▶ Script")
                            .on_click(
                                cx.listener(|ws, _, _, cx| ws.run_active_tab_full_script(cx)),
                            ),
                    )
                    .when(tab.is_running, |this| {
                        this.child(
                            Button::new("cancel-query")
                                .danger()
                                .small()
                                .label("Stop")
                                .on_click(cx.listener(|ws, _, _, cx| ws.cancel_active_query(cx))),
                        )
                    })
                    .child(
                        Button::new("palette-btn")
                            .small()
                            .ghost()
                            .label("⌘K Palette")
                            .on_click(cx.listener(|ws, _, window, cx| ws.open_palette(window, cx))),
                    )
                    .child(
                        Button::new("connect-btn")
                            .small()
                            .label(if self.show_connect_panel {
                                "Close Connect"
                            } else {
                                "+ Connect"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_connect_panel = !ws.show_connect_panel;
                                ws.connect_error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("reconnect-btn")
                            .ghost()
                            .small()
                            .label("↻ Reconnect")
                            .on_click(
                                cx.listener(|ws, _, _, cx| ws.reconnect_active_connection(cx)),
                            ),
                    )
                    .when(has_rows, |this| {
                        this.child(
                            Button::new("copy-csv")
                                .ghost()
                                .small()
                                .label("CSV")
                                .on_click(cx.listener(|ws, _, _, cx| ws.copy_results_csv(cx))),
                        )
                        .child(
                            Button::new("copy-json")
                                .ghost()
                                .small()
                                .label("JSON")
                                .on_click(cx.listener(|ws, _, _, cx| ws.copy_results_json(cx))),
                        )
                    })
                    .child(
                        Button::new("toggle-theme")
                            .ghost()
                            .small()
                            .label(if self.is_dark { "☀" } else { "☾" })
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.toggle_theme(window, cx);
                            })),
                    ),
            )
    }

    fn render_connect_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_pg = self.connect_engine == ConnectFormEngine::Postgres;
        let uri_label = if is_pg {
            "PostgreSQL URI (supports ?sslmode=...)"
        } else {
            "SQLite File Path"
        };

        v_flex()
            .w_full()
            .px_4()
            .py_3()
            .gap_2p5()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("New Database Connection"),
                            )
                            .child(
                                Button::new("pick-pg")
                                    .small()
                                    .with_variant(if is_pg {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("PostgreSQL")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.switch_connect_engine(
                                            ConnectFormEngine::Postgres,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("pick-sqlite")
                                    .small()
                                    .with_variant(if !is_pg {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("SQLite File")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.switch_connect_engine(
                                            ConnectFormEngine::Sqlite,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Button::new("cycle-env")
                                    .small()
                                    .ghost()
                                    .label(format!("Env: {}", self.connect_env.label()))
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.connect_env = ws.connect_env.next();
                                        cx.notify();
                                    })),
                            )
                            .when(is_pg, |this| {
                                this.child(
                                    Button::new("cycle-ssl")
                                        .small()
                                        .ghost()
                                        .label(format!("SSL: {}", self.connect_ssl.label()))
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.connect_ssl = ws.connect_ssl.next();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("toggle-ssh")
                                        .small()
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
                            .child(
                                Button::new("toggle-ro")
                                    .small()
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
                                    .small()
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
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_end()
                    .child(
                        v_flex()
                            .w(px(190.))
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Display Name"),
                            )
                            .child(Input::new(&self.connect_name_input).small()),
                    )
                    .child(
                        v_flex()
                            .w(px(130.))
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Folder"),
                            )
                            .child(Input::new(&self.connect_folder_input).small()),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(uri_label),
                            )
                            .child(Input::new(&self.connect_uri_input).small()),
                    )
                    .when(!is_pg, |this| {
                        this.child(
                            Button::new("browse-sqlite")
                                .small()
                                .label("Browse...")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.browse_sqlite_file(window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("submit-connect")
                            .primary()
                            .small()
                            .label(if self.is_connecting {
                                "Connecting..."
                            } else {
                                "Connect"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| ws.submit_new_connection(cx))),
                    ),
            )
            .when(is_pg && self.connect_use_ssh, |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_end()
                        .child(
                            v_flex()
                                .w(px(210.))
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("SSH Host:Port"),
                                )
                                .child(Input::new(&self.connect_ssh_host_input).small()),
                        )
                        .child(
                            v_flex()
                                .w(px(140.))
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("SSH User"),
                                )
                                .child(Input::new(&self.connect_ssh_user_input).small()),
                        )
                        .when(!self.connect_ssh_use_agent, |row| {
                            row.child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("SSH Private Key Path"),
                                    )
                                    .child(Input::new(&self.connect_ssh_key_input).small()),
                            )
                            .child(
                                Button::new("browse-ssh-key")
                                    .small()
                                    .label("Browse Key...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.browse_ssh_key_file(window, cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("toggle-ssh-agent")
                                .small()
                                .ghost()
                                .label(if self.connect_ssh_use_agent {
                                    "☑ ssh-agent"
                                } else {
                                    "☐ ssh-agent"
                                })
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.connect_ssh_use_agent = !ws.connect_ssh_use_agent;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(self.connect_error.clone(), |this, err| {
                this.child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(cx.theme().danger)
                        .text_xs()
                        .text_color(cx.theme().danger_foreground)
                        .child(err),
                )
            })
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut conn_list = v_flex().w_full().gap_0p5();
        for entry in &self.connections {
            let id = entry.config.id;
            let is_active = id == self.active_connection_id;
            let is_connected = entry.driver.is_some();
            let is_demo = entry.is_demo;
            let engine_tag = match entry.config.engine() {
                EngineKind::Sqlite => "SQLite",
                EngineKind::Postgres => "PG",
            };
            let label = match &entry.config.folder {
                Some(folder) => format!("{folder} / {}", entry.config.name),
                None => entry.config.name.clone(),
            };

            conn_list = conn_list.child(
                div()
                    .id(SharedString::from(format!("conn-{id}")))
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| ws.switch_connection(id, cx)))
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
                                            .w(px(6.))
                                            .h(px(6.))
                                            .rounded_full()
                                            .flex_shrink_0()
                                            .bg(if is_connected {
                                                cx.theme().success
                                            } else {
                                                cx.theme().muted_foreground
                                            }),
                                    )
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
                                            .child(label),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(engine_tag),
                                    )
                                    .when(!is_demo, |row| {
                                        row.child(
                                            Button::new(SharedString::from(format!("del-{id}")))
                                                .ghost()
                                                .xsmall()
                                                .label("×")
                                                .on_click(cx.listener(move |ws, _, _, cx| {
                                                    ws.delete_saved_connection(id, cx);
                                                })),
                                        )
                                    }),
                            ),
                    ),
            );
        }

        let mut schema_tree = v_flex().w_full().gap_1p5();
        if self.schemas.is_empty() {
            schema_tree = schema_tree.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No tables found in this database."),
            );
        } else {
            for schema in &self.schemas {
                let mut table_rows = v_flex().w_full().gap_0p5();
                for table in &schema.tables {
                    let qname = table.qualified_name();
                    let expanded = self.expanded_tables.contains(&qname);
                    let selected = self.selected_table.as_deref() == Some(qname.as_str());
                    let table_for_preview = table.clone();
                    let qname_for_toggle = qname.clone();

                    let row_meta = table
                        .row_estimate
                        .map(|n| format!("{n}"))
                        .unwrap_or_else(|| table.kind.badge().to_string());

                    let mut table_block = v_flex().w_full().child(
                        h_flex()
                            .id(SharedString::from(format!("tbl-{qname}")))
                            .w_full()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .cursor_pointer()
                            .when(selected, |el| el.bg(cx.theme().sidebar_accent))
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if !ws.expanded_tables.remove(&qname_for_toggle) {
                                    ws.expanded_tables.insert(qname_for_toggle.clone());
                                }
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if expanded { "▾" } else { "▸" }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(table.name.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(row_meta),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "preview-{qname}"
                                        )))
                                        .ghost()
                                        .xsmall()
                                        .label("▶")
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            ws.preview_table(&table_for_preview, window, cx);
                                        })),
                                    ),
                            ),
                    );

                    if expanded {
                        let mut cols_list = v_flex()
                            .w_full()
                            .pl_5()
                            .pr_2()
                            .py_0p5()
                            .gap_0p5();
                        for col in &table.columns {
                            cols_list = cols_list.child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_1()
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
                        table_block = table_block.child(cols_list);
                    }

                    table_rows = table_rows.child(table_block);
                }

                schema_tree = schema_tree.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .px_2()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("SCHEMA · {}", schema.name)),
                        )
                        .child(table_rows),
                );
            }
        }

        let mut scripts_list = v_flex().w_full().gap_0p5();
        if self.saved_scripts.is_empty() {
            scripts_list = scripts_list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Press ⌘S to save a .sql script"),
            );
        } else {
            for script in &self.saved_scripts {
                let path = script.path.clone();
                let is_open = self.active_tab().file_path.as_ref() == Some(&path);
                scripts_list = scripts_list.child(
                    h_flex()
                        .id(SharedString::from(format!("script-{}", script.name)))
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .when(is_open, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.open_script_tab(path.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().info)
                                .child("SQL"),
                        )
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

        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .p_2()
            .gap_2p5()
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("CONNECTIONS"),
                    )
                    .child(conn_list),
            )
            .child(div().w_full().h(px(1.)).bg(cx.theme().sidebar_border))
            .child(
                v_flex()
                    .id("schema-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(schema_tree),
            )
            .child(div().w_full().h(px(1.)).bg(cx.theme().sidebar_border))
            .child(
                v_flex()
                    .w_full()
                    .max_h(px(160.))
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .child("SCRIPTS (.sql)"),
                            )
                            .child(
                                Button::new("choose-scripts-dir")
                                    .ghost()
                                    .xsmall()
                                    .label("Folder...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.choose_scripts_folder(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("scripts-scroll")
                            .w_full()
                            .overflow_y_scroll()
                            .child(scripts_list),
                    ),
            )
    }

    fn render_editor_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab();
        let can_close = self.tabs.len() > 1;

        let mut tab_strip = h_flex().gap_1().items_center().overflow_hidden();
        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == self.active_tab_idx;
            let env_tag = self
                .connection_by_id(tab.connection_id)
                .map(|c| c.config.environment)
                .unwrap_or(EnvironmentTag::Local);
            let (dot_color, _) = self.env_colors(env_tag, cx);
            let badge_prefix = if tab.kind == TabKind::TableViewer {
                "⊞ "
            } else {
                ""
            };

            tab_strip = tab_strip.child(
                h_flex()
                    .id(SharedString::from(format!("editor-tab-{}", tab.id)))
                    .h(px(26.))
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .rounded_t_md()
                    .cursor_pointer()
                    .bg(if is_active {
                        cx.theme().tab_active
                    } else {
                        cx.theme().tab
                    })
                    .border_1()
                    .border_color(if is_active {
                        cx.theme().border
                    } else {
                        cx.theme().transparent
                    })
                    .on_click(cx.listener(move |ws, _, _, cx| ws.select_tab(idx, cx)))
                    .child(
                        div()
                            .w(px(6.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_active {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().tab_foreground
                            })
                            .child(format!("{badge_prefix}{}", tab.title)),
                    )
                    .when(can_close, |el| {
                        el.child(
                            Button::new(SharedString::from(format!("close-tab-{}", tab.id)))
                                .ghost()
                                .xsmall()
                                .label("×")
                                .on_click(cx.listener(move |ws, _, _, cx| ws.close_tab(idx, cx))),
                        )
                    }),
            );
        }

        tab_strip = tab_strip.child(
            Button::new("add-console-tab")
                .ghost()
                .xsmall()
                .label("+")
                .on_click(cx.listener(|ws, _, window, cx| ws.new_console_tab(window, cx))),
        );

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .h(px(34.))
                    .px_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(tab_strip)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Button::new("save-script-btn")
                                    .ghost()
                                    .xsmall()
                                    .label("Save (⌘S)")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.save_active_tab_script(window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(cx.theme().muted)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("SQL · Tree-sitter"),
                            ),
                    ),
            )
            .when(!active_tab.safety_warnings.is_empty(), |this| {
                let warning_text = active_tab
                    .safety_warnings
                    .iter()
                    .map(SafetyWarning::message)
                    .collect::<Vec<_>>()
                    .join(" · ");
                this.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1()
                        .bg(cx.theme().warning)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().background)
                        .child(format!("⚠ Safety notice: {warning_text}")),
                )
            })
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .p_1()
                    .overflow_hidden()
                    .child(
                        Editor::new(&active_tab.editor_state)
                            .bordered(false)
                            .h(relative(1.)),
                    ),
            )
    }

    fn render_history_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = v_flex().w_full().gap_1p5().p_2();
        if self.history_entries.is_empty() {
            rows = rows.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching queries in history yet."),
            );
        } else {
            for item in &self.history_entries {
                let sql_load = item.sql.clone();
                let sql_run = item.sql.clone();
                let snippet: String = item
                    .sql
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let meta = if item.succeeded {
                    format!(
                        "{} · {} · {} ms · {} rows",
                        item.engine.display_name(),
                        item.connection_name,
                        item.elapsed_ms,
                        item.row_count.unwrap_or(0)
                    )
                } else {
                    format!(
                        "{} · {} · ERROR: {}",
                        item.engine.display_name(),
                        item.connection_name,
                        item.error_message.as_deref().unwrap_or("failed")
                    )
                };

                rows = rows.child(
                    h_flex()
                        .id(SharedString::from(format!("hist-{}", item.id)))
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            v_flex()
                                .flex_1()
                                .overflow_hidden()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(snippet),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if item.succeeded {
                                            cx.theme().muted_foreground
                                        } else {
                                            cx.theme().danger
                                        })
                                        .truncate()
                                        .child(meta),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_shrink_0()
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "hist-load-{}",
                                        item.id
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .label("Load")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.active_tab().editor_state.update(cx, |ed, cx| {
                                            ed.set_value(sql_load.clone(), window, cx);
                                        });
                                        ws.status_notice =
                                            Some("Loaded query from history".to_string());
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "hist-run-{}",
                                        item.id
                                    )))
                                    .primary()
                                    .xsmall()
                                    .label("▶ Run")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.active_tab().editor_state.update(cx, |ed, cx| {
                                            ed.set_value(sql_run.clone(), window, cx);
                                        });
                                        ws.execute_statements_in_active_tab(
                                            vec![sql_run.clone()],
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                );
            }
        }

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.history_search_input).small()),
                    )
                    .child(
                        Button::new("hist-clear")
                            .ghost()
                            .small()
                            .label("Clear All")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                let _ = ws.store.clear_history();
                                ws.history_entries.clear();
                                ws.status_notice = Some("Cleared query history".to_string());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("history-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .into_any_element()
    }

    fn render_results_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let header_summary = if tab.is_running {
            "Executing...".to_string()
        } else if let Some(res) = tab.active_result() {
            if let Some(affected) = res.rows_affected {
                format!("{affected} row(s) affected · {} ms", res.elapsed_ms)
            } else {
                format!(
                    "{} rows × {} columns · {} ms",
                    res.rows.len(),
                    res.columns.len(),
                    res.elapsed_ms
                )
            }
        } else {
            "No results yet".to_string()
        };

        let mut bottom_tabs = h_flex().gap_1().items_center();
        if tab.results.len() <= 1 {
            bottom_tabs = bottom_tabs.child(
                Button::new("tab-results")
                    .xsmall()
                    .with_variant(if self.bottom_tab == BottomTab::Results {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .label("Results")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.bottom_tab = BottomTab::Results;
                        cx.notify();
                    })),
            );
        } else {
            for (ridx, stmt_res) in tab.results.iter().enumerate() {
                let is_selected =
                    self.bottom_tab == BottomTab::Results && tab.active_result_idx == ridx;
                bottom_tabs = bottom_tabs.child(
                    Button::new(SharedString::from(format!("res-tab-{ridx}")))
                        .xsmall()
                        .with_variant(if is_selected {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .label(format!(
                            "{} ({})",
                            stmt_res.label,
                            stmt_res.result.rows.len()
                        ))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.bottom_tab = BottomTab::Results;
                            ws.active_tab_mut().active_result_idx = ridx;
                            ws.active_tab().sync_active_result_to_table(cx);
                            cx.notify();
                        })),
                );
            }
        }

        bottom_tabs = bottom_tabs.child(
            Button::new("tab-history")
                .xsmall()
                .with_variant(if self.bottom_tab == BottomTab::History {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                })
                .label(format!("History ({})", self.history_entries.len()))
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.bottom_tab = BottomTab::History;
                    ws.reload_history(cx);
                })),
        );

        let body: AnyElement = match self.bottom_tab {
            BottomTab::History => self.render_history_view(cx),
            BottomTab::Results => {
                if let Some(err) = &tab.last_error {
                    div()
                        .size_full()
                        .p_4()
                        .child(
                            v_flex()
                                .p_3()
                                .gap_2()
                                .rounded_md()
                                .bg(cx.theme().danger)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cx.theme().danger_foreground)
                                                .child("SQL / Connection Error"),
                                        )
                                        .child(
                                            Button::new("err-reconnect")
                                                .secondary()
                                                .xsmall()
                                                .label("↻ Reconnect")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.reconnect_active_connection(cx);
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().danger_foreground)
                                        .child(err.clone()),
                                ),
                        )
                        .into_any_element()
                } else if let Some(res) = tab.active_result() {
                    if res.columns.is_empty() {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                res.rows_affected
                                    .map(|n| {
                                        format!("Command completed cleanly ({n} rows affected).")
                                    })
                                    .unwrap_or_else(|| "Query returned no columns.".to_string()),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .child(
                                DataTable::new(&tab.table_state)
                                    .stripe(true)
                                    .bordered(true)
                                    .small(),
                            )
                            .into_any_element()
                    }
                } else {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Press ⌘↵ to run statement under cursor · ⌘⇧↵ to run full script")
                        .into_any_element()
                }
            }
        };

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .h(px(32.))
                    .px_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
                    .border_t_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(bottom_tabs)
                    .child(
                        div()
                            .px_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(header_summary),
                    ),
            )
            .child(div().flex_1().w_full().overflow_hidden().child(body))
    }

    fn render_palette_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex().w_full().gap_0p5().p_2();
        if self.palette_items.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching tables, connections, scripts, or commands."),
            );
        } else {
            for (idx, item) in self.palette_items.iter().enumerate() {
                let is_selected = idx == self.palette_selected;
                let action = item.action.clone();
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("pal-item-{idx}")))
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .when(is_selected, |el| el.bg(cx.theme().list_active))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.close_palette(window, cx);
                            ws.execute_palette_action(action.clone(), window, cx);
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(px(54.))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().secondary_foreground)
                                        .child(item.category),
                                )
                                .child(
                                    v_flex()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(item.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .truncate()
                                                .child(item.subtitle.clone()),
                                        ),
                                ),
                        )
                        .when_some(item.shortcut, |row, sc| {
                            row.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(cx.theme().muted)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(sc),
                            )
                        }),
                );
            }
        }

        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .bg(hsla(0., 0., 0., 0.45))
            .flex()
            .justify_center()
            .pt(px(76.))
            .on_click(cx.listener(|ws, _, window, cx| ws.close_palette(window, cx)))
            .child(
                v_flex()
                    .id("palette-card")
                    .key_context("CommandPalette")
                    .w(px(620.))
                    .max_h(px(460.))
                    .rounded_lg()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(cx.theme().border)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w_full()
                            .p_2p5()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(Input::new(&self.palette_input)),
                    )
                    .child(
                        v_flex()
                            .id("palette-scroll")
                            .flex_1()
                            .w_full()
                            .overflow_y_scroll()
                            .child(list),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .px_3()
                            .py_1p5()
                            .justify_between()
                            .bg(cx.theme().status_bar)
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("↑↓ Navigate · ↵ Select · Esc Close"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} matches", self.palette_items.len())),
                            ),
                    ),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let subtitle = self
            .active_entry()
            .map(|e| e.config.subtitle())
            .unwrap_or_else(|| "No connection".to_string());
        let notice = self
            .status_notice
            .clone()
            .unwrap_or_else(|| "Ready".to_string());
        let tab = self.active_tab();

        h_flex()
            .w_full()
            .h(px(26.))
            .px_3()
            .items_center()
            .justify_between()
            .bg(cx.theme().status_bar)
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .rounded_full()
                            .bg(if tab.last_error.is_some() {
                                cx.theme().danger
                            } else if tab.is_running || self.is_connecting {
                                cx.theme().warning
                            } else {
                                cx.theme().success
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(notice),
            )
    }
}

impl Focusable for OpenGripWorkspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for OpenGripWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .relative()
            .size_full()
            .key_context("OpenGrip")
            .track_focus(&self.focus_handle)
            .on_drop(cx.listener(|ws, paths: &ExternalPaths, window, cx| {
                ws.handle_dropped_paths(paths, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &RunQuery, _, cx| ws.run_active_tab_smart(cx)))
            .on_action(cx.listener(|ws, _: &RunScript, _, cx| ws.run_active_tab_full_script(cx)))
            .on_action(cx.listener(|ws, _: &CancelQuery, _, cx| ws.cancel_active_query(cx)))
            .on_action(cx.listener(|ws, _: &TogglePalette, window, cx| {
                if ws.show_palette {
                    ws.close_palette(window, cx);
                } else {
                    ws.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ToggleConnect, _, cx| {
                ws.show_connect_panel = !ws.show_connect_panel;
                ws.connect_error = None;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &NewTab, window, cx| ws.new_console_tab(window, cx)))
            .on_action(cx.listener(|ws, _: &CloseTab, _, cx| {
                let idx = ws.active_tab_idx;
                ws.close_tab(idx, cx);
            }))
            .on_action(cx.listener(|ws, _: &SaveScript, window, cx| {
                ws.save_active_tab_script(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &RefreshSchema, _, cx| ws.refresh_schema(cx)))
            .on_action(cx.listener(|ws, _: &DismissOverlay, window, cx| {
                if ws.show_palette {
                    ws.close_palette(window, cx);
                } else if ws.show_connect_panel {
                    ws.show_connect_panel = false;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &PaletteUp, _, cx| {
                if ws.show_palette && !ws.palette_items.is_empty() {
                    ws.palette_selected = if ws.palette_selected == 0 {
                        ws.palette_items.len() - 1
                    } else {
                        ws.palette_selected - 1
                    };
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &PaletteDown, _, cx| {
                if ws.show_palette && !ws.palette_items.is_empty() {
                    ws.palette_selected = (ws.palette_selected + 1) % ws.palette_items.len();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &PaletteConfirm, window, cx| {
                if ws.show_palette {
                    ws.confirm_palette_selection(window, cx);
                }
            }))
            .on_action(|_: &Quit, _, cx| cx.quit())
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_toolbar(cx))
            .when(self.show_connect_panel, |this| {
                this.child(self.render_connect_panel(cx))
            })
            .child(
                div().flex_1().w_full().overflow_hidden().child(
                    h_resizable("main-horizontal-split")
                        .child(
                            resizable_panel()
                                .size(px(270.))
                                .size_range(px(190.)..px(460.))
                                .child(self.render_sidebar(cx)),
                        )
                        .child(
                            resizable_panel().child(
                                v_resizable("editor-results-split")
                                    .child(
                                        resizable_panel()
                                            .size(px(290.))
                                            .size_range(px(120.)..px(600.))
                                            .child(self.render_editor_pane(cx)),
                                    )
                                    .child(
                                        resizable_panel()
                                            .child(self.render_results_pane(cx)),
                                    ),
                            ),
                        ),
                ),
            )
            .child(self.render_status_bar(cx))
            .when(self.show_palette, |this| {
                this.child(self.render_palette_overlay(cx))
            })
    }
}
