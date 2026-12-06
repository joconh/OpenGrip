use crate::ai::{
    AiProvider, AiRequestConfig, extract_sql_from_reply, fetch_ollama_models, generate_sql_with_ai,
};
use crate::assets::{
    SchemaObjectIcon, UiIcon, render_engine_icon, render_object_icon, render_tree_chevron,
    render_ui_icon,
};
use crate::charts::{ChartKind, build_chart_svg, extract_chart_series, render_chart_canvas};
use crate::m1_helpers::{
    format_hex_dump, format_json_preview, format_xml_preview, minify_json_value,
};
use crate::palette::{ExportFormat, PaletteAction, PaletteItem, build_palette_items};
use crate::runtime;
use crate::sql_lsp::{SharedEngine, SharedSchemas, SqlLspProvider, sync_editor_diagnostics};
use crate::tabs::{
    OutputContent, QueryTab, ResultPageInfo, RunningQueryInfo, StatementResult, TabKind,
};
use crate::themes::{
    CustomThemeDef, DataGripTokens, ThemePreset, custom_themes_dir, export_preset_theme_json,
    load_custom_themes,
};
use crate::ui_chrome::{
    JbTooltip, jb_hairline_v, jb_icon_btn, jb_loader_pill, jb_rail_btn, jb_tab_divider,
};
use crate::visuals::render_explain_plan;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, GutterStyle, Input, InputEvent, InputState};
use gpui_kit::component::table::{DataTable, TableEvent};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, h_flex, h_resizable, resizable_panel, v_flex,
    v_resizable,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_core::{
    CellEdit, CellSelectionStats, CellValue, ColumnInputKind, ConnectionConfig, ConnectionTarget,
    CsvDelimiter, DataExtractorFormat, DatabaseDriver, EngineKind, EnvironmentTag, ExportOptions,
    ForeignKeyInfo, LockInfo, ReverseForeignKeyRef, RoleInfo, SchemaInfo, SessionInfo,
    SqlAuditCategory, SqlAuditEntry, SshAuth, SshTunnelConfig, SslMode, StructuredConnectionFields,
    TableInfo, TableKind, build_table_query, calendar_month_grid, classify_column_type,
    csv_to_insert_statements, find_referencing_foreign_keys, find_table_in_schemas,
    qualified_table, quote_ident_for, sql_literal, validate_and_parse_cell_input,
};
use opengrip_sql::{
    AlterTableOp, DataDiff, DefinitionTarget, ErDiagram, RowDiffKind, SafetyWarning, SchemaDiff,
    ScriptUsage, analyze_sql, bind_query_params, build_explain_sql, compare_explain_plans,
    compare_query_results, diff_schemas, expand_select_star, extract_single_select_table,
    extract_subquery_to_cte, find_usages_in_sources, format_sql, generate_add_column_sql,
    generate_alter_table_sql, generate_table_ddl, parse_explain_result, qualify_columns,
    resolve_definition_at_offset, split_statements, statement_at_offset, unique_param_names,
    wrap_paginated_select,
};
use opengrip_storage::{
    AiHistoryEntry, DetectedDataGripDir, GitRepoStatus, NativeDumpTools, NewAiHistoryEntry,
    NewHistoryEntry, OpenGripPlugin, ParsedImportData, PasswordStorageBackend, QueryHistoryEntry,
    SavedConsole, SavedScript, WorkspaceStore, build_import_inserts, build_sql_dump,
    default_plugins_dir, default_scripts_dir, detect_datagrip_dirs, detect_native_dump_tools,
    export_connections_json, git_stage_and_commit, git_status, import_connections_json,
    import_from_datagrip_path, infer_create_table_sql, install_sample_plugin, list_scripts,
    load_plugins, parse_github_release_json, parse_import_file, read_script, write_script,
    write_xlsx_file,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

const DEFAULT_MAX_ROWS: usize = 500;
const SCRIPTS_DIR_SETTING_KEY: &str = "scripts_dir";
const THEME_SETTING_KEY: &str = "theme_preset";
const MAX_ROWS_SETTING_KEY: &str = "max_rows";
const COPY_FORMAT_SETTING_KEY: &str = "copy_format";
const EDITOR_FONT_SIZE_KEY: &str = "editor_font_size";
const GRID_FONT_SIZE_KEY: &str = "grid_font_size";
const COMPACT_ROWS_KEY: &str = "compact_rows";
const RESULTS_ON_RIGHT_KEY: &str = "results_on_right";
const KEYMAP_PRESET_KEY: &str = "keymap_preset";
const VIM_MODE_KEY: &str = "vim_mode";
const AI_ENABLED_KEY: &str = "ai_enabled";
const AI_PROVIDER_KEY: &str = "ai_provider";
const AI_ENDPOINT_KEY: &str = "ai_endpoint";
const AI_MODEL_KEY: &str = "ai_model";
const CUSTOM_TPL_HEADER_KEY: &str = "custom_tpl_header";
const CUSTOM_TPL_ROW_KEY: &str = "custom_tpl_row";
const CUSTOM_TPL_FOOTER_KEY: &str = "custom_tpl_footer";
pub(crate) const WINDOW_WIDTH_KEY: &str = "window_width";
pub(crate) const WINDOW_HEIGHT_KEY: &str = "window_height";

const DEMO_INITIAL_SQL: &str = r#"-- Welcome to OpenGrip v0.4!
-- Click ▶ on any table in the left Schema Explorer to filter, paginate, and inline-edit rows.
-- Double-click any cell to open the Cell Inspector (with JSON formatting & transactional edits).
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
        ExplainQuery,
        FormatSql,
        ExpandSelectStar,
        QualifyColumns,
        ExtractCte,
        CancelQuery,
        TogglePalette,
        ToggleConnect,
        ToggleSidebar,
        ToggleResultsLayout,
        ToggleChartView,
        ToggleTranspose,
        OpenTransfer,
        OpenErDiagram,
        OpenSchemaDiff,
        OpenDataCompare,
        OpenTableDesigner,
        OpenDumpRestore,
        OpenImportWizard,
        OpenSessionMonitor,
        OpenAiAssistant,
        OpenDbSearch,
        OpenSettings,
        OpenAbout,
        HideApp,
        HideOtherApps,
        ShowAllApps,
        MinimizeWindow,
        ZoomWindow,
        ToggleFullScreen,
        NewTab,
        CloseTab,
        SaveScript,
        RefreshSchema,
        DismissOverlay,
        PaletteUp,
        PaletteDown,
        PaletteConfirm,
        CopyGridSelection,
        SelectAllGrid,
        EditSelectedCell,
        JumpToForeignKey,
        GoToDefinition,
        CopyConnection,
        PasteConnection,
        DuplicateConnection,
        Quit
    ]
);

#[derive(Clone)]
struct ConnectionEntry {
    config: ConnectionConfig,
    driver: Option<Arc<dyn DatabaseDriver>>,
    is_demo: bool,
    auto_commit: bool,
    in_transaction: bool,
    uncommitted_changes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnectFormEngine {
    Postgres,
    MySql,
    Oracle,
    MsSql,
    Snowflake,
    BigQuery,
    ClickHouse,
    LibSql,
    Redis,
    MongoDb,
    DuckDb,
    Sqlite,
}

impl ConnectFormEngine {
    const ALL: &'static [ConnectFormEngine] = &[
        Self::Postgres,
        Self::MySql,
        Self::Oracle,
        Self::MsSql,
        Self::Snowflake,
        Self::BigQuery,
        Self::ClickHouse,
        Self::LibSql,
        Self::Redis,
        Self::MongoDb,
        Self::DuckDb,
        Self::Sqlite,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::MySql => "MySQL / MariaDB",
            Self::Oracle => "Oracle",
            Self::MsSql => "SQL Server (MSSQL)",
            Self::Snowflake => "Snowflake",
            Self::BigQuery => "Google BigQuery",
            Self::ClickHouse => "ClickHouse",
            Self::LibSql => "LibSQL / Turso",
            Self::Redis => "Redis",
            Self::MongoDb => "MongoDB",
            Self::DuckDb => "DuckDB",
            Self::Sqlite => "SQLite",
        }
    }

    fn to_engine_kind(self) -> EngineKind {
        match self {
            Self::Postgres => EngineKind::Postgres,
            Self::MySql => EngineKind::MySql,
            Self::Oracle => EngineKind::Oracle,
            Self::MsSql => EngineKind::MsSql,
            Self::Snowflake => EngineKind::Snowflake,
            Self::BigQuery => EngineKind::BigQuery,
            Self::ClickHouse => EngineKind::ClickHouse,
            Self::LibSql => EngineKind::LibSql,
            Self::Redis => EngineKind::Redis,
            Self::MongoDb => EngineKind::MongoDb,
            Self::DuckDb => EngineKind::DuckDb,
            Self::Sqlite => EngineKind::Sqlite,
        }
    }

    fn from_engine_kind(kind: EngineKind) -> Self {
        match kind {
            EngineKind::Postgres => Self::Postgres,
            EngineKind::MySql => Self::MySql,
            EngineKind::Oracle => Self::Oracle,
            EngineKind::MsSql => Self::MsSql,
            EngineKind::Snowflake => Self::Snowflake,
            EngineKind::BigQuery => Self::BigQuery,
            EngineKind::ClickHouse => Self::ClickHouse,
            EngineKind::LibSql => Self::LibSql,
            EngineKind::Redis => Self::Redis,
            EngineKind::MongoDb => Self::MongoDb,
            EngineKind::DuckDb => Self::DuckDb,
            EngineKind::Sqlite => Self::Sqlite,
        }
    }
}

#[derive(Debug, Clone)]
struct DesignerColumn {
    name: String,
    data_type: String,
    is_pk: bool,
    nullable: bool,
    default_val: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BottomTab {
    Output,
    History,
    AuditLog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServerMonitorTab {
    Sessions,
    Locks,
    Roles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellInspectorMode {
    Raw,
    Json,
    Xml,
    Hex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeftToolWindow {
    Database,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SettingsCategory {
    #[default]
    Appearance,
    EditorData,
    Security,
    AiAssistant,
    PluginsUpdates,
}

impl SettingsCategory {
    const ALL: &'static [SettingsCategory] = &[
        Self::Appearance,
        Self::EditorData,
        Self::Security,
        Self::AiAssistant,
        Self::PluginsUpdates,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance & Theme",
            Self::EditorData => "Editor & Data",
            Self::Security => "Database & Security",
            Self::AiAssistant => "AI Assistant",
            Self::PluginsUpdates => "Plugins & Updates",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Appearance => "Color themes, custom JSON skins, font sizes, and workspace layout",
            Self::EditorData => "Query page size, default copy format, keymaps, and Vim mode",
            Self::Security => "Credential vault backend and saved SQL scripts directory",
            Self::AiAssistant => "Opt-in SQL assistant · schema metadata only · zero telemetry",
            Self::PluginsUpdates => {
                "Custom export templates, dialect packs & opt-in release updates"
            }
        }
    }

    fn icon(self) -> UiIcon {
        match self {
            Self::Appearance => UiIcon::DockBottom,
            Self::EditorData => UiIcon::SqlFile,
            Self::Security => UiIcon::DatabaseExplorer,
            Self::AiAssistant => UiIcon::AiSpark,
            Self::PluginsUpdates => UiIcon::Transfer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeDialogKind {
    Connect,
    About,
    Settings,
    HistoryDetail,
    Params,
    Export,
    ErDiagram,
    Ddl,
    SchemaDiff,
    SqlDiff,
    InsertRow,
    Transfer,
    DeleteConnectionConfirm,
    DataCompare,
    DbSearch,
    TableDesigner,
    DumpRestore,
    ImportWizard,
    ProdConfirm,
    Sessions,
    FindUsages,
    CopyTable,
}

#[derive(Debug, Clone, Copy)]
enum DialogWindowState {
    Closed,
    Opening(NativeDialogKind),
    Open(NativeDialogKind, AnyWindowHandle),
}

struct NativeDialogWindow {
    kind: NativeDialogKind,
    workspace: Entity<OpenGripWorkspace>,
    focus_handle: FocusHandle,
    _workspace_obs: Subscription,
}

impl NativeDialogWindow {
    fn new(
        kind: NativeDialogKind,
        workspace: Entity<OpenGripWorkspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let _workspace_obs = cx.observe(&workspace, |_, _, cx| cx.notify());
        Self {
            kind,
            workspace,
            focus_handle,
            _workspace_obs,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.kind;
        self.workspace.update(cx, |ws, cx| {
            ws.close_native_dialog(kind, Some(window), cx);
        });
        window.remove_window();
    }
}

impl Render for NativeDialogWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.workspace.read(cx).active_dialog_kind() != Some(self.kind) {
            window.defer(cx, |window, _| {
                window.remove_window();
            });
            return div().size_full().bg(cx.theme().popover).into_any_element();
        }

        let body = self
            .workspace
            .update(cx, |ws, cx| ws.render_native_dialog_body(self.kind, cx));

        div()
            .id("native-dialog-root")
            .size_full()
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &DismissOverlay, window, cx| {
                this.close(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                this.close(window, cx);
            }))
            .child(body)
            .into_any_element()
    }
}

pub struct OpenGripWorkspace {
    focus_handle: FocusHandle,
    dialog_window_state: DialogWindowState,
    store: Arc<WorkspaceStore>,
    connections: Vec<ConnectionEntry>,
    active_connection_id: Uuid,
    schemas: Vec<SchemaInfo>,
    shared_schemas: SharedSchemas,
    shared_engine: SharedEngine,
    active_schema: Option<String>,
    schema_dropdown_pos: Option<Point<Pixels>>,
    databases: Vec<String>,
    active_database: Option<String>,
    database_dropdown_pos: Option<Point<Pixels>>,
    is_switching_database: bool,
    switching_database_name: Option<String>,
    is_loading_schema: bool,
    connecting_connection_id: Option<Uuid>,
    hidden_schemas_by_conn: HashMap<Uuid, HashSet<String>>,
    sql_lsp: Rc<SqlLspProvider>,
    expanded_tables: HashSet<String>,
    selected_table: Option<String>,
    schema_filter_input: Entity<InputState>,

    scripts_dir: PathBuf,
    saved_scripts: Vec<SavedScript>,

    tabs: Vec<QueryTab>,
    active_tab_idx: usize,
    active_tab_by_conn: HashMap<Uuid, Uuid>,
    next_console_by_conn: HashMap<Uuid, usize>,

    status_notice: Option<String>,
    bottom_tab: BottomTab,
    history_entries: Vec<QueryHistoryEntry>,
    history_search_input: Entity<InputState>,
    history_context_menu: Option<(i64, Point<Pixels>)>,
    history_detail_entry: Option<QueryHistoryEntry>,
    history_detail_editor: Entity<EditorState>,
    editor_context_menu: Option<Point<Pixels>>,
    tab_context_menu: Option<(Uuid, Point<Pixels>)>,
    renaming_tab_id: Option<Uuid>,
    tab_rename_input: Entity<InputState>,

    // Cell Inspector & Inline Editor
    show_inspector: bool,
    inspector_mode: CellInspectorMode,
    inspector_editor: Entity<EditorState>,
    audit_log: Vec<SqlAuditEntry>,
    next_audit_id: u64,
    show_usages_modal: bool,
    usages_symbol: String,
    usages_results: Vec<ScriptUsage>,
    designer_alter_target: Option<TableInfo>,
    designer_alter_ops: Vec<AlterTableOp>,
    monitor_tab: ServerMonitorTab,
    locks_list: Vec<LockInfo>,
    roles_list: Vec<RoleInfo>,
    schema_diff_excluded: HashSet<usize>,
    show_copy_table_modal: bool,
    copy_table_source: Option<TableInfo>,
    copy_table_target_conn_idx: usize,
    copy_table_status: Option<String>,
    // v0.16.0: Git panel, Plugins & Opt-in Auto-Updater
    git_repo_status: GitRepoStatus,
    git_commit_input: Entity<InputState>,
    loaded_plugins: Vec<OpenGripPlugin>,
    update_check_status: Option<String>,
    inline_edit_active: bool,
    inline_edit_input: Entity<InputState>,
    cell_edit_error: Option<String>,
    date_picker_open: bool,
    date_picker_year: i32,
    date_picker_month: u32,
    date_picker_time: String,

    // Query Parameters Prompt Modal (:name, $1, ?)
    show_params_modal: bool,
    pending_param_statements: Vec<String>,
    param_inputs: Vec<(String, Entity<InputState>)>,
    recent_param_values: HashMap<String, String>,

    // SQL Diff Preview Modal (transactional commit)
    show_diff_modal: bool,
    diff_preview_editor: Entity<EditorState>,
    is_committing: bool,

    // Insert Row Modal
    show_insert_modal: bool,
    insert_row_editor: Entity<EditorState>,
    insert_error: Option<String>,

    // Phase 6: ER Diagram, DDL Inspector, and Schema Diff Modals
    show_er_modal: bool,
    er_zoom: f32,
    er_pan: (f32, f32),
    show_ddl_modal: bool,
    ddl_table: Option<TableInfo>,
    ddl_object_title: Option<String>,
    ddl_editor: Entity<EditorState>,
    ddl_add_col_name: Entity<InputState>,
    ddl_add_col_type: Entity<InputState>,

    show_schema_diff_modal: bool,
    diff_source_idx: usize,
    diff_target_idx: usize,
    schema_diff_result: Option<SchemaDiff>,
    schema_diff_editor: Entity<EditorState>,
    schema_diff_status: Option<String>,
    is_diffing: bool,

    // Command Palette (Cmd+K)
    show_palette: bool,
    palette_input: Entity<InputState>,
    palette_items: Vec<PaletteItem>,
    palette_selected: usize,

    // Connection Dialog (New & Edit)
    show_connect_modal: bool,
    editing_connection_id: Option<Uuid>,
    connect_engine: ConnectFormEngine,
    connect_read_only: bool,
    connect_save: bool,
    connect_env: EnvironmentTag,
    connect_ssl: SslMode,
    connect_use_ssh: bool,
    connect_ssh_use_agent: bool,
    connect_name_input: Entity<InputState>,
    connect_folder_input: Entity<InputState>,
    connect_host_input: Entity<InputState>,
    connect_port_input: Entity<InputState>,
    connect_db_input: Entity<InputState>,
    connect_user_input: Entity<InputState>,
    connect_password_input: Entity<InputState>,
    connect_uri_input: Entity<InputState>,
    connect_url_show_secret: bool,
    connect_syncing_fields: bool,
    connect_ssh_host_input: Entity<InputState>,
    connect_ssh_user_input: Entity<InputState>,
    connect_ssh_key_input: Entity<InputState>,
    connect_error: Option<String>,
    connect_test_result: Option<Result<String, String>>,
    is_testing_connection: bool,
    is_connecting: bool,

    // Connections Import / Export & DataGrip Importer Modal
    show_transfer_modal: bool,
    transfer_status: Option<Result<String, String>>,
    detected_datagrip_dirs: Vec<DetectedDataGripDir>,

    // Right-click Context Menu & Delete Confirmation for Sidebar Connections & Tables
    conn_context_menu: Option<(Uuid, Point<Pixels>)>,
    table_context_menu: Option<(TableInfo, Point<Pixels>)>,
    pending_open_export_tab: Option<Uuid>,
    confirm_delete_connection: Option<Uuid>,

    // Results Copy Format Dropdown & DataGrip-style Export / Download Dialog
    copy_format: DataExtractorFormat,
    copy_include_headers: bool,
    copy_format_menu_pos: Option<Point<Pixels>>,
    show_export_modal: bool,
    export_format: DataExtractorFormat,
    export_include_headers: bool,
    export_delimiter: CsvDelimiter,
    export_selected_only: bool,
    export_all_no_limit: bool,
    export_is_fetching_all: bool,
    export_preview_editor: Entity<EditorState>,

    // P1: Flexible Layouts, Data Compare, DB Search & Keymaps
    show_sidebar: bool,
    left_tool_window: LeftToolWindow,
    results_on_right: bool,
    split_editor_tab_id: Option<Uuid>,
    show_data_compare_modal: bool,
    data_compare_left_idx: usize,
    data_compare_right_idx: usize,
    data_compare_result: Option<DataDiff>,
    show_db_search_modal: bool,
    db_search_input: Entity<InputState>,
    keymap_preset: String,

    // P2: Visual Table Designer, Dump/Restore, Import Wizard, Production Guard
    show_table_designer_modal: bool,
    designer_table_name: Entity<InputState>,
    designer_col_name: Entity<InputState>,
    designer_col_type: Entity<InputState>,
    designer_col_default: Entity<InputState>,
    designer_col_pk: bool,
    designer_col_nullable: bool,
    designer_columns: Vec<DesignerColumn>,
    show_dump_modal: bool,
    dump_tools: NativeDumpTools,
    dump_status: Option<Result<String, String>>,
    is_dumping: bool,
    show_import_wizard_modal: bool,
    import_wizard_data: Option<ParsedImportData>,
    import_wizard_table_input: Entity<InputState>,
    import_wizard_create_table: bool,
    import_wizard_status: Option<Result<String, String>>,
    show_prod_confirm_modal: bool,
    prod_confirm_statements: Vec<String>,
    prod_confirm_warnings: Vec<String>,
    prod_confirm_input: Entity<InputState>,

    // P3: GPU Charts, Live Session Monitor, Custom Themes, Custom Extractor Templates, Vim Mode & Opt-In AI
    show_chart_view: bool,
    chart_kind: ChartKind,
    chart_y_col: Option<usize>,
    vim_mode: bool,
    vim_insert: bool,
    custom_themes: Vec<CustomThemeDef>,
    active_custom_theme_id: Option<String>,
    show_sessions_modal: bool,
    sessions_list: Vec<SessionInfo>,
    sessions_loading: bool,
    sessions_error: Option<String>,
    export_use_custom_template: bool,
    export_tpl_header: Entity<InputState>,
    export_tpl_row: Entity<InputState>,
    export_tpl_footer: Entity<InputState>,
    ai_enabled: bool,
    ai_provider: AiProvider,
    ai_endpoint_input: Entity<InputState>,
    ai_model_input: Entity<InputState>,
    ai_ollama_model: String,
    ollama_models: Vec<String>,
    ollama_models_loading: bool,
    ollama_models_error: Option<String>,
    ollama_dropdown_open_sidebar: bool,
    ollama_dropdown_open_settings: bool,
    ai_key_input: Entity<InputState>,
    show_ai_sidebar: bool,
    ai_show_history: bool,
    ai_history: Vec<AiHistoryEntry>,
    ai_active_prompt: Option<String>,
    ai_prompt_input: Entity<EditorState>,
    ai_response: String,
    ai_loading: bool,
    ai_error: Option<String>,

    // Settings Dialog & Persisted Preferences
    show_about_modal: bool,
    show_settings_modal: bool,
    settings_category: SettingsCategory,
    settings_max_rows_input: Entity<InputState>,
    settings_max_rows_error: Option<String>,
    sidebar_focus_handle: FocusHandle,
    copied_connection_template: Option<ConnectionConfig>,
    connect_engine_dropdown_open: bool,
    results_focus_handle: FocusHandle,
    pending_focus_results: bool,
    theme_preset: ThemePreset,
    max_rows: usize,
    editor_font_size: f32,
    grid_font_size: f32,
    compact_rows: bool,
    _subscriptions: Vec<Subscription>,
}

impl OpenGripWorkspace {
    pub fn new(startup_paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = Arc::new(WorkspaceStore::open_default().unwrap_or_else(|err| {
            tracing::warn!("Falling back to in-memory WorkspaceStore: {err}");
            WorkspaceStore::open_in_memory().expect("In-memory workspace store must open")
        }));

        let theme_preset = store
            .get_setting(THEME_SETTING_KEY)
            .ok()
            .flatten()
            .map(|id| ThemePreset::from_id(&id))
            .unwrap_or_default();
        theme_preset.apply(Some(window), cx);

        let max_rows = store
            .get_setting(MAX_ROWS_SETTING_KEY)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_MAX_ROWS);

        let copy_format = store
            .get_setting(COPY_FORMAT_SETTING_KEY)
            .ok()
            .flatten()
            .map(|id| DataExtractorFormat::from_id(&id))
            .unwrap_or_default();

        let editor_font_size = store
            .get_setting(EDITOR_FONT_SIZE_KEY)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|&v| (10.0..=22.0).contains(&v))
            .unwrap_or(13.0);
        Theme::global_mut(cx).mono_font_size = px(editor_font_size);
        let grid_font_size = store
            .get_setting(GRID_FONT_SIZE_KEY)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|&v| (10.0..=20.0).contains(&v))
            .unwrap_or(12.0);
        let ai_history = store.list_ai_history(100).unwrap_or_default();
        let compact_rows = store
            .get_setting(COMPACT_ROWS_KEY)
            .ok()
            .flatten()
            .map(|v| v != "false")
            .unwrap_or(true);
        let results_on_right = store
            .get_setting(RESULTS_ON_RIGHT_KEY)
            .ok()
            .flatten()
            .map(|v| v == "true")
            .unwrap_or(false);
        let keymap_preset = store
            .get_setting(KEYMAP_PRESET_KEY)
            .ok()
            .flatten()
            .unwrap_or_else(|| "macos".to_string());
        let vim_mode = store
            .get_setting(VIM_MODE_KEY)
            .ok()
            .flatten()
            .map(|v| v == "true")
            .unwrap_or(false);
        let ai_enabled = store
            .get_setting(AI_ENABLED_KEY)
            .ok()
            .flatten()
            .map(|v| v == "true")
            .unwrap_or(false);
        let ai_provider = store
            .get_setting(AI_PROVIDER_KEY)
            .ok()
            .flatten()
            .map(|v| AiProvider::from_id(&v))
            .unwrap_or(AiProvider::Ollama);
        let ai_endpoint_val = store
            .get_setting(AI_ENDPOINT_KEY)
            .ok()
            .flatten()
            .unwrap_or_else(|| ai_provider.default_endpoint().to_string());
        let ai_model_val = store
            .get_setting(AI_MODEL_KEY)
            .ok()
            .flatten()
            .unwrap_or_else(|| ai_provider.default_model().to_string());
        let custom_tpl_header_val = store
            .get_setting(CUSTOM_TPL_HEADER_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        let custom_tpl_row_val = store
            .get_setting(CUSTOM_TPL_ROW_KEY)
            .ok()
            .flatten()
            .unwrap_or_else(|| "- #{{_row}}: {{0}} | {{1}}".to_string());
        let custom_tpl_footer_val = store
            .get_setting(CUSTOM_TPL_FOOTER_KEY)
            .ok()
            .flatten()
            .unwrap_or_default();
        let custom_themes = load_custom_themes();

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
            auto_commit: true,
            in_transaction: false,
            uncommitted_changes: 0,
        }];

        if let Ok(saved) = store.list_connections_lazy() {
            for cfg in saved {
                connections.push(ConnectionEntry {
                    config: cfg,
                    driver: None,
                    is_demo: false,
                    auto_commit: true,
                    in_transaction: false,
                    uncommitted_changes: 0,
                });
            }
        }

        let history_entries = store
            .list_history(Some(demo_id), None, 100)
            .unwrap_or_default();

        let shared_schemas: SharedSchemas = Arc::new(RwLock::new(Vec::new()));
        let shared_engine: SharedEngine = Arc::new(RwLock::new(EngineKind::Sqlite));
        let sql_lsp = Rc::new(SqlLspProvider::new(
            Arc::clone(&shared_schemas),
            Arc::clone(&shared_engine),
        ));

        let valid_conn_ids: HashSet<Uuid> = connections.iter().map(|c| c.config.id).collect();
        let saved_consoles = store.list_consoles(None).unwrap_or_default();

        let mut tabs: Vec<QueryTab> = Vec::new();
        let mut active_tab_by_conn: HashMap<Uuid, Uuid> = HashMap::new();
        let mut next_console_by_conn: HashMap<Uuid, usize> = HashMap::new();

        for saved in saved_consoles {
            if !valid_conn_ids.contains(&saved.connection_id) {
                continue;
            }
            let mut tab = QueryTab::new(
                saved.title.clone(),
                TabKind::Console,
                saved.connection_id,
                saved.sql,
                saved.file_path,
                None,
                sql_lsp.clone(),
                window,
                cx,
            );
            tab.id = saved.id;
            if saved.is_active || !active_tab_by_conn.contains_key(&saved.connection_id) {
                active_tab_by_conn.insert(saved.connection_id, tab.id);
            }
            if let Some(num) = parse_console_number(&saved.title) {
                let next_entry = next_console_by_conn.entry(saved.connection_id).or_insert(1);
                if num + 1 > *next_entry {
                    *next_entry = num + 1;
                }
            }
            tabs.push(tab);
        }

        let demo_has_console = tabs.iter().any(|t| t.connection_id == demo_id);
        if !demo_has_console {
            let first_tab = QueryTab::new(
                "console-1.sql",
                TabKind::Console,
                demo_id,
                DEMO_INITIAL_SQL,
                None,
                None,
                sql_lsp.clone(),
                window,
                cx,
            );
            active_tab_by_conn.insert(demo_id, first_tab.id);
            next_console_by_conn.insert(demo_id, 2);
            tabs.insert(0, first_tab);
        }

        for tab in &tabs {
            tab.set_grid_font_size(grid_font_size, cx);
        }

        let active_tab_idx = active_tab_by_conn
            .get(&demo_id)
            .and_then(|tid| tabs.iter().position(|t| t.id == *tid))
            .unwrap_or(0);

        let history_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter history for this connection...")
        });
        let schema_filter_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("Filter tables, views, indexes..."));
        let inline_edit_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Edit cell value (Enter to stage, Esc to cancel)")
        });
        let palette_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Jump to table, connection, script, export, or command...")
        });
        let inspector_editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("json")
                .submit_on_enter(true)
        });
        let diff_preview_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        let insert_row_editor = cx.new(|cx| EditorState::new(window, cx).language("json"));
        let ddl_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        let history_detail_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        let tab_rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("console.sql"));
        let git_commit_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Commit message..."));
        let git_repo_status = git_status(&scripts_dir);
        let loaded_plugins = load_plugins(&default_plugins_dir());
        let ddl_add_col_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("new_column_name"));
        let ddl_add_col_type = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("TEXT / INTEGER / TIMESTAMPTZ")
                .default_value("TEXT")
        });
        let schema_diff_editor = cx.new(|cx| EditorState::new(window, cx).language("sql"));
        let export_preview_editor = cx.new(|cx| EditorState::new(window, cx).language("text"));
        let settings_max_rows_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("500")
                .default_value(max_rows.to_string())
        });
        let db_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search tables, views, columns, indexes, triggers, routines...")
        });
        let designer_table_name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("new_table_name")
                .default_value("audit_events")
        });
        let designer_col_name = cx.new(|cx| InputState::new(window, cx).placeholder("column_name"));
        let designer_col_type = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("TEXT / INTEGER / TIMESTAMP")
                .default_value("TEXT")
        });
        let designer_col_default =
            cx.new(|cx| InputState::new(window, cx).placeholder("Default (optional)"));
        let import_wizard_table_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Target table name")
                .default_value("imported_data")
        });
        let prod_confirm_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Type exact connection name to confirm")
        });
        let export_tpl_header = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional header (e.g. <ul>)")
                .default_value(custom_tpl_header_val)
        });
        let export_tpl_row = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Row template using {{col_name}} or {{0}}")
                .default_value(custom_tpl_row_val)
        });
        let export_tpl_footer = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional footer (e.g. </ul>)")
                .default_value(custom_tpl_footer_val)
        });
        let ai_endpoint_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://localhost:11434/api/generate")
                .default_value(ai_endpoint_val)
        });
        let ai_model_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("qwen2.5-coder:7b")
                .default_value(ai_model_val.clone())
        });
        let ai_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional API key (leave empty for local Ollama)")
                .masked(true)
        });
        let ai_prompt_input = cx.new(|cx| {
            EditorState::new(window, cx)
                .placeholder("Ask in natural language... (↵ send · ⇧↵ newline)")
                .submit_on_enter(true)
        });

        let connect_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Connection name (e.g. Prod Postgres)")
                .default_value("Local Postgres")
        });
        let connect_folder_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Folder (optional)"));
        let connect_host_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("localhost")
                .default_value("localhost")
        });
        let connect_port_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("5432")
                .default_value("5432")
        });
        let connect_db_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("postgres (optional — leave empty for all DBs)")
                .default_value("postgres")
        });
        let connect_user_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("postgres")
                .default_value("postgres")
        });
        let connect_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Password (saved in Keychain)")
                .masked(true)
        });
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
        let insp_sub = cx.subscribe_in(
            &inspector_editor,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift, .. } = ev {
                    if !shift && ws.show_inspector && ws.is_active_tab_editable() {
                        ws.apply_inspector_cell_edit(false, window, cx);
                    }
                }
            },
        );

        let host_sub = cx.subscribe_in(
            &connect_host_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    ws.sync_url_from_structured_fields(window, cx);
                }
            },
        );
        let port_sub = cx.subscribe_in(
            &connect_port_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    ws.sync_url_from_structured_fields(window, cx);
                }
            },
        );
        let db_sub = cx.subscribe_in(
            &connect_db_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    ws.sync_url_from_structured_fields(window, cx);
                }
            },
        );
        let user_sub = cx.subscribe_in(
            &connect_user_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    ws.sync_url_from_structured_fields(window, cx);
                }
            },
        );
        let pass_sub = cx.subscribe_in(
            &connect_password_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    ws.sync_url_from_structured_fields(window, cx);
                }
            },
        );
        let uri_sub = cx.subscribe_in(
            &connect_uri_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    ws.sync_structured_fields_from_url(window, cx);
                }
            },
        );

        let schema_filter_sub = cx.subscribe(&schema_filter_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let db_search_sub = cx.subscribe(&db_search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let inline_edit_sub = cx.subscribe_in(
            &inline_edit_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) && ws.inline_edit_active {
                    ws.commit_inline_cell_edit(false, window, cx);
                }
            },
        );

        let ai_prompt_sub = cx.subscribe(&ai_prompt_input, |ws, _, ev: &InputEvent, cx| {
            if let InputEvent::PressEnter { shift, .. } = ev {
                if !shift && !ws.ai_loading {
                    ws.run_ai_sql_request(cx);
                }
            }
        });
        let tab_rename_sub = cx.subscribe(&tab_rename_input, |ws, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur)
                && ws.renaming_tab_id.is_some()
            {
                ws.commit_rename_tab(cx);
            }
        });

        let settings_max_rows_sub =
            cx.subscribe(&settings_max_rows_input, |ws, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    let raw = inp.read(cx).value().trim().to_string();
                    match raw.parse::<usize>() {
                        Ok(val) if val > 0 => {
                            ws.settings_max_rows_error = None;
                            ws.set_max_rows(val, cx);
                        }
                        _ => {
                            ws.settings_max_rows_error =
                                Some("Enter a positive whole number (e.g. 500)".to_string());
                            cx.notify();
                        }
                    }
                }
            });

        let saved_count = connections.len().saturating_sub(1);
        let init_notice = if saved_count > 0 {
            format!("Ready — Demo SQLite · {saved_count} saved connection(s) · ⌘K Palette")
        } else {
            "Ready — Demo SQLite active · Click ▶ on a table to filter & edit rows".to_string()
        };

        let mut workspace = Self {
            focus_handle: cx.focus_handle(),
            store,
            connections,
            active_connection_id: demo_id,
            schemas: Vec::new(),
            shared_schemas,
            shared_engine,
            active_schema: None,
            schema_dropdown_pos: None,
            databases: Vec::new(),
            active_database: None,
            database_dropdown_pos: None,
            is_switching_database: false,
            switching_database_name: None,
            is_loading_schema: false,
            connecting_connection_id: None,
            hidden_schemas_by_conn: HashMap::new(),
            sql_lsp,
            expanded_tables: HashSet::new(),
            selected_table: None,
            schema_filter_input,
            scripts_dir,
            saved_scripts,
            tabs,
            active_tab_idx,
            active_tab_by_conn,
            next_console_by_conn,
            status_notice: Some(init_notice),
            bottom_tab: BottomTab::Output,
            history_entries,
            history_search_input,
            history_context_menu: None,
            history_detail_entry: None,
            history_detail_editor,
            editor_context_menu: None,
            tab_context_menu: None,
            renaming_tab_id: None,
            tab_rename_input,
            show_inspector: false,
            inspector_mode: CellInspectorMode::Raw,
            inspector_editor,
            audit_log: Vec::new(),
            next_audit_id: 1,
            show_usages_modal: false,
            usages_symbol: String::new(),
            usages_results: Vec::new(),
            designer_alter_target: None,
            designer_alter_ops: Vec::new(),
            monitor_tab: ServerMonitorTab::Sessions,
            locks_list: Vec::new(),
            roles_list: Vec::new(),
            schema_diff_excluded: HashSet::new(),
            show_copy_table_modal: false,
            copy_table_source: None,
            copy_table_target_conn_idx: 0,
            copy_table_status: None,
            git_repo_status,
            git_commit_input,
            loaded_plugins,
            update_check_status: None,
            inline_edit_active: false,
            inline_edit_input,
            cell_edit_error: None,
            date_picker_open: false,
            date_picker_year: 2026,
            date_picker_month: 12,
            date_picker_time: "00:00:00".to_string(),
            show_params_modal: false,
            pending_param_statements: Vec::new(),
            param_inputs: Vec::new(),
            recent_param_values: HashMap::new(),
            show_diff_modal: false,
            diff_preview_editor,
            is_committing: false,
            show_insert_modal: false,
            insert_row_editor,
            insert_error: None,
            show_er_modal: false,
            er_zoom: 1.0,
            er_pan: (0.0, 0.0),
            show_ddl_modal: false,
            ddl_table: None,
            ddl_object_title: None,
            ddl_editor,
            ddl_add_col_name,
            ddl_add_col_type,
            show_schema_diff_modal: false,
            diff_source_idx: 0,
            diff_target_idx: 0,
            schema_diff_result: None,
            schema_diff_editor,
            schema_diff_status: None,
            is_diffing: false,
            show_palette: false,
            dialog_window_state: DialogWindowState::Closed,
            palette_input,
            palette_items: Vec::new(),
            palette_selected: 0,
            show_connect_modal: false,
            editing_connection_id: None,
            connect_engine: ConnectFormEngine::Postgres,
            connect_read_only: false,
            connect_save: true,
            connect_env: EnvironmentTag::Development,
            connect_ssl: SslMode::Prefer,
            connect_use_ssh: false,
            connect_ssh_use_agent: false,
            connect_name_input,
            connect_folder_input,
            connect_host_input,
            connect_port_input,
            connect_db_input,
            connect_user_input,
            connect_password_input,
            connect_uri_input,
            connect_url_show_secret: false,
            connect_syncing_fields: false,
            connect_ssh_host_input,
            connect_ssh_user_input,
            connect_ssh_key_input,
            connect_error: None,
            connect_test_result: None,
            is_testing_connection: false,
            is_connecting: false,
            show_transfer_modal: false,
            transfer_status: None,
            detected_datagrip_dirs: Vec::new(),
            conn_context_menu: None,
            table_context_menu: None,
            pending_open_export_tab: None,
            confirm_delete_connection: None,
            copy_format,
            copy_include_headers: true,
            copy_format_menu_pos: None,
            show_export_modal: false,
            export_format: copy_format,
            export_include_headers: true,
            export_delimiter: CsvDelimiter::Comma,
            export_selected_only: false,
            export_all_no_limit: false,
            export_is_fetching_all: false,
            export_preview_editor,
            show_sidebar: true,
            left_tool_window: LeftToolWindow::Database,
            results_on_right,
            split_editor_tab_id: None,
            show_data_compare_modal: false,
            data_compare_left_idx: 0,
            data_compare_right_idx: 1,
            data_compare_result: None,
            show_db_search_modal: false,
            db_search_input,
            keymap_preset,
            show_table_designer_modal: false,
            designer_table_name,
            designer_col_name,
            designer_col_type,
            designer_col_default,
            designer_col_pk: false,
            designer_col_nullable: true,
            designer_columns: vec![
                DesignerColumn {
                    name: "id".to_string(),
                    data_type: "INTEGER".to_string(),
                    is_pk: true,
                    nullable: false,
                    default_val: String::new(),
                },
                DesignerColumn {
                    name: "created_at".to_string(),
                    data_type: "TIMESTAMP".to_string(),
                    is_pk: false,
                    nullable: false,
                    default_val: "CURRENT_TIMESTAMP".to_string(),
                },
            ],
            show_dump_modal: false,
            dump_tools: detect_native_dump_tools(),
            dump_status: None,
            is_dumping: false,
            show_import_wizard_modal: false,
            import_wizard_data: None,
            import_wizard_table_input,
            import_wizard_create_table: true,
            import_wizard_status: None,
            show_prod_confirm_modal: false,
            prod_confirm_statements: Vec::new(),
            prod_confirm_warnings: Vec::new(),
            prod_confirm_input,
            show_chart_view: false,
            chart_kind: ChartKind::Bar,
            chart_y_col: None,
            vim_mode,
            vim_insert: true,
            custom_themes,
            active_custom_theme_id: None,
            show_sessions_modal: false,
            sessions_list: Vec::new(),
            sessions_loading: false,
            sessions_error: None,
            export_use_custom_template: false,
            export_tpl_header,
            export_tpl_row,
            export_tpl_footer,
            ai_enabled,
            ai_provider,
            ai_endpoint_input,
            ai_model_input,
            ai_ollama_model: ai_model_val,
            ollama_models: Vec::new(),
            ollama_models_loading: false,
            ollama_models_error: None,
            ollama_dropdown_open_sidebar: false,
            ollama_dropdown_open_settings: false,
            ai_key_input,
            show_ai_sidebar: false,
            ai_show_history: false,
            ai_history,
            ai_active_prompt: None,
            ai_prompt_input,
            ai_response: String::new(),
            ai_loading: false,
            ai_error: None,
            show_about_modal: false,
            show_settings_modal: false,
            settings_category: SettingsCategory::Appearance,
            settings_max_rows_input,
            settings_max_rows_error: None,
            sidebar_focus_handle: cx.focus_handle(),
            copied_connection_template: None,
            connect_engine_dropdown_open: false,
            results_focus_handle: cx.focus_handle(),
            pending_focus_results: false,
            theme_preset,
            max_rows,
            editor_font_size,
            grid_font_size,
            compact_rows,
            _subscriptions: vec![
                hist_sub,
                pal_sub,
                insp_sub,
                ai_prompt_sub,
                tab_rename_sub,
                host_sub,
                port_sub,
                db_sub,
                user_sub,
                pass_sub,
                uri_sub,
                schema_filter_sub,
                db_search_sub,
                inline_edit_sub,
                settings_max_rows_sub,
            ],
        };

        for idx in 0..workspace.tabs.len() {
            workspace.subscribe_tab_events(idx, window, cx);
        }
        if !demo_has_console {
            workspace.persist_consoles_for_connection(demo_id, cx);
        }
        workspace.refresh_schema(cx);
        if startup_paths.is_empty() {
            workspace.run_active_tab_smart(cx);
        } else {
            for path in &startup_paths {
                workspace.open_external_path(path, window, cx);
            }
        }
        workspace
    }

    fn subscribe_tab_events(
        &mut self,
        tab_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs[tab_idx].set_grid_font_size(self.grid_font_size, cx);
        let tab_id = self.tabs[tab_idx].id;
        let table_state = self.tabs[tab_idx].table_state.clone();
        let editor_state = self.tabs[tab_idx].editor_state.clone();
        let where_input = self.tabs[tab_idx].filter_where_input.clone();
        let order_input = self.tabs[tab_idx].filter_order_input.clone();

        let editor_sub = cx.subscribe(&editor_state, move |ws, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                ws.refresh_tab_diagnostics(tab_id, cx);
                ws.persist_single_console(tab_id, cx);
            }
        });
        let table_sub = cx.subscribe_in(
            &table_state,
            window,
            move |ws, _, ev: &TableEvent, window, cx| match *ev {
                TableEvent::SelectCell(row_ix, col_ix) => {
                    ws.on_cell_selected(tab_id, row_ix, col_ix, false, window, cx);
                }
                TableEvent::DoubleClickedCell(row_ix, col_ix) => {
                    ws.on_cell_selected(tab_id, row_ix, col_ix, true, window, cx);
                }
                _ => {}
            },
        );
        let where_sub = cx.subscribe_in(
            &where_input,
            window,
            move |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    ws.apply_table_filters(true, window, cx);
                }
            },
        );
        let order_sub = cx.subscribe_in(
            &order_input,
            window,
            move |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    ws.apply_table_filters(true, window, cx);
                }
            },
        );

        self._subscriptions.push(editor_sub);
        self._subscriptions.push(table_sub);
        self._subscriptions.push(where_sub);
        self._subscriptions.push(order_sub);
    }

    fn refresh_tab_diagnostics(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(idx) = self.tab_idx_by_id(tab_id) else {
            return;
        };
        let engine = self
            .connection_by_id(self.tabs[idx].connection_id)
            .map(|c| c.config.engine())
            .unwrap_or(EngineKind::Sqlite);
        let schemas = self.schemas.clone();
        self.tabs[idx].editor_state.update(cx, |ed, _| {
            sync_editor_diagnostics(ed, engine, &schemas);
        });
    }

    fn format_active_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.active_tab().editor_state.read(cx).value().to_string();
        let formatted = format_sql(&raw);
        let tab_id = self.active_tab().id;
        self.active_tab().editor_state.update(cx, |ed, cx| {
            ed.set_value(formatted, window, cx);
        });
        self.refresh_tab_diagnostics(tab_id, cx);
        self.persist_single_console(tab_id, cx);
        self.status_notice = Some("Formatted SQL query".to_string());
        cx.notify();
    }

    fn open_sql_in_new_tab(
        &mut self,
        title: impl Into<String>,
        sql: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = QueryTab::new(
            title,
            TabKind::Console,
            self.active_connection_id,
            sql,
            None,
            None,
            self.sql_lsp.clone(),
            window,
            cx,
        );
        let tab_id = tab.id;
        let conn_id = self.active_connection_id;
        self.tabs.push(tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab_idx = new_idx;
        self.active_tab_by_conn.insert(conn_id, tab_id);
        self.subscribe_tab_events(new_idx, window, cx);
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    fn persist_single_console(&self, tab_id: Uuid, cx: &App) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
            return;
        };
        if tab.kind != TabKind::Console {
            return;
        }
        let conn_id = tab.connection_id;
        let position = self
            .tabs
            .iter()
            .filter(|t| t.connection_id == conn_id && t.kind == TabKind::Console)
            .position(|t| t.id == tab_id)
            .unwrap_or(0);
        let is_active = self.active_tab_by_conn.get(&conn_id) == Some(&tab_id);
        let sql = tab.editor_state.read(cx).value().to_string();
        let _ = self.store.save_console(&SavedConsole {
            id: tab.id,
            connection_id: conn_id,
            title: tab.title.clone(),
            sql,
            file_path: tab.file_path.clone(),
            position,
            is_active,
        });
    }

    fn persist_consoles_for_connection(&self, conn_id: Uuid, cx: &App) {
        let active_id = self.active_tab_by_conn.get(&conn_id).copied();
        let consoles: Vec<SavedConsole> = self
            .tabs
            .iter()
            .filter(|t| t.connection_id == conn_id && t.kind == TabKind::Console)
            .enumerate()
            .map(|(position, tab)| SavedConsole {
                id: tab.id,
                connection_id: conn_id,
                title: tab.title.clone(),
                sql: tab.editor_state.read(cx).value().to_string(),
                file_path: tab.file_path.clone(),
                position,
                is_active: active_id == Some(tab.id),
            })
            .collect();
        let _ = self
            .store
            .replace_consoles_for_connection(conn_id, &consoles);
    }

    pub(crate) fn persist_all_consoles(&self, cx: &App) {
        for entry in &self.connections {
            self.persist_consoles_for_connection(entry.config.id, cx);
        }
    }

    pub(crate) fn persist_window_size(&self, size: Size<Pixels>) {
        let width = f32::from(size.width).round().clamp(960.0, 2560.0);
        let height = f32::from(size.height).round().clamp(640.0, 1600.0);
        let _ = self
            .store
            .set_setting(WINDOW_WIDTH_KEY, &format!("{width:.0}"));
        let _ = self
            .store
            .set_setting(WINDOW_HEIGHT_KEY, &format!("{height:.0}"));
    }

    fn explain_active_query(&mut self, cx: &mut Context<Self>) {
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
        if target_sql.is_empty() {
            return;
        }

        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = entry.driver else {
            self.status_notice = Some("Connect to a database first to run EXPLAIN".to_string());
            cx.notify();
            return;
        };

        let engine = entry.config.engine();
        let explain_sql = build_explain_sql(&target_sql, engine);
        self.active_tab_mut().is_running = true;
        self.active_tab_mut().last_error = None;
        self.bottom_tab = BottomTab::Output;
        self.status_notice = Some(format!(
            "Profiling query plan ({})...",
            engine.display_name()
        ));
        cx.notify();

        let max_rows = self.max_rows;
        let rx =
            runtime::spawn_db(async move { driver.execute_query(&explain_sql, max_rows).await });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                    ws.tabs[idx].is_running = false;
                    match outcome {
                        Ok(res) => {
                            let plan = parse_explain_result(&target_sql, engine, &res);
                            let nodes = plan.node_count();
                            let bnecks = plan.bottleneck_count();
                            let table_hint = ws
                                .resolve_table_for_select(&target_sql, engine)
                                .map(|t| t.name);
                            let label = match table_hint {
                                Some(t) => format!("Explain · {t}"),
                                None => "Explain".to_string(),
                            };
                            ws.tabs[idx].push_replacing_unpinned(vec![
                                StatementResult::new_explain(label, target_sql, plan),
                            ]);
                            ws.bottom_tab = BottomTab::Output;
                            ws.status_notice = Some(format!(
                                "EXPLAIN complete — {nodes} plan node(s), {bnecks} bottleneck(s)"
                            ));
                        }
                        Err(err) => {
                            ws.tabs[idx].last_error = Some(format!("EXPLAIN failed: {err}"));
                            ws.bottom_tab = BottomTab::Output;
                            ws.status_notice = Some("EXPLAIN failed".to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn has_open_modal(&self) -> bool {
        self.show_palette || self.active_dialog_kind().is_some()
    }

    fn active_dialog_kind(&self) -> Option<NativeDialogKind> {
        if self.confirm_delete_connection.is_some() {
            Some(NativeDialogKind::DeleteConnectionConfirm)
        } else if self.show_prod_confirm_modal {
            Some(NativeDialogKind::ProdConfirm)
        } else if self.show_params_modal {
            Some(NativeDialogKind::Params)
        } else if self.history_detail_entry.is_some() {
            Some(NativeDialogKind::HistoryDetail)
        } else if self.show_connect_modal {
            Some(NativeDialogKind::Connect)
        } else if self.show_settings_modal {
            Some(NativeDialogKind::Settings)
        } else if self.show_about_modal {
            Some(NativeDialogKind::About)
        } else if self.show_export_modal {
            Some(NativeDialogKind::Export)
        } else if self.show_transfer_modal {
            Some(NativeDialogKind::Transfer)
        } else if self.show_er_modal {
            Some(NativeDialogKind::ErDiagram)
        } else if self.show_ddl_modal {
            Some(NativeDialogKind::Ddl)
        } else if self.show_schema_diff_modal {
            Some(NativeDialogKind::SchemaDiff)
        } else if self.show_diff_modal {
            Some(NativeDialogKind::SqlDiff)
        } else if self.show_insert_modal {
            Some(NativeDialogKind::InsertRow)
        } else if self.show_data_compare_modal {
            Some(NativeDialogKind::DataCompare)
        } else if self.show_db_search_modal {
            Some(NativeDialogKind::DbSearch)
        } else if self.show_table_designer_modal {
            Some(NativeDialogKind::TableDesigner)
        } else if self.show_dump_modal {
            Some(NativeDialogKind::DumpRestore)
        } else if self.show_import_wizard_modal {
            Some(NativeDialogKind::ImportWizard)
        } else if self.show_sessions_modal {
            Some(NativeDialogKind::Sessions)
        } else if self.show_usages_modal {
            Some(NativeDialogKind::FindUsages)
        } else if self.show_copy_table_modal {
            Some(NativeDialogKind::CopyTable)
        } else {
            None
        }
    }

    fn native_dialog_spec(&self, kind: NativeDialogKind) -> (String, Size<Pixels>, bool) {
        match kind {
            NativeDialogKind::Connect => {
                let title = if self.editing_connection_id.is_some() {
                    "Edit Database Connection"
                } else {
                    "New Database Connection"
                };
                (title.to_string(), size(px(720.), px(640.)), true)
            }
            NativeDialogKind::About => (
                "About OpenGrip".to_string(),
                size(px(400.), px(420.)),
                false,
            ),
            NativeDialogKind::Settings => ("Settings".to_string(), size(px(860.), px(620.)), true),
            NativeDialogKind::HistoryDetail => {
                let title = self
                    .history_detail_entry
                    .as_ref()
                    .map(|e| format!("Query Execution Details — {}", e.connection_name))
                    .unwrap_or_else(|| "Query Execution Details".to_string());
                (title, size(px(700.), px(540.)), true)
            }
            NativeDialogKind::Params => (
                "Query Parameters".to_string(),
                size(px(480.), px(340.)),
                false,
            ),
            NativeDialogKind::Export => {
                let (_, table_name) = self.active_export_table_meta();
                (
                    format!("Export Data — {table_name}"),
                    size(px(740.), px(580.)),
                    true,
                )
            }
            NativeDialogKind::ErDiagram => {
                ("ER Diagram".to_string(), size(px(920.), px(640.)), true)
            }
            NativeDialogKind::Ddl => {
                let obj = self
                    .ddl_object_title
                    .clone()
                    .or_else(|| self.ddl_table.as_ref().map(TableInfo::qualified_name))
                    .unwrap_or_else(|| "Object".to_string());
                (
                    format!("DDL Inspector — {obj}"),
                    size(px(700.), px(480.)),
                    true,
                )
            }
            NativeDialogKind::SchemaDiff => (
                "Schema Diff & Migration Generator".to_string(),
                size(px(820.), px(560.)),
                true,
            ),
            NativeDialogKind::SqlDiff => {
                let count = self.active_tab().pending_edits_count();
                (
                    format!("SQL Diff Preview — {count} pending change(s)"),
                    size(px(680.), px(420.)),
                    true,
                )
            }
            NativeDialogKind::InsertRow => {
                let table_name = self
                    .active_tab()
                    .table_info
                    .as_ref()
                    .map(TableInfo::qualified_name)
                    .unwrap_or_else(|| "table".to_string());
                (
                    format!("Insert Row — {table_name}"),
                    size(px(560.), px(390.)),
                    true,
                )
            }
            NativeDialogKind::Transfer => (
                "Import / Export Connections".to_string(),
                size(px(640.), px(540.)),
                true,
            ),
            NativeDialogKind::DeleteConnectionConfirm => (
                "Delete Connection?".to_string(),
                size(px(440.), px(225.)),
                false,
            ),
            NativeDialogKind::DataCompare => (
                "Data Compare — Row-Level Diff".to_string(),
                size(px(820.), px(560.)),
                true,
            ),
            NativeDialogKind::DbSearch => (
                "Find in Database".to_string(),
                size(px(640.), px(500.)),
                true,
            ),
            NativeDialogKind::TableDesigner => {
                let title = if let Some(tbl) = &self.designer_alter_target {
                    format!("Modify Table (ALTER) — {}", tbl.qualified_name())
                } else {
                    "Visual Table Designer (CREATE TABLE)".to_string()
                };
                (title, size(px(780.), px(620.)), true)
            }
            NativeDialogKind::DumpRestore => (
                "Database Dump & SQL Restore".to_string(),
                size(px(560.), px(380.)),
                false,
            ),
            NativeDialogKind::ImportWizard => (
                "Data Import Wizard".to_string(),
                size(px(620.), px(440.)),
                false,
            ),
            NativeDialogKind::ProdConfirm => (
                "Production Destructive Query Guard".to_string(),
                size(px(500.), px(330.)),
                false,
            ),
            NativeDialogKind::Sessions => (
                "Live Server Session Monitor".to_string(),
                size(px(760.), px(520.)),
                true,
            ),
            NativeDialogKind::FindUsages => (
                format!("Find Usages — {}", self.usages_symbol),
                size(px(640.), px(460.)),
                true,
            ),
            NativeDialogKind::CopyTable => (
                "Copy Table to Another Connection".to_string(),
                size(px(560.), px(360.)),
                false,
            ),
        }
    }

    fn close_native_dialog(
        &mut self,
        kind: NativeDialogKind,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match kind {
            NativeDialogKind::Connect => {
                self.show_connect_modal = false;
                self.connect_engine_dropdown_open = false;
                self.editing_connection_id = None;
                self.connect_error = None;
                self.connect_test_result = None;
            }
            NativeDialogKind::About => self.show_about_modal = false,
            NativeDialogKind::Settings => {
                self.show_settings_modal = false;
                self.ollama_dropdown_open_settings = false;
            }
            NativeDialogKind::HistoryDetail => self.history_detail_entry = None,
            NativeDialogKind::Params => {
                self.show_params_modal = false;
                self.pending_param_statements.clear();
                self.param_inputs.clear();
            }
            NativeDialogKind::Export => self.show_export_modal = false,
            NativeDialogKind::ErDiagram => self.show_er_modal = false,
            NativeDialogKind::Ddl => self.show_ddl_modal = false,
            NativeDialogKind::SchemaDiff => self.show_schema_diff_modal = false,
            NativeDialogKind::SqlDiff => self.show_diff_modal = false,
            NativeDialogKind::InsertRow => self.show_insert_modal = false,
            NativeDialogKind::Transfer => self.show_transfer_modal = false,
            NativeDialogKind::DeleteConnectionConfirm => self.confirm_delete_connection = None,
            NativeDialogKind::DataCompare => self.show_data_compare_modal = false,
            NativeDialogKind::DbSearch => self.show_db_search_modal = false,
            NativeDialogKind::TableDesigner => {
                self.show_table_designer_modal = false;
                self.designer_alter_target = None;
                self.designer_alter_ops.clear();
            }
            NativeDialogKind::DumpRestore => self.show_dump_modal = false,
            NativeDialogKind::ImportWizard => self.show_import_wizard_modal = false,
            NativeDialogKind::ProdConfirm => {
                self.show_prod_confirm_modal = false;
                self.prod_confirm_statements.clear();
                if let Some(w) = window {
                    self.prod_confirm_input
                        .update(cx, |i, cx| i.set_value("", w, cx));
                }
            }
            NativeDialogKind::Sessions => self.show_sessions_modal = false,
            NativeDialogKind::FindUsages => self.show_usages_modal = false,
            NativeDialogKind::CopyTable => {
                self.show_copy_table_modal = false;
                self.copy_table_source = None;
                self.copy_table_status = None;
            }
        }
        if matches!(
            self.dialog_window_state,
            DialogWindowState::Open(k, _) | DialogWindowState::Opening(k) if k == kind
        ) {
            self.dialog_window_state = DialogWindowState::Closed;
        }
        cx.notify();
    }

    pub fn close_open_dialog_window(&mut self, cx: &mut Context<Self>) {
        if let DialogWindowState::Open(_, handle) = self.dialog_window_state {
            self.dialog_window_state = DialogWindowState::Closed;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        } else {
            self.dialog_window_state = DialogWindowState::Closed;
        }
    }

    fn sync_native_dialog_window(&mut self, cx: &mut Context<Self>) {
        let desired = self.active_dialog_kind();
        let current = match self.dialog_window_state {
            DialogWindowState::Closed => None,
            DialogWindowState::Opening(k) | DialogWindowState::Open(k, _) => Some(k),
        };
        if desired == current {
            return;
        }

        if let DialogWindowState::Open(_, old_handle) = self.dialog_window_state {
            cx.defer(move |cx| {
                let _ = old_handle.update(cx, |_, window, _| window.remove_window());
            });
        }

        match desired {
            None => {
                self.dialog_window_state = DialogWindowState::Closed;
            }
            Some(kind) => {
                self.dialog_window_state = DialogWindowState::Opening(kind);
                let entity = cx.entity();
                cx.defer(move |cx| {
                    Self::spawn_native_dialog_window(entity, kind, cx);
                });
            }
        }
    }

    fn spawn_native_dialog_window(workspace: Entity<Self>, kind: NativeDialogKind, cx: &mut App) {
        let spec = {
            let ws = workspace.read(cx);
            if ws.active_dialog_kind() != Some(kind) {
                None
            } else {
                Some(ws.native_dialog_spec(kind))
            }
        };
        let Some((title, win_size, resizable)) = spec else {
            workspace.update(cx, |ws, _| {
                if matches!(ws.dialog_window_state, DialogWindowState::Opening(k) if k == kind) {
                    ws.dialog_window_state = DialogWindowState::Closed;
                }
            });
            return;
        };

        let bounds = Bounds::centered(None, win_size, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(title)),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            focus: true,
            show: true,
            kind: WindowKind::Floating,
            is_movable: true,
            is_resizable: resizable,
            is_minimizable: false,
            ..Default::default()
        };

        let ws_for_window = workspace.clone();
        match gpui_kit::open_window(options, cx, move |window, cx| {
            let ws_for_close = ws_for_window.clone();
            window.on_window_should_close(cx, move |window, cx| {
                ws_for_close.update(cx, |ws, cx| {
                    ws.close_native_dialog(kind, Some(window), cx);
                });
                true
            });
            cx.new(|cx| NativeDialogWindow::new(kind, ws_for_window, window, cx))
        }) {
            Ok((handle, _)) => {
                workspace.update(cx, |ws, cx| {
                    ws.dialog_window_state = DialogWindowState::Open(kind, handle);
                    cx.notify();
                });
            }
            Err(err) => {
                tracing::error!("Failed to open native dialog window {kind:?}: {err}");
                workspace.update(cx, |ws, cx| {
                    ws.dialog_window_state = DialogWindowState::Closed;
                    ws.close_native_dialog(kind, None, cx);
                });
            }
        }
    }

    fn render_native_dialog_body(
        &self,
        kind: NativeDialogKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match kind {
            NativeDialogKind::Connect => self.render_connect_modal(cx).into_any_element(),
            NativeDialogKind::About => self.render_about_modal(cx).into_any_element(),
            NativeDialogKind::Settings => self.render_settings_modal(cx).into_any_element(),
            NativeDialogKind::HistoryDetail => self
                .history_detail_entry
                .as_ref()
                .map(|entry| {
                    self.render_history_detail_modal(entry, cx)
                        .into_any_element()
                })
                .unwrap_or_else(|| div().into_any_element()),
            NativeDialogKind::Params => self.render_params_modal(cx).into_any_element(),
            NativeDialogKind::Export => self.render_export_modal(cx).into_any_element(),
            NativeDialogKind::ErDiagram => self.render_er_modal(cx).into_any_element(),
            NativeDialogKind::Ddl => self.render_ddl_modal(cx).into_any_element(),
            NativeDialogKind::SchemaDiff => self.render_schema_diff_modal(cx).into_any_element(),
            NativeDialogKind::SqlDiff => self.render_diff_modal(cx).into_any_element(),
            NativeDialogKind::InsertRow => self.render_insert_modal(cx).into_any_element(),
            NativeDialogKind::Transfer => self.render_transfer_modal(cx).into_any_element(),
            NativeDialogKind::DeleteConnectionConfirm => self
                .confirm_delete_connection
                .map(|conn_id| {
                    self.render_delete_connection_confirm_modal(conn_id, cx)
                        .into_any_element()
                })
                .unwrap_or_else(|| div().into_any_element()),
            NativeDialogKind::DataCompare => self.render_data_compare_modal(cx).into_any_element(),
            NativeDialogKind::DbSearch => self.render_db_search_modal(cx).into_any_element(),
            NativeDialogKind::TableDesigner => {
                self.render_table_designer_modal(cx).into_any_element()
            }
            NativeDialogKind::DumpRestore => self.render_dump_modal(cx).into_any_element(),
            NativeDialogKind::ImportWizard => {
                self.render_import_wizard_modal(cx).into_any_element()
            }
            NativeDialogKind::ProdConfirm => self.render_prod_confirm_modal(cx).into_any_element(),
            NativeDialogKind::Sessions => self.render_sessions_modal(cx).into_any_element(),
            NativeDialogKind::FindUsages => self.render_usages_modal(cx).into_any_element(),
            NativeDialogKind::CopyTable => self.render_copy_table_modal(cx).into_any_element(),
        }
    }

    fn execute_copy_table_to_connection(&mut self, cx: &mut Context<Self>) {
        let Some(src_tbl) = self.copy_table_source.clone() else {
            return;
        };
        let Some(src_driver) = self.active_driver() else {
            self.copy_table_status = Some("Source connection is not connected.".to_string());
            cx.notify();
            return;
        };
        let Some(dst_entry) = self
            .connections
            .get(self.copy_table_target_conn_idx)
            .cloned()
        else {
            self.copy_table_status = Some("Select a target connection first.".to_string());
            cx.notify();
            return;
        };
        let Some(dst_driver) = dst_entry.driver.clone() else {
            self.copy_table_status = Some(format!(
                "Connect to target \"{}\" before copying.",
                dst_entry.config.name
            ));
            cx.notify();
            return;
        };
        let dst_engine = dst_driver.engine();
        let ddl = generate_table_ddl(&src_tbl, dst_engine);
        let src_schema = src_tbl.schema.clone();
        let src_name = src_tbl.name.clone();
        let dst_qtable = qualified_table("", &src_tbl.name, dst_engine);
        self.copy_table_status = Some(format!(
            "Copying {} → {}...",
            src_tbl.qualified_name(),
            dst_entry.config.name
        ));
        cx.notify();

        let task = runtime::runtime().spawn(async move {
            let data = src_driver
                .preview_table(&src_schema, &src_name, 5000)
                .await?;
            let _ = dst_driver.execute_query(&ddl, 1).await;
            let mut stmts = Vec::new();
            if !data.columns.is_empty() && !data.rows.is_empty() {
                let cols: Vec<String> = data
                    .columns
                    .iter()
                    .map(|c| quote_ident_for(&c.name, dst_engine))
                    .collect();
                let col_list = cols.join(", ");
                for row in &data.rows {
                    let vals: Vec<String> =
                        row.iter().map(|v| sql_literal(v, dst_engine)).collect();
                    stmts.push(format!(
                        "INSERT INTO {dst_qtable} ({col_list}) VALUES ({});",
                        vals.join(", ")
                    ));
                }
            }
            if !stmts.is_empty() {
                dst_driver.execute_transaction(&stmts).await?;
            }
            Ok::<usize, opengrip_core::DbError>(data.rows.len())
        });

        let dst_name = dst_entry.config.name.clone();
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                match res {
                    Ok(Ok(rows)) => {
                        ws.copy_table_status =
                            Some(format!("✓ Copied {rows} row(s) into \"{dst_name}\""));
                        ws.status_notice = ws.copy_table_status.clone();
                    }
                    Ok(Err(e)) => {
                        ws.copy_table_status = Some(format!("Copy failed: {e}"));
                    }
                    Err(e) => {
                        ws.copy_table_status = Some(format!("Copy task panicked: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_copy_table_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let src_label = self
            .copy_table_source
            .as_ref()
            .map(TableInfo::qualified_name)
            .unwrap_or_else(|| "table".to_string());
        let target_name = self
            .connections
            .get(self.copy_table_target_conn_idx)
            .map(|c| {
                format!(
                    "{} ({}){}",
                    c.config.name,
                    c.config.engine().short_tag(),
                    if c.driver.is_some() {
                        ""
                    } else {
                        " [disconnected]"
                    }
                )
            })
            .unwrap_or_else(|| "None".to_string());
        let conn_count = self.connections.len();

        v_flex()
            .id("copy-table-card")
            .size_full()
            .justify_between()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Stream schema DDL + rows from \"{src_label}\" directly into another live OpenGrip connection."
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(120.))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Target Connection:"),
                            )
                            .child(
                                Button::new("copy-tbl-cycle-dst")
                                    .secondary()
                                    .small()
                                    .label(target_name)
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if conn_count > 0 {
                                            ws.copy_table_target_conn_idx =
                                                (ws.copy_table_target_conn_idx + 1) % conn_count;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .when_some(self.copy_table_status.clone(), |col, msg| {
                        col.child(
                            div()
                                .p_2p5()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(msg),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("copy-tbl-cancel")
                            .ghost()
                            .small()
                            .label("Close")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_copy_table_modal = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("copy-tbl-run")
                            .primary()
                            .small()
                            .label("▶ Copy Schema & Rows")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.execute_copy_table_to_connection(cx);
                            })),
                    ),
            )
    }

    fn check_for_updates_now(&mut self, cx: &mut Context<Self>) {
        self.update_check_status = Some("Checking GitHub Releases...".to_string());
        cx.notify();
        let current = env!("CARGO_PKG_VERSION").to_string();
        let task = runtime::runtime().spawn(async move {
            use http_body_util::{BodyExt, Empty};
            use hyper::body::Bytes;
            use hyper::{Method, Request};
            use hyper_rustls::HttpsConnectorBuilder;
            use hyper_util::client::legacy::Client;
            use hyper_util::rt::TokioExecutor;

            let https = HttpsConnectorBuilder::new()
                .with_native_roots()
                .map_err(|e| format!("TLS error: {e}"))?
                .https_or_http()
                .enable_http1()
                .build();
            let client: Client<_, Empty<Bytes>> =
                Client::builder(TokioExecutor::new()).build(https);
            let req = Request::builder()
                .method(Method::GET)
                .uri("https://api.github.com/repos/joaquinocon/OpenGrip/releases/latest")
                .header("User-Agent", format!("OpenGrip/{current}"))
                .header("Accept", "application/vnd.github+json")
                .body(Empty::new())
                .map_err(|e| format!("Request error: {e}"))?;
            let resp = client
                .request(req)
                .await
                .map_err(|e| format!("Network unavailable: {e}"))?;
            let bytes = resp
                .into_body()
                .collect()
                .await
                .map_err(|e| format!("Read error: {e}"))?
                .to_bytes();
            let body = String::from_utf8_lossy(&bytes);
            parse_github_release_json(&current, &body)
                .map(|r| r.summary)
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.update_check_status = Some(match res {
                    Ok(Ok(summary)) => summary,
                    Ok(Err(e)) => format!("Update check: {e}"),
                    Err(e) => format!("Update check failed: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn record_audit_log(
        &mut self,
        category: SqlAuditCategory,
        sql: String,
        elapsed_ms: u64,
        row_count: Option<usize>,
        error: Option<String>,
    ) {
        let id = self.next_audit_id;
        self.next_audit_id += 1;
        let conn_name = self
            .active_entry()
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Workspace".to_string());
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let ts = format!(
            "{:02}:{:02}:{:02}",
            (secs / 3600) % 24,
            (secs / 60) % 60,
            secs % 60
        );
        self.audit_log.insert(
            0,
            SqlAuditEntry {
                id,
                timestamp: ts,
                connection_name: conn_name,
                category,
                sql,
                elapsed_ms,
                row_count,
                error,
            },
        );
        if self.audit_log.len() > 500 {
            self.audit_log.truncate(500);
        }
    }

    fn render_audit_log_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = v_flex().w_full().gap_1().p_2();
        if self.audit_log.is_empty() {
            rows = rows.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No SQL statements logged yet. Queries, DDL, commits, and FK jumps will appear here in chronological order."),
            );
        } else {
            for entry in self.audit_log.iter().take(200) {
                let sql_copy = entry.sql.clone();
                let is_err = entry.error.is_some();
                let status_txt = if let Some(err) = &entry.error {
                    format!("ERR · {}", err.chars().take(80).collect::<String>())
                } else if let Some(rc) = entry.row_count {
                    format!("{rc} rows · {} ms", entry.elapsed_ms)
                } else {
                    format!("OK · {} ms", entry.elapsed_ms)
                };
                rows = rows.child(
                    h_flex()
                        .id(SharedString::from(format!("audit-row-{}", entry.id)))
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .rounded_sm()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .flex_1()
                                .gap_2()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(entry.timestamp.clone()),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(cx.theme().primary)
                                        .child(entry.category.label()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .text_xs()
                                        .text_color(cx.theme().foreground)
                                        .truncate()
                                        .child(
                                            entry
                                                .sql
                                                .lines()
                                                .map(str::trim)
                                                .collect::<Vec<_>>()
                                                .join(" "),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(if is_err {
                                            cx.theme().danger
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(status_txt),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "audit-copy-{}",
                                        entry.id
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .label("Copy")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            sql_copy.clone(),
                                        ));
                                        ws.status_notice =
                                            Some("Copied SQL from Audit Log".to_string());
                                        cx.notify();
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
                    .py_1p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Wire-level SQL Audit Log · {} statement(s)",
                                self.audit_log.len()
                            )),
                    )
                    .child(
                        Button::new("clear-audit-log")
                            .ghost()
                            .xsmall()
                            .label("Clear Log")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.audit_log.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("audit-log-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .into_any_element()
    }

    fn selected_cell_fk_context(
        &self,
        _cx: &App,
    ) -> Option<(CellValue, Option<ForeignKeyInfo>, Vec<ReverseForeignKeyRef>)> {
        let tab = self.active_tab();
        let tbl = tab.table_info.as_ref()?;
        let (row_ix, col_ix) = tab.selected_cell?;
        let res = tab.active_result()?;
        let col_meta = res.columns.get(col_ix)?;
        let cell_val = res.rows.get(row_ix)?.get(col_ix)?.clone();
        if matches!(cell_val, CellValue::Null) {
            return None;
        }
        let outgoing = tbl.foreign_key_for_column(&col_meta.name).cloned();
        let incoming =
            find_referencing_foreign_keys(&self.schemas, &tbl.schema, &tbl.name, &col_meta.name);
        if outgoing.is_none() && incoming.is_empty() {
            return None;
        }
        Some((cell_val, outgoing, incoming))
    }

    fn jump_to_selected_foreign_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((val, outgoing, incoming)) = self.selected_cell_fk_context(cx) else {
            self.status_notice = Some(
                "Selected cell has no foreign key relationship (or value is NULL)".to_string(),
            );
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        if let Some(fk) = outgoing {
            let qtarget = qualified_table(&fk.target_schema, &fk.target_table, engine);
            let qcol = quote_ident_for(&fk.target_column, engine);
            let lit = sql_literal(&val, engine);
            let sql = format!("SELECT * FROM {qtarget} WHERE {qcol} = {lit} LIMIT 500;\n");
            self.record_audit_log(SqlAuditCategory::FkNavigation, sql.clone(), 0, None, None);
            if let Some(target_tbl) =
                find_table_in_schemas(&self.schemas, &fk.target_schema, &fk.target_table).cloned()
            {
                self.open_sql_in_new_tab(
                    &format!("fk_{}.sql", target_tbl.name),
                    sql.clone(),
                    window,
                    cx,
                );
                self.execute_statements_in_active_tab(vec![sql], cx);
                self.status_notice = Some(format!(
                    "Jumped via FK → {}.{} = {}",
                    fk.target_table,
                    fk.target_column,
                    val.display_text()
                ));
            } else {
                self.open_sql_in_new_tab(
                    &format!("fk_{}.sql", fk.target_table),
                    sql.clone(),
                    window,
                    cx,
                );
                self.execute_statements_in_active_tab(vec![sql], cx);
            }
            cx.notify();
        } else if let Some(rev) = incoming.first() {
            self.jump_to_referencing_table(rev, &val, window, cx);
        }
    }

    fn jump_to_referencing_table(
        &mut self,
        rev: &ReverseForeignKeyRef,
        val: &CellValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.active_engine();
        let qsrc = qualified_table(&rev.source_schema, &rev.source_table, engine);
        let qcol = quote_ident_for(&rev.source_column, engine);
        let lit = sql_literal(val, engine);
        let sql = format!("SELECT * FROM {qsrc} WHERE {qcol} = {lit} LIMIT 500;\n");
        self.record_audit_log(SqlAuditCategory::FkNavigation, sql.clone(), 0, None, None);
        self.open_sql_in_new_tab(
            &format!("refs_{}.sql", rev.source_table),
            sql.clone(),
            window,
            cx,
        );
        self.execute_statements_in_active_tab(vec![sql], cx);
        self.status_notice = Some(format!(
            "Showing referencing rows in {}.{} = {}",
            rev.source_table,
            rev.source_column,
            val.display_text()
        ));
        cx.notify();
    }

    fn go_to_definition_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let Some(target) = resolve_definition_at_offset(&sql, cursor, &self.schemas) else {
            self.status_notice =
                Some("No matching schema definition under editor cursor".to_string());
            cx.notify();
            return;
        };
        match target {
            DefinitionTarget::Table { schema, name }
            | DefinitionTarget::Column {
                schema,
                table: name,
                ..
            } => {
                if let Some(tbl) = find_table_in_schemas(&self.schemas, &schema, &name).cloned() {
                    self.selected_table = Some(tbl.qualified_name());
                    self.expanded_tables.insert(tbl.qualified_name());
                    self.open_ddl_modal(tbl, window, cx);
                }
            }
            DefinitionTarget::Routine { schema, name } => {
                self.open_object_ddl_modal(schema, name, "ROUTINE".to_string(), window, cx);
            }
            DefinitionTarget::Sequence { schema, name } => {
                self.open_object_ddl_modal(schema, name, "SEQUENCE".to_string(), window, cx);
            }
        }
    }

    fn find_usages_at_cursor(&mut self, cx: &mut Context<Self>) {
        let (sql, cursor) = {
            let ed = self.active_tab().editor_state.read(cx);
            (ed.value().to_string(), ed.cursor())
        };
        let bytes = sql.as_bytes();
        let mut c = cursor.min(sql.len());
        while c > 0 && !sql.is_char_boundary(c) {
            c -= 1;
        }
        let mut s = c;
        while s > 0 && (bytes[s - 1].is_ascii_alphanumeric() || bytes[s - 1] == b'_') {
            s -= 1;
        }
        let mut e = c;
        while e < bytes.len() && (bytes[e].is_ascii_alphanumeric() || bytes[e] == b'_') {
            e += 1;
        }
        let ident = sql[s..e].trim().to_string();
        if ident.is_empty() {
            self.status_notice = Some("Place cursor on an identifier to Find Usages".to_string());
            cx.notify();
            return;
        }
        let mut sources: Vec<(String, String)> = self
            .tabs
            .iter()
            .map(|t| (t.title.clone(), t.editor_state.read(cx).value().to_string()))
            .collect();
        for sc in &self.saved_scripts {
            if let Ok(content) = read_script(&sc.path) {
                sources.push((sc.name.clone(), content));
            }
        }
        self.usages_symbol = ident.clone();
        self.usages_results = find_usages_in_sources(&ident, &sources);
        self.close_all_modals();
        self.show_usages_modal = true;
        cx.notify();
    }

    fn render_usages_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex().w_full().gap_1().p_3();
        if self.usages_results.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "No usages of \"{}\" found across open consoles or saved scripts.",
                        self.usages_symbol
                    )),
            );
        } else {
            for (idx, u) in self.usages_results.iter().enumerate() {
                list = list.child(
                    v_flex()
                        .id(SharedString::from(format!("usage-row-{idx}")))
                        .w_full()
                        .px_3()
                        .py_2()
                        .gap_0p5()
                        .rounded_md()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().primary)
                                        .child(u.source_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!("Line {}:{}", u.line, u.col)),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(u.snippet.clone()),
                        ),
                );
            }
        }

        v_flex()
            .id("usages-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} usage(s) of \"{}\" across open consoles & saved scripts",
                                self.usages_results.len(),
                                self.usages_symbol
                            )),
                    ),
            )
            .child(
                div()
                    .id("usages-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    fn open_alter_table_designer(
        &mut self,
        table: &TableInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        self.designer_alter_target = Some(table.clone());
        self.designer_alter_ops.clear();
        self.designer_table_name
            .update(cx, |i, cx| i.set_value(table.name.clone(), window, cx));
        self.designer_columns = table
            .columns
            .iter()
            .map(|c| DesignerColumn {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                is_pk: c.is_primary_key,
                nullable: c.nullable,
                default_val: c.default_value.clone().unwrap_or_default(),
            })
            .collect();
        self.show_table_designer_modal = true;
        cx.notify();
    }

    fn save_xlsx_from_export_modal(&mut self, cx: &mut Context<Self>) {
        let (_, table_name) = self.active_export_table_meta();
        let result = {
            let tbl = self.active_tab().table_state.read(cx);
            tbl.delegate().current_result().clone()
        };
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("{table_name}.xlsx")));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let res = write_xlsx_file(&path, &table_name, &result);
                let _ = this.update(cx, |ws, cx| {
                    match res {
                        Ok(()) => {
                            ws.show_export_modal = false;
                            ws.status_notice = Some(format!(
                                "Exported {} row(s) to Excel: {}",
                                result.rows.len(),
                                path.display()
                            ));
                        }
                        Err(e) => {
                            ws.status_notice = Some(format!("Excel export failed: {e}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn has_transient_menu(&self) -> bool {
        self.editor_context_menu.is_some()
            || self.tab_context_menu.is_some()
            || self.history_context_menu.is_some()
            || self.conn_context_menu.is_some()
            || self.table_context_menu.is_some()
            || self.copy_format_menu_pos.is_some()
            || self.database_dropdown_pos.is_some()
            || self.schema_dropdown_pos.is_some()
    }

    fn close_all_modals(&mut self) {
        self.show_palette = false;
        self.show_diff_modal = false;
        self.show_insert_modal = false;
        self.show_er_modal = false;
        self.show_ddl_modal = false;
        self.show_schema_diff_modal = false;
        self.show_connect_modal = false;
        self.editing_connection_id = None;
        self.show_settings_modal = false;
        self.show_about_modal = false;
        self.show_export_modal = false;
        self.show_transfer_modal = false;
        self.show_params_modal = false;
        self.show_data_compare_modal = false;
        self.show_db_search_modal = false;
        self.show_table_designer_modal = false;
        self.show_dump_modal = false;
        self.show_import_wizard_modal = false;
        self.show_prod_confirm_modal = false;
        self.show_sessions_modal = false;
        self.show_usages_modal = false;
        self.show_copy_table_modal = false;
        self.designer_alter_target = None;
        self.designer_alter_ops.clear();
        self.confirm_delete_connection = None;
        self.history_detail_entry = None;
        // Also close any transient menus, popovers, or inline cell editors
        self.connect_engine_dropdown_open = false;
        self.ollama_dropdown_open_settings = false;
        self.ollama_dropdown_open_sidebar = false;
        self.conn_context_menu = None;
        self.table_context_menu = None;
        self.editor_context_menu = None;
        self.tab_context_menu = None;
        self.history_context_menu = None;
        self.database_dropdown_pos = None;
        self.schema_dropdown_pos = None;
        self.copy_format_menu_pos = None;
        self.renaming_tab_id = None;
        self.date_picker_open = false;
        self.inline_edit_active = false;
    }

    fn open_settings_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.show_settings_modal = true;
        if self.settings_category == SettingsCategory::AiAssistant
            && self.ai_enabled
            && self.ai_provider == AiProvider::Ollama
        {
            self.refresh_ollama_models(cx);
        }
        cx.notify();
    }

    fn open_settings_at(&mut self, category: SettingsCategory, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.settings_category = category;
        self.show_settings_modal = true;
        if category == SettingsCategory::AiAssistant
            && self.ai_enabled
            && self.ai_provider == AiProvider::Ollama
        {
            self.refresh_ollama_models(cx);
        }
        cx.notify();
    }

    fn open_ddl_modal(&mut self, table: TableInfo, window: &mut Window, cx: &mut Context<Self>) {
        if table.kind != TableKind::Table {
            self.open_object_ddl_modal(
                table.schema.clone(),
                table.name.clone(),
                "VIEW".to_string(),
                window,
                cx,
            );
            return;
        }
        self.close_all_modals();
        let ddl = generate_table_ddl(&table, self.active_engine());
        self.ddl_editor.update(cx, |ed, cx| {
            ed.set_value(ddl, window, cx);
        });
        self.ddl_add_col_name.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.ddl_object_title = None;
        self.ddl_table = Some(table);
        self.show_ddl_modal = true;
        cx.notify();
    }

    fn open_object_ddl_modal(
        &mut self,
        schema: String,
        name: String,
        kind: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(driver) = self.active_driver() else {
            self.status_notice = Some("Connect to a database to inspect DDL".to_string());
            cx.notify();
            return;
        };
        let label = if schema.is_empty() || schema == "main" {
            format!("{kind} · {name}")
        } else {
            format!("{kind} · {schema}.{name}")
        };
        self.close_all_modals();
        self.ddl_table = None;
        self.ddl_object_title = Some(label);
        self.ddl_editor.update(cx, |ed, cx| {
            ed.set_value(format!("-- Loading DDL for {kind} {name}..."), window, cx);
        });
        self.show_ddl_modal = true;
        cx.notify();

        let rx =
            runtime::spawn_db(async move { driver.load_object_ddl(&schema, &name, &kind).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                let text = match res {
                    Ok(ddl) => ddl,
                    Err(err) => format!("-- Failed to load DDL: {err}"),
                };
                ws.ddl_editor.update(cx, |ed, cx| {
                    ed.set_value(text, window, cx);
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn selected_cell_column_spec(&self) -> Option<(String, String, bool, ColumnInputKind)> {
        let (_, col_ix) = self.active_tab().selected_cell?;
        let res = self.active_tab().active_result()?;
        let col_meta = res.columns.get(col_ix)?;
        let col_name = col_meta.name.clone();
        if let Some(col_info) = self.active_tab().table_info.as_ref().and_then(|t| {
            t.columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&col_name))
        }) {
            let kind = classify_column_type(&col_info.data_type);
            return Some((
                col_name,
                col_info.data_type.clone(),
                col_info.nullable,
                kind,
            ));
        }
        let kind = classify_column_type(&col_meta.type_name);
        Some((col_name, col_meta.type_name.clone(), true, kind))
    }

    fn seed_date_picker_from_value(&mut self, value: &str) {
        let trimmed = value.trim();
        let date_part = trimmed.split(|c| c == ' ' || c == 'T').next().unwrap_or("");
        let parts: Vec<&str> = date_part.split('-').collect();
        if parts.len() == 3 {
            if let (Ok(y), Ok(m)) = (parts[0].parse::<i32>(), parts[1].parse::<u32>()) {
                if (1900..=2200).contains(&y) && (1..=12).contains(&m) {
                    self.date_picker_year = y;
                    self.date_picker_month = m;
                }
            }
        }
        if let Some(time_part) = trimmed.split(|c| c == ' ' || c == 'T').nth(1) {
            let clean = time_part
                .split(|c| c == '+' || c == '-' || c == 'Z' || c == '.')
                .next()
                .unwrap_or("00:00:00");
            if clean.len() >= 5 {
                self.date_picker_time = if clean.len() == 5 {
                    format!("{clean}:00")
                } else {
                    clean[..8.min(clean.len())].to_string()
                };
            }
        }
    }

    fn apply_picked_date_value(
        &mut self,
        formatted: String,
        for_inspector: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cell_edit_error = None;
        if for_inspector {
            self.inspector_editor
                .update(cx, |ed, cx| ed.set_value(formatted.clone(), window, cx));
        } else {
            self.inline_edit_input
                .update(cx, |inp, cx| inp.set_value(formatted.clone(), window, cx));
        }
        self.date_picker_open = false;
        cx.notify();
    }

    fn stage_direct_typed_cell_value(
        &mut self,
        new_val: CellValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let Some(pks) = self.active_tab().extract_pk_values(row_ix) else {
            self.cell_edit_error =
                Some("Cannot stage edit: primary key column missing".to_string());
            cx.notify();
            return;
        };
        let Some((col_name, _, nullable, _)) = self.selected_cell_column_spec() else {
            return;
        };
        if matches!(new_val, CellValue::Null) && !nullable {
            self.cell_edit_error = Some(format!("Column '{col_name}' is NOT NULL"));
            cx.notify();
            return;
        }
        let original = self
            .active_tab()
            .active_result()
            .and_then(|res| res.rows.get(row_ix))
            .and_then(|r| r.get(col_ix))
            .cloned()
            .unwrap_or(CellValue::Null);
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.set_cell_edit(CellEdit {
                row_ix,
                col_ix,
                column: col_name.clone(),
                old_value: original,
                new_value: new_val,
                pk_values: pks,
            });
        }
        self.cell_edit_error = None;
        self.date_picker_open = false;
        self.active_tab().sync_overlays_to_table(cx);
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        self.inline_edit_active = false;
        self.results_focus_handle.focus(window, cx);
        self.status_notice = Some(format!(
            "Staged edit on {col_name} — click ↑ Apply or press ⌘S to commit"
        ));
        cx.notify();
    }

    fn open_inline_cell_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            return;
        }
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let current = {
            let tbl = self.active_tab().table_state.read(cx);
            tbl.delegate().display_value(row_ix, col_ix).cloned()
        };
        let initial = match current {
            Some(CellValue::Null) | None => String::new(),
            Some(v) => v.display_text(),
        };
        self.cell_edit_error = None;
        self.seed_date_picker_from_value(&initial);
        self.date_picker_open = self
            .selected_cell_column_spec()
            .is_some_and(|(_, _, _, k)| {
                matches!(k, ColumnInputKind::Date | ColumnInputKind::DateTime)
            });
        self.inline_edit_active = true;
        self.inline_edit_input.update(cx, |inp, cx| {
            inp.set_value(initial, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_inline_cell_edit(
        &mut self,
        set_null: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            self.inline_edit_active = false;
            self.cell_edit_error = None;
            cx.notify();
            return;
        };
        let raw_text = self.inline_edit_input.read(cx).value().to_string();
        let tab = self.active_tab();
        let Some(pks) = tab.extract_pk_values(row_ix) else {
            self.cell_edit_error =
                Some("Cannot stage edit: primary key column missing".to_string());
            cx.notify();
            return;
        };
        let Some((col_name, data_type, nullable, _)) = self.selected_cell_column_spec() else {
            return;
        };
        let original = self
            .active_tab()
            .active_result()
            .and_then(|res| res.rows.get(row_ix))
            .and_then(|r| r.get(col_ix))
            .cloned()
            .unwrap_or(CellValue::Null);
        let validated = if set_null {
            if !nullable {
                Err(format!("Column '{col_name}' is NOT NULL"))
            } else {
                Ok(CellValue::Null)
            }
        } else {
            validate_and_parse_cell_input(&raw_text, &data_type, nullable, &col_name, &original)
        };
        let new_val = match validated {
            Ok(val) => val,
            Err(err_msg) => {
                self.cell_edit_error = Some(err_msg);
                cx.notify();
                return;
            }
        };
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.set_cell_edit(CellEdit {
                row_ix,
                col_ix,
                column: col_name.clone(),
                old_value: original,
                new_value: new_val,
                pk_values: pks,
            });
        }
        self.cell_edit_error = None;
        self.date_picker_open = false;
        self.active_tab().sync_overlays_to_table(cx);
        self.inline_edit_active = false;
        self.results_focus_handle.focus(window, cx);
        self.status_notice = Some(format!(
            "Staged inline edit on {col_name} — click ↑ Apply or press ⌘S to commit"
        ));
        cx.notify();
    }

    fn submit_query_params_and_run(&mut self, cx: &mut Context<Self>) {
        let mut values = HashMap::new();
        for (name, inp) in &self.param_inputs {
            let val = inp.read(cx).value().to_string();
            self.recent_param_values.insert(name.clone(), val.clone());
            values.insert(name.clone(), val);
        }
        let stmts: Vec<String> = self
            .pending_param_statements
            .drain(..)
            .map(|s| bind_query_params(&s, &values))
            .collect();
        self.show_params_modal = false;
        self.param_inputs.clear();
        if !stmts.is_empty() {
            self.execute_statements_in_active_tab_direct(stmts, cx);
        }
    }

    fn set_editor_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.editor_font_size = size.clamp(10.0, 22.0);
        let _ = self
            .store
            .set_setting(EDITOR_FONT_SIZE_KEY, &format!("{}", self.editor_font_size));
        Theme::global_mut(cx).mono_font_size = px(self.editor_font_size);
        cx.refresh_windows();
        cx.notify();
    }

    fn set_grid_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.grid_font_size = size.clamp(10.0, 20.0);
        let _ = self
            .store
            .set_setting(GRID_FONT_SIZE_KEY, &format!("{}", self.grid_font_size));
        let grid_sz = self.grid_font_size;
        for tab in &self.tabs {
            tab.set_grid_font_size(grid_sz, cx);
        }
        cx.notify();
    }

    fn toggle_compact_rows(&mut self, cx: &mut Context<Self>) {
        self.compact_rows = !self.compact_rows;
        let _ = self.store.set_setting(
            COMPACT_ROWS_KEY,
            if self.compact_rows { "true" } else { "false" },
        );
        cx.notify();
    }

    fn stage_add_column_from_ddl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.ddl_table.clone() else {
            return;
        };
        let col_name = self.ddl_add_col_name.read(cx).value().trim().to_string();
        let col_type = self.ddl_add_col_type.read(cx).value().trim().to_string();
        if col_name.is_empty() || col_type.is_empty() {
            self.status_notice = Some("Enter both column name and data type".to_string());
            cx.notify();
            return;
        }
        let sql = generate_add_column_sql(
            &table,
            &col_name,
            &col_type,
            true,
            None,
            self.active_engine(),
        );
        self.show_ddl_modal = false;
        self.open_sql_in_new_tab(format!("alter_{}.sql", table.name), sql, window, cx);
        self.status_notice = Some(format!(
            "Generated ALTER TABLE ADD COLUMN for {}",
            table.name
        ));
    }

    fn export_er_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let diagram = ErDiagram::from_schemas(&self.schemas);
        let svg = diagram.to_svg();
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some("schema-er.svg"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, svg);
            let _ = this.update(cx, |ws, cx| {
                match write_res {
                    Ok(()) => {
                        ws.status_notice = Some(format!("Exported ER SVG to {}", path.display()));
                    }
                    Err(err) => {
                        ws.status_notice = Some(format!("SVG export failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_schema_diff_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.diff_source_idx = self
            .diff_source_idx
            .min(self.connections.len().saturating_sub(1));
        self.diff_target_idx = if self.connections.len() > 1 {
            (self.diff_source_idx + 1) % self.connections.len()
        } else {
            0
        };
        self.show_schema_diff_modal = true;
        self.schema_diff_status = None;
        cx.notify();
    }

    fn run_schema_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src_entry) = self.connections.get(self.diff_source_idx).cloned() else {
            return;
        };
        let Some(dst_entry) = self.connections.get(self.diff_target_idx).cloned() else {
            return;
        };
        let target_engine = dst_entry.config.engine();
        let src_cfg = src_entry.config.clone();
        let dst_cfg = dst_entry.config.clone();
        let src_driver = src_entry.driver.clone();
        let dst_driver = dst_entry.driver.clone();

        self.is_diffing = true;
        self.schema_diff_status = Some(format!("Comparing {} → {}...", src_cfg.name, dst_cfg.name));
        cx.notify();

        let rx = runtime::spawn_db(async move {
            let s_drv = match src_driver {
                Some(d) => d,
                None => opengrip_drivers::connect(&src_cfg).await?,
            };
            let d_drv = match dst_driver {
                Some(d) => d,
                None => opengrip_drivers::connect(&dst_cfg).await?,
            };
            let s_schemas = s_drv.load_schema().await?;
            let d_schemas = d_drv.load_schema().await?;
            Ok::<_, opengrip_core::DbError>(diff_schemas(&s_schemas, &d_schemas, target_engine))
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_diffing = false;
                match outcome {
                    Ok(diff) => {
                        let count = diff.changes.len();
                        let sql = diff.migration_sql.clone();
                        ws.schema_diff_editor.update(cx, |ed, cx| {
                            ed.set_value(sql, window, cx);
                        });
                        ws.schema_diff_status = Some(if count == 0 {
                            "Schemas are identical — 0 differences found.".to_string()
                        } else {
                            format!("Found {count} schema difference(s).")
                        });
                        ws.schema_diff_result = Some(diff);
                    }
                    Err(err) => {
                        ws.schema_diff_status = Some(format!("Schema diff failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn jump_to_foreign_key(
        &mut self,
        fk: &ForeignKeyInfo,
        value: &CellValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_table = self
            .schemas
            .iter()
            .flat_map(|s| s.tables.iter())
            .find(|t| {
                t.name.eq_ignore_ascii_case(&fk.target_table)
                    && (fk.target_schema.is_empty()
                        || t.schema.eq_ignore_ascii_case(&fk.target_schema))
            })
            .cloned();

        let Some(table) = target_table else {
            self.status_notice = Some(format!(
                "Referenced table '{}' not found in loaded schema",
                fk.target_table
            ));
            cx.notify();
            return;
        };

        let engine = self.active_engine();
        let where_expr = format!(
            "{} = {}",
            quote_ident_for(&fk.target_column, engine),
            sql_literal(value, engine)
        );
        self.preview_table_with_filter(&table, Some(where_expr), window, cx);
    }

    fn on_cell_selected(
        &mut self,
        tab_id: Uuid,
        row_ix: usize,
        visual_col_ix: usize,
        open_drawer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.tab_idx_by_id(tab_id) else {
            return;
        };
        if visual_col_ix == 0 {
            // Clicked the `#` row-number gutter: track the row for row-level actions (e.g. Delete Row)
            // without opening the cell inspector.
            let has_cols = !self.tabs[idx]
                .table_state
                .read(cx)
                .delegate()
                .current_result()
                .columns
                .is_empty();
            if has_cols {
                self.tabs[idx].selected_cell = Some((row_ix, 0));
                if idx == self.active_tab_idx && self.show_inspector {
                    self.load_selected_cell_into_inspector(window, cx);
                }
            }
            cx.notify();
            return;
        }
        let Some(col_ix) = self.tabs[idx]
            .table_state
            .read(cx)
            .delegate()
            .visual_to_data_col(visual_col_ix)
        else {
            return;
        };
        self.tabs[idx].selected_cell = Some((row_ix, col_ix));
        if idx == self.active_tab_idx {
            if open_drawer {
                self.open_inspector_focused(window, cx);
                return;
            }
            self.load_selected_cell_into_inspector(window, cx);
        } else if open_drawer {
            self.show_inspector = true;
        }
        cx.notify();
    }

    fn open_inspector_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_inspector = true;
        self.load_selected_cell_into_inspector(window, cx);
        self.inspector_editor.update(cx, |ed, cx| {
            ed.focus(window, cx);
        });
        cx.notify();
    }

    fn load_selected_cell_into_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let cell_val = {
            let table = self.active_tab().table_state.read(cx);
            table.delegate().display_value(row_ix, col_ix).cloned()
        };
        let Some(val) = cell_val else {
            return;
        };

        let formatted = match &val {
            CellValue::Null => "NULL".to_string(),
            CellValue::Json(raw) => serde_json::from_str::<serde_json::Value>(raw)
                .and_then(|v| serde_json::to_string_pretty(&v))
                .unwrap_or_else(|_| raw.to_string()),
            CellValue::Bytes(bytes) => {
                let hex: String = bytes
                    .chunks(16)
                    .enumerate()
                    .map(|(line, chunk)| {
                        let cols: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                        format!("{:04x}: {}", line * 16, cols.join(" "))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("-- {} bytes (hex)\n{hex}", bytes.len())
            }
            _ => val.display_text(),
        };

        self.inspector_editor.update(cx, |ed, cx| {
            ed.set_value(formatted, window, cx);
        });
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

    fn is_active_tab_editable(&self) -> bool {
        let is_ro = self
            .connection_by_id(self.active_tab().connection_id)
            .is_some_and(|e| e.config.read_only);
        !is_ro && self.active_tab().has_editable_result()
    }

    fn resolve_table_for_select(&self, sql: &str, engine: EngineKind) -> Option<TableInfo> {
        let (schema_opt, table_name) = extract_single_select_table(sql, engine)?;
        self.schemas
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

    fn reload_scripts(&mut self, cx: &mut Context<Self>) {
        self.saved_scripts = list_scripts(&self.scripts_dir).unwrap_or_default();
        cx.notify();
    }

    fn reload_history(&mut self, cx: &mut Context<Self>) {
        let query = self.history_search_input.read(cx).value().to_string();
        let filter = (!query.trim().is_empty()).then_some(query.as_str());
        if let Ok(entries) = self
            .store
            .list_history(Some(self.active_connection_id), filter, 100)
        {
            self.history_entries = entries;
        }
        cx.notify();
    }

    fn refresh_palette_items(&mut self, cx: &mut Context<Self>) {
        let query = self.palette_input.read(cx).value().to_string();
        let configs: Vec<ConnectionConfig> =
            self.connections.iter().map(|c| c.config.clone()).collect();
        self.palette_items =
            build_palette_items(&query, &configs, &self.schemas, &self.saved_scripts);
        self.palette_selected = 0;
        cx.notify();
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_modals();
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
            PaletteAction::SwitchConnection(id) => self.switch_connection(id, window, cx),
            PaletteAction::OpenScript(path) => self.open_script_tab(path, window, cx),
            PaletteAction::NewTab => self.new_console_tab(window, cx),
            PaletteAction::RunScript => self.run_active_tab_full_script(cx),
            PaletteAction::ExplainQuery => self.explain_active_query(cx),
            PaletteAction::FormatSql => self.format_active_sql(window, cx),
            PaletteAction::ExpandSelectStar => self.refactor_expand_select_star(window, cx),
            PaletteAction::QualifyColumns => self.refactor_qualify_columns(window, cx),
            PaletteAction::ExtractCte => self.refactor_extract_cte(window, cx),
            PaletteAction::OpenErDiagram => {
                self.close_all_modals();
                self.show_er_modal = true;
                cx.notify();
            }
            PaletteAction::OpenSchemaDiff => self.open_schema_diff_modal(cx),
            PaletteAction::OpenDataCompare => self.open_data_compare_modal(cx),
            PaletteAction::OpenDbSearch => self.open_db_search_modal(window, cx),
            PaletteAction::ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                cx.notify();
            }
            PaletteAction::ToggleResultsLayout => self.toggle_results_layout(cx),
            PaletteAction::ToggleTranspose => self.toggle_transpose_active_grid(cx),
            PaletteAction::ToggleChartView => {
                self.show_chart_view = !self.show_chart_view;
                cx.notify();
            }
            PaletteAction::ToggleVimMode => {
                self.toggle_vim_mode(cx);
            }
            PaletteAction::OpenSessionMonitor => {
                self.open_sessions_modal(cx);
            }
            PaletteAction::OpenAiAssistant => {
                self.show_ai_sidebar = true;
                self.ai_error = None;
                if self.ai_provider == AiProvider::Ollama {
                    self.refresh_ollama_models(cx);
                }
                cx.notify();
            }
            PaletteAction::InspectTableDdl => {
                if let Some(tbl) = self
                    .active_tab()
                    .table_info
                    .clone()
                    .or_else(|| self.schemas.first().and_then(|s| s.tables.first().cloned()))
                {
                    self.open_ddl_modal(tbl, window, cx);
                }
            }
            PaletteAction::OpenTableDesigner => {
                self.close_all_modals();
                self.show_table_designer_modal = true;
                cx.notify();
            }
            PaletteAction::OpenDumpRestore => {
                self.close_all_modals();
                self.dump_tools = detect_native_dump_tools();
                self.dump_status = None;
                self.show_dump_modal = true;
                cx.notify();
            }
            PaletteAction::OpenImportWizard => {
                self.close_all_modals();
                self.import_wizard_status = None;
                self.show_import_wizard_modal = true;
                cx.notify();
            }
            PaletteAction::SaveScript => self.save_active_tab_script(window, cx),
            PaletteAction::ToggleConnect => {
                if self.show_connect_modal {
                    self.show_connect_modal = false;
                    cx.notify();
                } else {
                    self.open_new_connection_modal(window, cx);
                }
            }
            PaletteAction::RefreshSchema => self.refresh_schema(cx),
            PaletteAction::ReconnectActive => self.reconnect_active_connection(window, cx),
            PaletteAction::ShowHistory => {
                self.bottom_tab = BottomTab::History;
                self.reload_history(cx);
            }
            PaletteAction::ToggleInspector => {
                if self.show_inspector {
                    self.show_inspector = false;
                    cx.notify();
                } else {
                    self.open_inspector_focused(window, cx);
                }
            }
            PaletteAction::OpenDiffPreview => self.open_diff_modal(window, cx),
            PaletteAction::OpenInsertRow => self.open_insert_modal(window, cx),
            PaletteAction::OpenExportDialog => self.open_export_modal(window, cx),
            PaletteAction::OpenTransferConnections => self.open_transfer_modal(cx),
            PaletteAction::CopySelection => self.copy_selection_formatted(cx),
            PaletteAction::ExportFile(fmt) => self.export_results_to_file(fmt, window, cx),
            PaletteAction::ImportCsv => self.import_csv_into_active_table(window, cx),
            PaletteAction::OpenSettings => {
                self.open_settings_modal(cx);
            }
            PaletteAction::SetTheme(preset) => self.apply_theme_preset(preset, window, cx),
            PaletteAction::ToggleTheme => self.toggle_theme(window, cx),
        }
    }

    fn next_console_title_for(&mut self, conn_id: Uuid) -> String {
        let num = self.next_console_by_conn.entry(conn_id).or_insert(1);
        let title = format!("console-{}.sql", *num);
        *num += 1;
        title
    }

    fn ensure_active_tab_for_connection(
        &mut self,
        conn_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(&tab_id) = self.active_tab_by_conn.get(&conn_id) {
            if let Some(idx) = self
                .tabs
                .iter()
                .position(|t| t.id == tab_id && t.connection_id == conn_id)
            {
                self.active_tab_idx = idx;
                return;
            }
        }
        if let Some(idx) = self.tabs.iter().position(|t| t.connection_id == conn_id) {
            self.active_tab_idx = idx;
            let tab_id = self.tabs[idx].id;
            self.active_tab_by_conn.insert(conn_id, tab_id);
            return;
        }

        let conn_header = self
            .connection_by_id(conn_id)
            .map(|c| {
                format!(
                    "-- {} ({}) SQL console\n",
                    c.config.name,
                    c.config.engine().display_name()
                )
            })
            .unwrap_or_else(|| "-- New SQL console\n".to_string());
        let title = self.next_console_title_for(conn_id);
        let tab = QueryTab::new(
            title,
            TabKind::Console,
            conn_id,
            conn_header,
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
        self.active_tab_by_conn.insert(conn_id, tab_id);
        self.subscribe_tab_events(new_idx, window, cx);
        self.persist_consoles_for_connection(conn_id, cx);
    }

    fn new_console_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        let title = self.next_console_title_for(conn_id);
        let tab = QueryTab::new(
            title,
            TabKind::Console,
            conn_id,
            "-- New SQL console\n",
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
        self.active_tab_by_conn.insert(conn_id, tab_id);
        self.subscribe_tab_events(new_idx, window, cx);
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let tab_conn = self.tabs[idx].connection_id;
        let conn_tab_count = self
            .tabs
            .iter()
            .filter(|t| t.connection_id == tab_conn)
            .count();
        if conn_tab_count <= 1 {
            return;
        }
        if let Some(cancel) = self.tabs[idx].active_cancel.take() {
            cancel.cancel();
        }
        let removed_id = self.tabs[idx].id;
        self.tabs.remove(idx);

        if self.active_tab_by_conn.get(&tab_conn) == Some(&removed_id) {
            self.active_tab_by_conn.remove(&tab_conn);
        }

        if let Some(next_idx) = self
            .tabs
            .iter()
            .position(|t| t.connection_id == self.active_connection_id)
        {
            self.active_tab_idx = next_idx;
            let next_id = self.tabs[next_idx].id;
            self.active_tab_by_conn
                .insert(self.active_connection_id, next_id);
        } else if self.active_tab_idx >= self.tabs.len() {
            self.active_tab_idx = self.tabs.len().saturating_sub(1);
        }
        self.persist_consoles_for_connection(tab_conn, cx);
        cx.notify();
    }

    fn select_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.active_tab_idx = idx;
        let tab_conn = self.tabs[idx].connection_id;
        let tab_id = self.tabs[idx].id;
        self.active_tab_by_conn.insert(tab_conn, tab_id);
        self.persist_consoles_for_connection(tab_conn, cx);
        if tab_conn != self.active_connection_id {
            self.active_connection_id = tab_conn;
            self.refresh_schema(cx);
            self.reload_history(cx);
        }
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        cx.notify();
    }

    fn open_script_tab(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        if let Some(existing_idx) = self
            .tabs
            .iter()
            .position(|t| t.connection_id == conn_id && t.file_path.as_ref() == Some(&path))
        {
            self.select_tab(existing_idx, window, cx);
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
                    conn_id,
                    contents,
                    Some(path.clone()),
                    None,
                    self.sql_lsp.clone(),
                    window,
                    cx,
                );
                let tab_id = tab.id;
                self.tabs.push(tab);
                let new_idx = self.tabs.len() - 1;
                self.active_tab_idx = new_idx;
                self.active_tab_by_conn.insert(conn_id, tab_id);
                self.subscribe_tab_events(new_idx, window, cx);
                self.persist_consoles_for_connection(conn_id, cx);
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
            let _ = this.update(cx, |ws, cx| match write_res {
                Ok(()) => {
                    if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                        let name = path
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "script.sql".to_string());
                        ws.tabs[idx].title = name;
                        ws.tabs[idx].file_path = Some(path.clone());
                        ws.persist_single_console(tab_id, cx);
                    }
                    ws.status_notice = Some(format!("Saved {}", path.display()));
                    ws.reload_scripts(cx);
                }
                Err(err) => {
                    ws.status_notice = Some(format!("Save failed: {err}"));
                    cx.notify();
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

    fn apply_inspector_cell_edit(
        &mut self,
        set_null: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_active_tab_editable() {
            self.status_notice =
                Some("Editing requires a writable Table Viewer tab with a Primary Key".to_string());
            cx.notify();
            return;
        }
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        let Some(pk_values) = self.active_tab().extract_pk_values(row_ix) else {
            self.status_notice = Some("Could not resolve primary key for row".to_string());
            cx.notify();
            return;
        };
        let Some((col_name, data_type, nullable, _)) = self.selected_cell_column_spec() else {
            return;
        };
        let old_val = self
            .active_tab()
            .active_result()
            .and_then(|res| res.rows.get(row_ix))
            .and_then(|r| r.get(col_ix))
            .cloned()
            .unwrap_or(CellValue::Null);

        let validated = if set_null {
            if !nullable {
                Err(format!("Column '{col_name}' is NOT NULL"))
            } else {
                Ok(CellValue::Null)
            }
        } else {
            let raw = self.inspector_editor.read(cx).value().to_string();
            validate_and_parse_cell_input(&raw, &data_type, nullable, &col_name, &old_val)
        };
        let new_val = match validated {
            Ok(val) => val,
            Err(err_msg) => {
                self.cell_edit_error = Some(err_msg);
                cx.notify();
                return;
            }
        };
        self.cell_edit_error = None;
        self.date_picker_open = false;

        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.set_cell_edit(CellEdit {
                row_ix,
                col_ix,
                column: col_name.clone(),
                old_value: old_val,
                new_value: new_val,
                pk_values,
            });
        }
        self.active_tab().sync_overlays_to_table(cx);
        self.load_selected_cell_into_inspector(window, cx);
        let pending = self.active_tab().pending_edits_count();
        self.status_notice = Some(format!(
            "Staged edit on {col_name} ({pending} pending change(s) — click Review SQL & Commit)"
        ));
        cx.notify();
    }

    fn revert_inspector_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row_ix, col_ix)) = self.active_tab().selected_cell else {
            return;
        };
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.revert_cell(row_ix, col_ix);
        }
        self.active_tab().sync_overlays_to_table(cx);
        self.load_selected_cell_into_inspector(window, cx);
        self.status_notice = Some("Reverted cell edit".to_string());
        cx.notify();
    }

    fn toggle_delete_selected_row(&mut self, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            return;
        }
        let Some((row_ix, _)) = self.active_tab().selected_cell else {
            return;
        };
        let Some(pk_values) = self.active_tab().extract_pk_values(row_ix) else {
            return;
        };
        let marked = if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.toggle_delete_row(row_ix, pk_values)
        } else {
            false
        };
        self.active_tab().sync_overlays_to_table(cx);
        self.status_notice = Some(if marked {
            format!("Marked row {} for DELETE (pending commit)", row_ix + 1)
        } else {
            format!("Unmarked row {} from deletion", row_ix + 1)
        });
        cx.notify();
    }

    fn discard_pending_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.clear();
        }
        self.active_tab().sync_overlays_to_table(cx);
        if self.show_inspector {
            self.load_selected_cell_into_inspector(window, cx);
        }
        self.show_diff_modal = false;
        self.status_notice = Some("Discarded all pending changes".to_string());
        cx.notify();
    }

    fn open_diff_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.active_engine();
        let Some(cs) = self.active_tab().changeset.as_ref() else {
            self.status_notice = Some("No editable table active".to_string());
            cx.notify();
            return;
        };
        if cs.is_empty() {
            self.status_notice = Some("No pending changes to commit".to_string());
            cx.notify();
            return;
        }
        let script = cs.preview_script(engine);
        self.close_all_modals();
        self.diff_preview_editor.update(cx, |ed, cx| {
            ed.set_value(script, window, cx);
        });
        self.show_diff_modal = true;
        cx.notify();
    }

    fn refresh_active_result_after_mutation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab().kind == TabKind::TableViewer {
            self.apply_table_filters(false, window, cx);
        } else if let Some(src_sql) = self
            .active_tab()
            .active_statement_result()
            .map(|r| r.source_sql.clone())
            .filter(|s| !s.trim().is_empty())
        {
            self.execute_statements_in_active_tab(vec![src_sql], cx);
        }
    }

    fn toggle_auto_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = entry.driver.clone() else {
            self.status_notice = Some("Connect to the database before changing Tx mode".into());
            cx.notify();
            return;
        };
        if !driver.supports_transactions() {
            self.status_notice = Some(format!(
                "{} uses auto-commit (multi-statement transactions not supported)",
                entry.config.engine().display_name()
            ));
            cx.notify();
            return;
        }

        if entry.auto_commit {
            if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == conn_id) {
                slot.auto_commit = false;
            }
            self.status_notice = Some(format!(
                "Switched {} to Manual Tx — writes stay uncommitted until Commit/Rollback",
                entry.config.name
            ));
            cx.notify();
        } else if entry.in_transaction {
            // Switching from Manual -> Auto commits any open transaction first (DataGrip behavior).
            let name = entry.config.name.clone();
            self.is_committing = true;
            self.status_notice = Some(format!(
                "Committing open transaction on {name} before switching to Auto..."
            ));
            cx.notify();
            let rx = runtime::spawn_db(async move { driver.commit_transaction().await });
            cx.spawn_in(window, async move |this, cx| {
                let Ok(outcome) = rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.is_committing = false;
                    match outcome {
                        Ok(()) => {
                            if let Some(slot) =
                                ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                            {
                                slot.auto_commit = true;
                                slot.in_transaction = false;
                                slot.uncommitted_changes = 0;
                            }
                            ws.status_notice = Some(format!(
                                "Committed open transaction on {name} and switched to Auto-commit"
                            ));
                            ws.refresh_schema(cx);
                        }
                        Err(err) => {
                            ws.status_notice = Some(format!("Commit failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            if let Some(slot) = self.connections.iter_mut().find(|c| c.config.id == conn_id) {
                slot.auto_commit = true;
            }
            self.status_notice = Some(format!("Switched {} to Auto-commit", entry.config.name));
            cx.notify();
        }
    }

    fn commit_manual_transaction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        if !entry.in_transaction || entry.uncommitted_changes == 0 {
            return;
        }
        let Some(driver) = entry.driver else {
            return;
        };
        let name = entry.config.name.clone();
        self.is_committing = true;
        self.status_notice = Some(format!("Committing transaction on {name}..."));
        cx.notify();

        let rx = runtime::spawn_db(async move { driver.commit_transaction().await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_committing = false;
                match outcome {
                    Ok(()) => {
                        if let Some(slot) =
                            ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                        {
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                        }
                        ws.status_notice = Some(format!("Committed transaction on {name}"));
                        ws.refresh_schema(cx);
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error = Some(format!("Commit failed: {err}"));
                        ws.status_notice = Some("Commit failed".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rollback_manual_transaction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn_id = self.active_connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        if !entry.in_transaction || entry.uncommitted_changes == 0 {
            return;
        }
        let Some(driver) = entry.driver else {
            return;
        };
        let name = entry.config.name.clone();
        self.is_committing = true;
        self.status_notice = Some(format!("Rolling back transaction on {name}..."));
        cx.notify();

        let rx = runtime::spawn_db(async move { driver.rollback_transaction().await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_committing = false;
                match outcome {
                    Ok(()) => {
                        if let Some(slot) =
                            ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                        {
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                        }
                        ws.status_notice = Some(format!("Rolled back transaction on {name}"));
                        ws.refresh_schema(cx);
                        ws.refresh_active_result_after_mutation(window, cx);
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error = Some(format!("Rollback failed: {err}"));
                        ws.status_notice = Some("Rollback failed".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn commit_pending_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = entry.driver else {
            return;
        };
        let engine = entry.config.engine();
        let conn_name = entry.config.name.clone();
        let manual_mode = !entry.auto_commit && driver.supports_transactions();
        let already_in_tx = entry.in_transaction;

        let Some(cs) = self.active_tab().changeset.as_ref() else {
            return;
        };
        let stmts = cs.generate_sql(engine);
        if stmts.is_empty() {
            self.show_diff_modal = false;
            cx.notify();
            return;
        }
        let stmt_count = stmts.len();

        let combined_sql = cs.preview_script(engine);
        self.is_committing = true;
        self.status_notice = Some(if manual_mode {
            format!("Applying {stmt_count} change(s) in manual transaction...")
        } else {
            format!("Applying & committing {stmt_count} change(s)...")
        });
        cx.notify();

        let rx = runtime::spawn_db(async move {
            if manual_mode && !already_in_tx {
                driver.begin_transaction().await?;
            }
            driver.execute_transaction(&stmts).await
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_committing = false;
                match outcome {
                    Ok(affected) => {
                        let _ = ws.store.record_history(&NewHistoryEntry {
                            connection_id: conn_id,
                            connection_name: conn_name,
                            engine,
                            sql: combined_sql,
                            elapsed_ms: 0,
                            row_count: Some(affected),
                            succeeded: true,
                            error_message: None,
                        });
                        if manual_mode {
                            if let Some(slot) =
                                ws.connections.iter_mut().find(|c| c.config.id == conn_id)
                            {
                                slot.in_transaction = true;
                                slot.uncommitted_changes += stmt_count;
                            }
                        }
                        if let Some(idx) = ws.tab_idx_by_id(tab_id) {
                            if let Some(cs) = ws.tabs[idx].changeset.as_mut() {
                                cs.clear();
                            }
                            ws.tabs[idx].sync_overlays_to_table(cx);
                        }
                        ws.show_diff_modal = false;
                        ws.status_notice = Some(if manual_mode {
                            format!(
                                "Applied {affected} row(s) in open transaction — click Commit or Rollback"
                            )
                        } else {
                            format!("Applied & committed ({affected} row(s) affected)")
                        });
                        ws.reload_history(cx);
                        ws.refresh_active_result_after_mutation(window, cx);
                        ws.refresh_schema(cx);
                    }
                    Err(err) => {
                        let err_str = err.to_string();
                        let _ = ws.store.record_history(&NewHistoryEntry {
                            connection_id: conn_id,
                            connection_name: conn_name,
                            engine,
                            sql: combined_sql,
                            elapsed_ms: 0,
                            row_count: None,
                            succeeded: false,
                            error_message: Some(err_str.clone()),
                        });
                        ws.show_diff_modal = false;
                        ws.active_tab_mut().last_error =
                            Some(format!("Apply failed (rolled back): {err_str}"));
                        ws.status_notice = Some("Apply failed (rolled back)".to_string());
                        ws.reload_history(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_insert_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            self.status_notice = Some("Open a writable table (▶) to insert rows".to_string());
            cx.notify();
            return;
        }
        let Some(info) = self.active_tab().table_info.as_ref() else {
            return;
        };
        let mut obj = serde_json::Map::new();
        for col in &info.columns {
            if col.is_primary_key && col.data_type.to_uppercase().contains("INT") {
                continue;
            }
            let sample = if col.nullable {
                serde_json::Value::Null
            } else if col.data_type.to_uppercase().contains("INT") {
                serde_json::Value::Number(0.into())
            } else if col.data_type.to_uppercase().contains("BOOL") {
                serde_json::Value::Bool(true)
            } else {
                serde_json::Value::String(String::new())
            };
            obj.insert(col.name.clone(), sample);
        }
        let template = serde_json::to_string_pretty(&serde_json::Value::Object(obj))
            .unwrap_or_else(|_| "{\n  \n}".to_string());
        self.close_all_modals();
        self.insert_row_editor.update(cx, |ed, cx| {
            ed.set_value(template, window, cx);
        });
        self.insert_error = None;
        self.show_insert_modal = true;
        cx.notify();
    }

    fn stage_insert_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.insert_row_editor.read(cx).value().to_string();
        let parsed: serde_json::Value = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(err) => {
                self.insert_error = Some(format!("Invalid JSON object: {err}"));
                cx.notify();
                return;
            }
        };
        let Some(map) = parsed.as_object() else {
            self.insert_error = Some("Expected a JSON object mapping column -> value".to_string());
            cx.notify();
            return;
        };

        let values: Vec<(String, CellValue)> = map
            .iter()
            .map(|(k, v)| {
                let cell = match v {
                    serde_json::Value::Null => CellValue::Null,
                    serde_json::Value::Bool(b) => CellValue::Bool(*b),
                    serde_json::Value::Number(n) => {
                        if let Some(i) = n.as_i64() {
                            CellValue::Int(i)
                        } else if let Some(f) = n.as_f64() {
                            CellValue::Float(f)
                        } else {
                            CellValue::Decimal(Arc::from(n.to_string()))
                        }
                    }
                    serde_json::Value::String(s) => CellValue::Text(Arc::from(s.as_str())),
                    other => CellValue::Json(Arc::from(other.to_string())),
                };
                (k.clone(), cell)
            })
            .collect();

        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.add_insert_row(values);
        }
        self.show_insert_modal = false;
        self.insert_error = None;
        self.open_diff_modal(window, cx);
    }

    fn export_results_to_file(
        &mut self,
        format: ExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(res) = self.active_tab().active_result().cloned() else {
            self.status_notice = Some("No query results to export".to_string());
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        let (schema, table) = self
            .active_tab()
            .table_info
            .as_ref()
            .map(|t| (t.schema.clone(), t.name.clone()))
            .unwrap_or_else(|| (String::new(), "query_result".to_string()));

        let content = match format {
            ExportFormat::Csv => res.to_csv(),
            ExportFormat::Jsonl => res.to_jsonl(),
            ExportFormat::SqlInserts => res.to_sql_inserts(&schema, &table, engine),
            ExportFormat::Markdown => res.to_markdown(),
        };

        let suggested = format!("{table}.{}", format.extension());
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let row_count = res.rows.len();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, content);
            let _ = this.update(cx, |ws, cx| match write_res {
                Ok(()) => {
                    ws.status_notice = Some(format!(
                        "Exported {row_count} rows as {} to {}",
                        format.label(),
                        path.display()
                    ));
                    cx.notify();
                }
                Err(err) => {
                    ws.status_notice = Some(format!("Export failed: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn import_csv_into_active_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_tab_editable() {
            self.status_notice =
                Some("Open a writable Table Viewer tab first to import CSV".to_string());
            cx.notify();
            return;
        }
        let Some(info) = self.active_tab().table_info.clone() else {
            return;
        };
        let Some(driver) = self.active_driver() else {
            return;
        };
        let engine = self.active_engine();

        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format!("Import CSV into {}", info.qualified_name()).into()),
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let csv_text = match std::fs::read_to_string(&path) {
                Ok(s) => s,
                Err(err) => {
                    let _ = this.update(cx, |ws, cx| {
                        ws.active_tab_mut().last_error = Some(format!("Failed to read CSV: {err}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let stmts = match csv_to_insert_statements(&info.schema, &info.name, engine, &csv_text)
            {
                Ok(s) => s,
                Err(err) => {
                    let _ = this.update(cx, |ws, cx| {
                        ws.active_tab_mut().last_error = Some(format!("CSV parse error: {err}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let count = stmts.len();
            let tx_rx = runtime::spawn_db(async move { driver.execute_transaction(&stmts).await });
            let Ok(tx_res) = tx_rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                match tx_res {
                    Ok(affected) => {
                        ws.status_notice = Some(format!(
                            "Imported {count} CSV row(s) into {} ({affected} affected)",
                            info.name
                        ));
                        ws.apply_table_filters(false, window, cx);
                        ws.refresh_schema(cx);
                    }
                    Err(err) => {
                        ws.active_tab_mut().last_error =
                            Some(format!("CSV import rolled back: {err}"));
                        ws.status_notice = Some("CSV import failed".to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_table_filters(
        &mut self,
        reset_page: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_table_viewer = self.active_tab().kind == TabKind::TableViewer;
        let Some(info) = self.active_tab().table_info.clone() else {
            return;
        };
        if reset_page {
            self.active_tab_mut().page_index = 0;
        }
        let where_clause = self
            .active_tab()
            .filter_where_input
            .read(cx)
            .value()
            .to_string();
        let order_by = self
            .active_tab()
            .filter_order_input
            .read(cx)
            .value()
            .to_string();
        let limit = if is_table_viewer {
            self.active_tab().page_size.max(1)
        } else {
            self.max_rows.max(1)
        };
        let offset = self.active_tab().page_index * limit;
        let engine = self.active_engine();

        // Fetch `limit + 1` rows so the driver sets `truncated = true` iff a next page exists.
        let sql = build_table_query(
            &info.schema,
            &info.name,
            engine,
            Some(where_clause.as_str()),
            Some(order_by.as_str()),
            limit.saturating_add(1),
            offset,
        );
        if is_table_viewer {
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(sql.clone(), window, cx);
            });
        }
        if let Some(cs) = self.active_tab_mut().changeset.as_mut() {
            cs.clear();
        }
        self.execute_statements_in_active_tab(vec![sql], cx);
    }

    fn clear_table_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab().filter_where_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.active_tab().filter_order_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.apply_table_filters(true, window, cx);
    }

    fn refresh_schema(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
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
                ws.databases = databases;
                ws.active_database = current_db;
                if let Some(ref db_name) = ws.active_database {
                    ws.expanded_tables.insert(format!("db:{db_name}"));
                }
                match outcome {
                    Ok(schemas) => {
                        ws.schemas = schemas;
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
                        let active_id = ws.active_tab().id;
                        ws.refresh_tab_diagnostics(active_id, cx);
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

    fn switch_active_database(&mut self, database: String, cx: &mut Context<Self>) {
        self.database_dropdown_pos = None;
        self.schema_dropdown_pos = None;
        if self
            .active_database
            .as_deref()
            .is_some_and(|cur| cur == database)
        {
            self.expanded_tables.insert(format!("db:{database}"));
            cx.notify();
            return;
        }
        let Some(driver) = self.active_driver() else {
            return;
        };
        let target_id = self.active_connection_id;
        let db_name = database.clone();
        self.is_switching_database = true;
        self.switching_database_name = Some(db_name.clone());
        self.status_notice = Some(format!("Switching database to '{db_name}'..."));
        cx.notify();

        let rx = runtime::spawn_db(async move {
            driver.switch_database(&db_name).await?;
            let schemas = driver.load_schema().await?;
            let databases = driver.list_databases().await.unwrap_or_default();
            let current_db = driver.current_database().or(Some(db_name));
            Ok::<_, opengrip_core::DbError>((schemas, databases, current_db))
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    ws.is_switching_database = false;
                    ws.switching_database_name = None;
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_switching_database = false;
                ws.switching_database_name = None;
                if ws.active_connection_id != target_id {
                    return;
                }
                match outcome {
                    Ok((schemas, databases, current_db)) => {
                        if let Some(entry) =
                            ws.connections.iter_mut().find(|c| c.config.id == target_id)
                        {
                            entry.in_transaction = false;
                            entry.uncommitted_changes = 0;
                        }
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
                        if let Some(ref focus_schema) = ws.active_schema {
                            ws.expanded_tables.insert(format!("schema:{focus_schema}"));
                            ws.expanded_tables
                                .insert(format!("folder:{focus_schema}:tables"));
                        }
                        ws.sync_shared_schemas();
                        let active_id = ws.active_tab().id;
                        ws.refresh_tab_diagnostics(active_id, cx);
                        ws.status_notice = Some(format!(
                            "Active database: {}",
                            current_db.as_deref().unwrap_or(&database)
                        ));
                    }
                    Err(err) => {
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

    fn sync_shared_schemas(&self) {
        let hidden = self.hidden_schemas_by_conn.get(&self.active_connection_id);
        let mut ordered: Vec<SchemaInfo> = self
            .schemas
            .iter()
            .filter(|s| hidden.is_none_or(|h| !h.contains(&s.name.to_ascii_lowercase())))
            .cloned()
            .collect();
        if let Some(ref active) = self.active_schema {
            if let Some(pos) = ordered
                .iter()
                .position(|s| s.name.eq_ignore_ascii_case(active))
            {
                if pos > 0 {
                    let chosen = ordered.remove(pos);
                    ordered.insert(0, chosen);
                }
            }
        }
        if let Ok(mut guard) = self.shared_schemas.write() {
            *guard = ordered;
        }
        if let Ok(mut guard) = self.shared_engine.write() {
            *guard = self.active_engine();
        }
    }

    fn toggle_schema_visibility(&mut self, schema_name: String, cx: &mut Context<Self>) {
        let entry = self
            .hidden_schemas_by_conn
            .entry(self.active_connection_id)
            .or_default();
        let key = schema_name.to_ascii_lowercase();
        if !entry.remove(&key) {
            entry.insert(key);
        }
        self.sync_shared_schemas();
        cx.notify();
    }

    fn select_active_schema(&mut self, schema: Option<String>, cx: &mut Context<Self>) {
        self.schema_dropdown_pos = None;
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

        let active_id = self.active_tab().id;
        self.refresh_tab_diagnostics(active_id, cx);

        if let Some(schema_name) = schema {
            if let Some(driver) = self.active_driver() {
                let target_conn = self.active_connection_id;
                let schema_for_db = schema_name.clone();
                let rx =
                    runtime::spawn_db(
                        async move { driver.set_active_schema(&schema_for_db).await },
                    );
                self.status_notice = Some(format!("Switching active schema to {schema_name}..."));
                cx.spawn(async move |this, cx| {
                    let Ok(res) = rx.await else {
                        return;
                    };
                    let _ = this.update(cx, |ws, cx| {
                        if ws.active_connection_id != target_conn {
                            return;
                        }
                        match res {
                            Ok(()) => {
                                ws.status_notice = Some(format!(
                                    "Active schema set to '{schema_name}' (session + autocomplete)"
                                ));
                            }
                            Err(err) => {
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
                self.status_notice = Some(format!("Schema focus set to '{schema_name}'"));
            }
        } else {
            self.status_notice = Some("Showing all schemas in explorer".to_string());
        }
        cx.notify();
    }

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

    fn execute_statements_in_active_tab(
        &mut self,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        // Production safety guard: require typing connection name for destructive statements on PROD
        if let Some(entry) = self.active_entry() {
            if entry.config.environment == EnvironmentTag::Production {
                let engine = entry.config.engine();
                let mut warnings = Vec::new();
                for s in &statements {
                    for w in analyze_sql(s, engine).warnings {
                        warnings.push(w.message());
                    }
                }
                if !warnings.is_empty() {
                    self.close_all_modals();
                    self.prod_confirm_statements = statements;
                    self.prod_confirm_warnings = warnings;
                    self.show_prod_confirm_modal = true;
                    cx.notify();
                    return;
                }
            }
        }
        self.execute_statements_checked_params(statements, cx);
    }

    fn execute_statements_checked_params(
        &mut self,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        // Detect DataGrip-style query parameters (`:name`, `$1`, `?`) and prompt user before executing.
        let joined = statements.join("\n;\n");
        let params = unique_param_names(&joined);
        if !params.is_empty() {
            self.close_all_modals();
            self.pending_param_statements = statements;
            self.param_inputs.clear();
            self.show_params_modal = true;
            self.status_notice = Some(format!(
                "Query requires {} parameter(s): {}",
                params.len(),
                params.join(", ")
            ));
            cx.notify();
            return;
        }
        self.execute_statements_in_active_tab_direct(statements, cx);
    }

    fn execute_statements_in_active_tab_direct(
        &mut self,
        statements: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            self.active_tab_mut().last_error = Some("No active database connection".to_string());
            cx.notify();
            return;
        };
        let Some(driver) = entry.driver else {
            self.active_tab_mut().last_error = Some(
                "Connection is disconnected — click it in the sidebar to connect.".to_string(),
            );
            cx.notify();
            return;
        };

        let engine = entry.config.engine();
        let conn_name = entry.config.name.clone();
        let manual_mode = !entry.auto_commit && driver.supports_transactions();
        let mut in_tx_now = entry.in_transaction;
        let mut combined_warnings = Vec::new();
        let mut any_write = false;
        let mut stmt_is_write = Vec::with_capacity(statements.len());
        for sql in &statements {
            let analysis = analyze_sql(sql, engine);
            any_write |= analysis.is_write;
            stmt_is_write.push(analysis.is_write);
            combined_warnings.extend(analysis.warnings);
        }

        let is_table_viewer_tab = self.active_tab().kind == TabKind::TableViewer;
        let table_page_index = self.active_tab().page_index;
        let page_size = if is_table_viewer_tab {
            self.active_tab().page_size.max(1)
        } else {
            self.max_rows.max(1)
        };

        let running_preview_sql = statements
            .first()
            .cloned()
            .unwrap_or_else(|| "SQL Query".to_string());
        let (abort_tx, mut abort_rx) = tokio::sync::oneshot::channel::<()>();
        let abort_slot = Arc::new(Mutex::new(Some(abort_tx)));
        let driver_cancel = driver.cancel_handle();
        let combined_cancel = opengrip_core::CancelHandle::new(move || {
            if let Some(ref c) = driver_cancel {
                c.cancel();
            }
            if let Ok(mut guard) = abort_slot.lock() {
                if let Some(tx) = guard.take() {
                    let _ = tx.send(());
                }
            }
        });

        let stmt_count = statements.len();
        let live_msg_rx = driver.subscribe_server_messages();
        {
            let tab = self.active_tab_mut();
            tab.safety_warnings = combined_warnings;
            tab.is_running = true;
            tab.last_error = None;
            tab.live_messages.clear();
            tab.active_cancel = Some(combined_cancel);
            tab.running_query = Some(RunningQueryInfo {
                sql: running_preview_sql,
                connection_name: conn_name.clone(),
                engine,
                started_at: Instant::now(),
            });
        }
        // Open History tab immediately so the user sees the running query & Stop button.
        self.bottom_tab = BottomTab::History;
        self.status_notice = Some(if stmt_count > 1 {
            format!("Running {stmt_count} statements...")
        } else {
            "Running query...".to_string()
        });
        self.spawn_running_timer_ticker(tab_id, live_msg_rx, cx);
        cx.notify();

        let rx = runtime::spawn_db(async move {
            let mut outcomes = Vec::with_capacity(statements.len());
            let mut tx_delta_writes: usize = 0;
            let mut ended_tx = false;
            let mut was_cancelled = false;

            for (idx, (sql, is_write)) in statements
                .into_iter()
                .zip(stmt_is_write.into_iter())
                .enumerate()
            {
                let upper = sql.trim().to_ascii_uppercase();
                let is_commit_cmd = upper.starts_with("COMMIT");
                let is_rollback_cmd = upper.starts_with("ROLLBACK");
                let is_begin_cmd =
                    upper.starts_with("BEGIN") || upper.starts_with("START TRANSACTION");

                if is_commit_cmd && in_tx_now {
                    match driver.commit_transaction().await {
                        Ok(()) => {
                            in_tx_now = false;
                            tx_delta_writes = 0;
                            ended_tx = true;
                            outcomes.push((
                                idx + 1,
                                sql,
                                false,
                                Ok(opengrip_core::QueryResult::command_ok(0, 0)),
                            ));
                            continue;
                        }
                        Err(err) => {
                            outcomes.push((idx + 1, sql, false, Err(err.to_string())));
                            break;
                        }
                    }
                }
                if is_rollback_cmd && in_tx_now {
                    match driver.rollback_transaction().await {
                        Ok(()) => {
                            in_tx_now = false;
                            tx_delta_writes = 0;
                            ended_tx = true;
                            outcomes.push((
                                idx + 1,
                                sql,
                                false,
                                Ok(opengrip_core::QueryResult::command_ok(0, 0)),
                            ));
                            continue;
                        }
                        Err(err) => {
                            outcomes.push((idx + 1, sql, false, Err(err.to_string())));
                            break;
                        }
                    }
                }

                if manual_mode && is_write && !is_begin_cmd && !in_tx_now {
                    if let Err(err) = driver.begin_transaction().await {
                        outcomes.push((idx + 1, sql, false, Err(err.to_string())));
                        break;
                    }
                    in_tx_now = true;
                }

                let (exec_sql, can_paginate) = if is_table_viewer_tab {
                    (sql.clone(), true)
                } else if let Some(wrapped) = wrap_paginated_select(&sql, engine, page_size, 0) {
                    (wrapped, true)
                } else {
                    (sql.clone(), false)
                };

                let exec_res = tokio::select! {
                    biased;
                    _ = &mut abort_rx => {
                        was_cancelled = true;
                        Err(opengrip_core::DbError::Cancelled)
                    }
                    res = driver.execute_query(&exec_sql, page_size) => res,
                };

                match exec_res {
                    Ok(res) => {
                        if is_begin_cmd {
                            in_tx_now = true;
                        } else if in_tx_now && is_write {
                            tx_delta_writes += 1;
                        }
                        outcomes.push((idx + 1, sql, can_paginate, Ok(res)));
                    }
                    Err(opengrip_core::DbError::Cancelled) => {
                        was_cancelled = true;
                        outcomes.push((
                            idx + 1,
                            sql,
                            can_paginate,
                            Err("Query stopped by user".to_string()),
                        ));
                        break;
                    }
                    Err(err) => {
                        outcomes.push((idx + 1, sql, can_paginate, Err(err.to_string())));
                        break;
                    }
                }
            }
            (
                outcomes,
                in_tx_now,
                tx_delta_writes,
                ended_tx,
                was_cancelled,
            )
        });

        cx.spawn(async move |this, cx| {
            let Ok((outcomes, final_in_tx, tx_delta_writes, ended_tx, was_cancelled)) = rx.await
            else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if let Some(slot) = ws.connections.iter_mut().find(|c| c.config.id == conn_id) {
                    slot.in_transaction = final_in_tx;
                    if ended_tx || !final_in_tx {
                        slot.uncommitted_changes = 0;
                    } else if tx_delta_writes > 0 {
                        slot.uncommitted_changes += tx_delta_writes;
                    }
                }

                let tab_is_table_viewer = ws
                    .tab_idx_by_id(tab_id)
                    .is_some_and(|i| ws.tabs[i].kind == TabKind::TableViewer);
                let existing_table_info = ws
                    .tab_idx_by_id(tab_id)
                    .and_then(|i| ws.tabs[i].table_info.clone());

                let had_streamed_msgs = ws
                    .tab_idx_by_id(tab_id)
                    .is_some_and(|i| !ws.tabs[i].live_messages.is_empty());

                let mut results = Vec::new();
                let mut total_ms = 0u64;
                let mut err_out: Option<String> = None;

                for (num, sql, can_paginate, res) in outcomes {
                    match res {
                        Ok(qres) => {
                            total_ms += qres.elapsed_ms;
                            let row_count =
                                qres.rows_affected.or_else(|| Some(qres.rows.len() as u64));
                            let _ = ws.store.record_history(&NewHistoryEntry {
                                connection_id: conn_id,
                                connection_name: conn_name.clone(),
                                engine,
                                sql: sql.clone(),
                                elapsed_ms: qres.elapsed_ms,
                                row_count,
                                succeeded: true,
                                error_message: None,
                            });
                            let up = sql.trim_start().to_ascii_uppercase();
                            let cat = if up.starts_with("CREATE")
                                || up.starts_with("ALTER")
                                || up.starts_with("DROP")
                            {
                                SqlAuditCategory::Ddl
                            } else {
                                SqlAuditCategory::UserQuery
                            };
                            ws.record_audit_log(
                                cat,
                                sql.clone(),
                                qres.elapsed_ms,
                                Some(qres.rows.len()),
                                None,
                            );
                            if !had_streamed_msgs {
                                for msg in &qres.messages {
                                    ws.record_audit_log(
                                        SqlAuditCategory::ServerLog,
                                        msg.clone(),
                                        qres.elapsed_ms,
                                        None,
                                        None,
                                    );
                                }
                            }
                            let resolved_table = if tab_is_table_viewer {
                                existing_table_info.clone()
                            } else if !qres.columns.is_empty() {
                                ws.resolve_table_for_select(&sql, engine)
                            } else {
                                None
                            };
                            let label = match (&resolved_table, stmt_count) {
                                (Some(ti), 1) => ti.name.clone(),
                                (Some(ti), _) => format!("{num}: {}", ti.name),
                                (None, 1) => "Result".to_string(),
                                (None, _) => format!("Result {num}"),
                            };
                            let has_next_page = qres.truncated;
                            let initial_page = if tab_is_table_viewer {
                                table_page_index
                            } else {
                                0
                            };
                            results.push(StatementResult::new_query_paged(
                                label,
                                sql,
                                qres,
                                resolved_table,
                                initial_page,
                                page_size,
                                has_next_page,
                                can_paginate,
                            ));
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
                    tab.running_query = None;
                    tab.active_cancel = None;
                    tab.last_error = if was_cancelled { None } else { err_out.clone() };
                    if !was_cancelled {
                        tab.live_messages.clear();
                    }
                    if !results.is_empty() {
                        tab.push_replacing_unpinned(results);
                        tab.sync_active_result_to_table(cx);
                    }
                }

                if was_cancelled {
                    ws.status_notice = Some("Query stopped by user".to_string());
                } else {
                    // Open and focus the Results tab when the query finishes!
                    ws.bottom_tab = BottomTab::Output;
                    ws.pending_focus_results = true;

                    if let Some(err) = err_out {
                        ws.status_notice = Some(format!("Query failed: {err}"));
                    } else if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                        let count = ws.tabs[tab_idx].results.len();
                        if count > 1 {
                            ws.status_notice =
                                Some(format!("Executed {count} statements in {total_ms} ms"));
                        } else if let Some(res) = ws.tabs[tab_idx].active_result() {
                            let msg_suffix = if res.messages.is_empty() {
                                String::new()
                            } else if res.messages.len() == 1 {
                                " · 1 server message".to_string()
                            } else {
                                format!(" · {} server messages", res.messages.len())
                            };
                            ws.status_notice = Some(if let Some(affected) = res.rows_affected {
                                format!(
                                    "Executed OK — {affected} row(s) affected in {} ms{msg_suffix}",
                                    res.elapsed_ms
                                )
                            } else if res.truncated {
                                format!(
                                    "Showing {} rows (more pages available) · {} ms{msg_suffix}",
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
                }

                ws.reload_history(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn spawn_running_timer_ticker(
        &self,
        tab_id: Uuid,
        live_rx: Option<std::sync::mpsc::Receiver<String>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let mut live_rx = live_rx;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let mut batch = Vec::new();
                if let Some(rx) = live_rx.as_mut() {
                    while let Ok(msg) = rx.try_recv() {
                        batch.push(msg);
                    }
                }
                let keep_going = this
                    .update(cx, |ws, cx| {
                        let Some(idx) = ws.tab_idx_by_id(tab_id) else {
                            return false;
                        };
                        let running = ws.tabs[idx].is_running;
                        if !batch.is_empty() {
                            let was_empty = ws.tabs[idx].live_messages.is_empty();
                            for msg in batch {
                                ws.tabs[idx].live_messages.push(msg.clone());
                                ws.record_audit_log(
                                    SqlAuditCategory::ServerLog,
                                    msg,
                                    0,
                                    None,
                                    None,
                                );
                            }
                            let count = ws.tabs[idx].live_messages.len();
                            if was_empty && ws.active_tab().id == tab_id {
                                ws.bottom_tab = BottomTab::Output;
                            }
                            if running {
                                ws.status_notice = Some(format!(
                                    "Running… ({count} server {})",
                                    if count == 1 { "message" } else { "messages" }
                                ));
                            }
                            cx.notify();
                        } else if running {
                            cx.notify();
                        }
                        running
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn paginate_active_result(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab().is_running {
            return;
        }
        if self.active_tab().kind == TabKind::TableViewer {
            if delta < 0 {
                if self.active_tab().page_index > 0 {
                    self.active_tab_mut().page_index -= 1;
                    self.apply_table_filters(false, window, cx);
                }
            } else if delta > 0 {
                let has_next = self
                    .active_tab()
                    .active_statement_result()
                    .and_then(StatementResult::page_info)
                    .is_some_and(|p| p.has_next());
                if has_next {
                    self.active_tab_mut().page_index += 1;
                    self.apply_table_filters(false, window, cx);
                }
            }
            return;
        }

        let tab_id = self.active_tab().id;
        let conn_id = self.active_tab().connection_id;
        let ridx = self.active_tab().active_result_idx;
        let Some(stmt_res) = self.active_tab().results.get(ridx).cloned() else {
            return;
        };
        let Some(page) = stmt_res.page_info() else {
            return;
        };
        if !page.can_paginate {
            return;
        }
        let target_page = if delta < 0 {
            if !page.has_prev() {
                return;
            }
            page.page_index.saturating_sub(1)
        } else {
            if !page.has_next() {
                return;
            }
            page.page_index.saturating_add(1)
        };

        let Some(entry) = self.connection_by_id(conn_id).cloned() else {
            return;
        };
        let Some(driver) = entry.driver else {
            self.status_notice = Some("Connection is disconnected.".to_string());
            cx.notify();
            return;
        };
        let engine = entry.config.engine();
        let conn_name = entry.config.name.clone();
        let page_size = page.page_size.max(1);
        let Some(wrapped_sql) =
            wrap_paginated_select(&stmt_res.source_sql, engine, page_size, target_page)
        else {
            return;
        };

        let (abort_tx, mut abort_rx) = tokio::sync::oneshot::channel::<()>();
        let abort_slot = Arc::new(Mutex::new(Some(abort_tx)));
        let driver_cancel = driver.cancel_handle();
        let combined_cancel = opengrip_core::CancelHandle::new(move || {
            if let Some(ref c) = driver_cancel {
                c.cancel();
            }
            if let Ok(mut guard) = abort_slot.lock() {
                if let Some(tx) = guard.take() {
                    let _ = tx.send(());
                }
            }
        });

        let result_id = stmt_res.id;
        {
            let tab = self.active_tab_mut();
            tab.is_running = true;
            tab.last_error = None;
            tab.active_cancel = Some(combined_cancel);
            tab.running_query = Some(RunningQueryInfo {
                sql: format!("(Page {}) {}", target_page + 1, stmt_res.source_sql),
                connection_name: conn_name,
                engine,
                started_at: Instant::now(),
            });
        }
        self.bottom_tab = BottomTab::History;
        self.status_notice = Some(format!("Loading page {}...", target_page + 1));
        self.spawn_running_timer_ticker(tab_id, None, cx);
        cx.notify();

        let rx = runtime::spawn_db(async move {
            tokio::select! {
                biased;
                _ = &mut abort_rx => Err(opengrip_core::DbError::Cancelled),
                res = driver.execute_query(&wrapped_sql, page_size) => res,
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                let mut was_cancelled = false;
                if let Some(tab_idx) = ws.tab_idx_by_id(tab_id) {
                    let tab = &mut ws.tabs[tab_idx];
                    tab.is_running = false;
                    tab.running_query = None;
                    tab.active_cancel = None;
                    match outcome {
                        Ok(qres) => {
                            let has_next = qres.truncated;
                            let count = qres.rows.len();
                            let elapsed = qres.elapsed_ms;
                            if let Some(slot) = tab.results.iter_mut().find(|r| r.id == result_id) {
                                if let OutputContent::Query {
                                    ref mut result,
                                    ref mut page_index,
                                    ref mut has_next_page,
                                    ..
                                } = slot.content
                                {
                                    *result = qres;
                                    *page_index = target_page;
                                    *has_next_page = has_next;
                                }
                            }
                            if let Some(cs) = tab.changeset.as_mut() {
                                cs.clear();
                            }
                            tab.selected_cell = None;
                            tab.sync_active_result_to_table(cx);
                            ws.status_notice = Some(format!(
                                "Page {} · {count} rows · {elapsed} ms",
                                target_page + 1
                            ));
                        }
                        Err(opengrip_core::DbError::Cancelled) => {
                            was_cancelled = true;
                            ws.status_notice = Some("Query stopped by user".to_string());
                        }
                        Err(err) => {
                            tab.last_error = Some(err.to_string());
                            ws.status_notice = Some(format!("Page load failed: {err}"));
                        }
                    }
                }
                if !was_cancelled {
                    ws.bottom_tab = BottomTab::Output;
                    ws.pending_focus_results = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_query_for_tab(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        if let Some(idx) = self.tab_idx_by_id(tab_id) {
            if let Some(cancel) = self.tabs[idx].active_cancel.take() {
                cancel.cancel();
                self.status_notice = Some("Stopping query...".to_string());
                cx.notify();
            }
        }
    }

    fn cancel_active_query(&mut self, cx: &mut Context<Self>) {
        let active_id = self.active_tab().id;
        self.cancel_query_for_tab(active_id, cx);
    }

    fn preview_table(&mut self, table: &TableInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.preview_table_with_filter(table, None, window, cx);
    }

    /// Run `SELECT * FROM <table>` directly into a Result tab in the bottom Results pane
    /// without disturbing the user's current SQL console text.
    fn quick_select_table_into_result(&mut self, table: &TableInfo, cx: &mut Context<Self>) {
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

    fn preview_table_with_filter(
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
            let mut tab = QueryTab::new(
                title,
                TabKind::TableViewer,
                self.active_connection_id,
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

    fn switch_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };

        if entry.driver.is_some() {
            self.active_connection_id = id;
            if let Ok(mut guard) = self.shared_engine.write() {
                *guard = entry.config.engine();
            }
            self.ensure_active_tab_for_connection(id, window, cx);
            self.schemas.clear();
            self.active_schema = None;
            self.schema_dropdown_pos = None;
            self.databases.clear();
            self.active_database = None;
            self.database_dropdown_pos = None;
            self.expanded_tables.clear();
            self.selected_table = None;
            self.status_notice = Some(format!("Switched to {}", entry.config.name));
            self.refresh_schema(cx);
            self.reload_history(cx);
            cx.notify();
            return;
        }

        self.connect_existing_entry(id, window, cx);
    }

    fn reconnect_active_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconnect_connection(self.active_connection_id, window, cx);
    }

    fn reconnect_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == id) {
            entry.in_transaction = false;
            entry.uncommitted_changes = 0;
            if entry.is_demo {
                if let Ok(driver) = opengrip_drivers::connect_demo() {
                    entry.driver = Some(driver);
                    self.active_connection_id = id;
                    self.ensure_active_tab_for_connection(id, window, cx);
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

    fn disconnect_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(entry) = self.connections.iter_mut().find(|c| c.config.id == id) else {
            return;
        };
        let name = entry.config.name.clone();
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

        if self.active_connection_id == id {
            self.schemas.clear();
            self.active_schema = None;
            self.schema_dropdown_pos = None;
            self.databases.clear();
            self.is_loading_schema = false;
            self.is_switching_database = false;
            self.switching_database_name = None;
            self.active_database = None;
            self.database_dropdown_pos = None;
            if let Ok(mut guard) = self.shared_schemas.write() {
                guard.clear();
            }
            self.expanded_tables.clear();
            self.selected_table = None;
        }

        self.status_notice = Some(format!("Disconnected from {name}"));
        cx.notify();
    }

    fn ensure_connection_hydrated(&mut self, id: Uuid) {
        if let Some(entry) = self
            .connections
            .iter_mut()
            .find(|c| c.config.id == id && !c.is_demo)
        {
            let _ = self.store.hydrate_connection_secrets(&mut entry.config);
        }
    }

    fn connect_existing_entry(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_connection_hydrated(id);
        let Some(entry) = self.connection_by_id(id).cloned() else {
            return;
        };
        let cfg = entry.config.clone();
        let name = cfg.name.clone();
        self.is_connecting = true;
        self.connecting_connection_id = Some(id);
        self.status_notice = Some(format!("Connecting to {name}..."));
        cx.notify();

        let rx = runtime::spawn_db(async move {
            let driver = opengrip_drivers::connect(&cfg).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(driver)
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_connecting = false;
                ws.connecting_connection_id = None;
                match outcome {
                    Ok(driver) => {
                        if let Some(slot) = ws.connections.iter_mut().find(|c| c.config.id == id) {
                            slot.driver = Some(driver);
                            slot.in_transaction = false;
                            slot.uncommitted_changes = 0;
                        }
                        ws.active_connection_id = id;
                        ws.ensure_active_tab_for_connection(id, window, cx);
                        ws.schemas.clear();
                        ws.expanded_tables.clear();
                        ws.selected_table = None;
                        ws.active_tab_mut().last_error = None;
                        ws.status_notice = Some(format!("Connected to {name}"));
                        ws.refresh_schema(cx);
                        ws.reload_history(cx);
                    }
                    Err(err) => {
                        let err_msg = format!("Connection failed: {err}");
                        ws.active_tab_mut().last_error =
                            Some(format!("Failed to connect to {name}: {err}"));
                        ws.status_notice = Some(format!("Connection failed ({name})"));
                        ws.open_edit_connection_modal(id, window, cx);
                        ws.connect_error = Some(err_msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_saved_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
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
        for tab in &mut self.tabs {
            if tab.connection_id == id {
                if let Some(cancel) = tab.active_cancel.take() {
                    cancel.cancel();
                }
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

    fn apply_structured_fields_to_inputs(
        &mut self,
        fields: &StructuredConnectionFields,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_host_input.update(cx, |inp, cx| {
            inp.set_value(fields.host.clone(), window, cx);
        });
        self.connect_port_input.update(cx, |inp, cx| {
            inp.set_value(fields.port.clone(), window, cx);
        });
        self.connect_db_input.update(cx, |inp, cx| {
            inp.set_value(fields.database.clone(), window, cx);
        });
        self.connect_user_input.update(cx, |inp, cx| {
            inp.set_value(fields.user.clone(), window, cx);
        });
        self.connect_password_input.update(cx, |inp, cx| {
            inp.set_value(fields.password.clone(), window, cx);
        });
    }

    fn sync_url_from_structured_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connect_syncing_fields {
            return;
        }
        let eng = self.connect_engine.to_engine_kind();
        if eng.is_file_based() {
            return;
        }
        let existing_url = self.connect_uri_input.read(cx).value().to_string();
        let use_https = existing_url.trim().starts_with("https://");
        let fields = StructuredConnectionFields {
            host: self.connect_host_input.read(cx).value().to_string(),
            port: self.connect_port_input.read(cx).value().to_string(),
            database: self.connect_db_input.read(cx).value().to_string(),
            user: self.connect_user_input.read(cx).value().to_string(),
            password: self.connect_password_input.read(cx).value().to_string(),
            use_https,
        };
        let new_url = if self.connect_url_show_secret {
            fields.to_url(eng)
        } else {
            fields.to_redacted_url(eng)
        };
        self.connect_syncing_fields = true;
        self.connect_uri_input.update(cx, |inp, cx| {
            inp.set_value(new_url, window, cx);
        });
        self.connect_syncing_fields = false;
    }

    fn sync_structured_fields_from_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connect_syncing_fields {
            return;
        }
        let eng = self.connect_engine.to_engine_kind();
        if eng.is_file_based() {
            return;
        }
        let url = self.connect_uri_input.read(cx).value().to_string();
        if let Some(mut fields) = StructuredConnectionFields::from_url(eng, &url) {
            let extracted_secret = !fields.password.is_empty();
            if !extracted_secret {
                // Keep the password from the masked Password input when editing a redacted URL.
                fields.password = self.connect_password_input.read(cx).value().to_string();
            }
            self.connect_syncing_fields = true;
            self.apply_structured_fields_to_inputs(&fields, window, cx);
            if extracted_secret && !self.connect_url_show_secret {
                let redacted = fields.to_redacted_url(eng);
                self.connect_uri_input.update(cx, |inp, cx| {
                    inp.set_value(redacted, window, cx);
                });
            }
            self.connect_syncing_fields = false;
        }
    }

    fn switch_connect_engine(
        &mut self,
        engine: ConnectFormEngine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.connect_engine = engine;
        self.connect_error = None;
        self.connect_syncing_fields = true;
        let kind = engine.to_engine_kind();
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
        self.connect_syncing_fields = false;
        cx.notify();
    }

    fn browse_local_db_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn open_analytics_file_with_duckdb(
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

    fn open_external_path(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();

        if ext == "sql" {
            self.open_script_tab(path.to_path_buf(), window, cx);
            return;
        }

        if matches!(ext.as_str(), "sqlite" | "sqlite3" | "db" | "db3") {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "SQLite DB".to_string());
            let cfg = ConnectionConfig::sqlite_file(name, path.to_path_buf());
            self.connect_and_add(cfg, true, window, cx);
            return;
        }

        if matches!(ext.as_str(), "duckdb" | "ddb") {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "DuckDB".to_string());
            let cfg = ConnectionConfig::duckdb_file(name, path.to_path_buf());
            self.connect_and_add(cfg, true, window, cx);
            return;
        }

        if ext == "parquet" {
            self.open_analytics_file_with_duckdb(path, "read_parquet", window, cx);
            return;
        }
        if matches!(ext.as_str(), "csv" | "tsv") {
            self.open_analytics_file_with_duckdb(path, "read_csv_auto", window, cx);
            return;
        }
        if matches!(ext.as_str(), "json" | "jsonl" | "ndjson") {
            self.open_analytics_file_with_duckdb(path, "read_json_auto", window, cx);
        }
    }

    fn handle_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(first) = paths.paths().first() {
            self.open_external_path(first, window, cx);
        }
    }

    fn open_new_connection_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.editing_connection_id = None;
        self.connect_error = None;
        self.connect_test_result = None;
        self.is_testing_connection = false;
        self.connect_read_only = false;
        self.connect_save = true;
        self.connect_env = EnvironmentTag::Development;
        self.connect_ssl = SslMode::Prefer;
        self.connect_use_ssh = false;
        self.connect_ssh_use_agent = false;
        self.connect_url_show_secret = false;
        self.connect_password_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
        });
        self.connect_folder_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.connect_ssh_host_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
        });
        self.switch_connect_engine(ConnectFormEngine::Postgres, window, cx);
        self.connect_engine_dropdown_open = false;
        self.show_connect_modal = true;
        cx.notify();
    }

    fn copy_connection_template(&mut self, id: Uuid, cx: &mut Context<Self>) {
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
            "Copied '{name}' (password excluded) — press ⌘V in Database Explorer to paste"
        ));
        cx.notify();
    }

    fn paste_connection_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let template = self.copied_connection_template.clone().or_else(|| {
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .and_then(|txt| serde_json::from_str::<ConnectionConfig>(&txt).ok())
        });
        let Some(cfg) = template else {
            self.status_notice =
                Some("No copied connection in clipboard (select a connection and press ⌘C)".into());
            cx.notify();
            return;
        };
        self.open_new_connection_from_template(cfg, true, window, cx);
    }

    fn open_new_connection_from_template(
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
        let ssl_mode = match &cfg.target {
            ConnectionTarget::Postgres { ssl_mode, .. }
            | ConnectionTarget::MySql { ssl_mode, .. } => *ssl_mode,
            _ => SslMode::Prefer,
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
        self.connect_folder_input.update(cx, |inp, cx| {
            inp.set_value(folder_str, window, cx);
        });
        self.apply_structured_fields_to_inputs(&structured, window, cx);
        self.connect_uri_input.update(cx, |inp, cx| {
            inp.set_value(uri_str, window, cx);
        });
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
                    self.connect_ssh_use_agent = true;
                }
                SshAuth::KeyFile { path, .. } => {
                    self.connect_ssh_use_agent = false;
                    self.connect_ssh_key_input.update(cx, |inp, cx| {
                        inp.set_value(path.display().to_string(), window, cx);
                    });
                }
                SshAuth::Password(_) => {
                    self.connect_ssh_use_agent = false;
                }
            }
        } else {
            self.connect_use_ssh = false;
            self.connect_ssh_use_agent = false;
            self.connect_ssh_host_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }

        self.show_connect_modal = true;
        self.connect_name_input
            .update(cx, |inp, cx| inp.focus(window, cx));
        self.status_notice = Some(
            "Pre-filled New Connection from copied template (password intentionally blank)".into(),
        );
        cx.notify();
    }

    fn open_edit_connection_modal(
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
        let ssl_mode = match &cfg.target {
            ConnectionTarget::Postgres { ssl_mode, .. }
            | ConnectionTarget::MySql { ssl_mode, .. } => *ssl_mode,
            _ => SslMode::Prefer,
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
        self.connect_error = None;
        self.connect_test_result = None;
        self.is_testing_connection = false;
        self.connect_url_show_secret = false;

        let structured = StructuredConnectionFields::from_config(&cfg);
        self.connect_syncing_fields = true;
        self.connect_password_input.update(cx, |inp, cx| {
            inp.set_masked(true, window, cx);
        });
        self.connect_name_input.update(cx, |inp, cx| {
            inp.set_value(cfg.name.clone(), window, cx);
        });
        self.connect_folder_input.update(cx, |inp, cx| {
            inp.set_value(folder_str, window, cx);
        });
        self.apply_structured_fields_to_inputs(&structured, window, cx);
        self.connect_uri_input.update(cx, |inp, cx| {
            inp.set_value(uri_str, window, cx);
        });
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
                    self.connect_ssh_use_agent = true;
                }
                SshAuth::KeyFile { path, .. } => {
                    self.connect_ssh_use_agent = false;
                    self.connect_ssh_key_input.update(cx, |inp, cx| {
                        inp.set_value(path.display().to_string(), window, cx);
                    });
                }
                SshAuth::Password(_) => {
                    self.connect_ssh_use_agent = false;
                }
            }
        } else {
            self.connect_use_ssh = false;
            self.connect_ssh_use_agent = false;
            self.connect_ssh_host_input.update(cx, |inp, cx| {
                inp.set_value("", window, cx);
            });
        }

        self.connect_engine_dropdown_open = false;
        self.show_connect_modal = true;
        cx.notify();
    }

    fn build_connection_config_from_form(&self, cx: &App) -> Result<ConnectionConfig, String> {
        let name = self.connect_name_input.read(cx).value().trim().to_string();
        let folder = self
            .connect_folder_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let target_str = self.connect_uri_input.read(cx).value().trim().to_string();

        if target_str.is_empty() && self.connect_engine != ConnectFormEngine::DuckDb {
            return Err("Please enter a connection URI or database file path.".into());
        }

        let display_name = if name.is_empty() {
            self.connect_engine.label().to_string()
        } else {
            name
        };

        let mut cfg = match self.connect_engine {
            ConnectFormEngine::Postgres => {
                let mut c = ConnectionConfig::from_postgres_uri(display_name, &target_str)?;
                if let ConnectionTarget::Postgres {
                    ref mut ssl_mode, ..
                } = c.target
                {
                    *ssl_mode = self.connect_ssl;
                }
                c
            }
            ConnectFormEngine::MySql => {
                let mut c = ConnectionConfig::from_mysql_uri(display_name, &target_str)?;
                if let ConnectionTarget::MySql {
                    ref mut ssl_mode, ..
                } = c.target
                {
                    *ssl_mode = self.connect_ssl;
                }
                c
            }
            ConnectFormEngine::Oracle => {
                ConnectionConfig::from_oracle_uri(display_name, &target_str)?
            }
            ConnectFormEngine::ClickHouse => {
                ConnectionConfig::from_clickhouse_url(display_name, &target_str)?
            }
            ConnectFormEngine::LibSql => {
                ConnectionConfig::from_libsql_url(display_name, &target_str)?
            }
            ConnectFormEngine::MsSql => {
                ConnectionConfig::from_mssql_uri(display_name, &target_str)?
            }
            ConnectFormEngine::Snowflake => {
                ConnectionConfig::from_snowflake_url(display_name, &target_str)?
            }
            ConnectFormEngine::BigQuery => {
                ConnectionConfig::from_bigquery_url(display_name, &target_str)?
            }
            ConnectFormEngine::Redis => {
                ConnectionConfig::from_redis_uri(display_name, &target_str)?
            }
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

        if !self.connect_engine.to_engine_kind().is_file_based() {
            let form_password = self.connect_password_input.read(cx).value().to_string();
            cfg.set_db_password(form_password);
        }

        if let Some(existing_id) = self.editing_connection_id {
            cfg.id = existing_id;
        }
        cfg.read_only = self.connect_read_only;
        cfg.environment = self.connect_env;
        cfg.folder = (!folder.is_empty()).then_some(folder);

        let supports_ssh = matches!(
            self.connect_engine,
            ConnectFormEngine::Postgres | ConnectFormEngine::MySql | ConnectFormEngine::Oracle
        );
        if supports_ssh && self.connect_use_ssh {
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
                return Err("SSH tunnel requires host and username.".into());
            }

            let (ssh_host, ssh_port) = match ssh_host_raw.rsplit_once(':') {
                Some((h, p)) => match p.parse::<u16>() {
                    Ok(port) => (h.to_string(), port),
                    Err(_) => return Err(format!("Invalid SSH port: {p}")),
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
                    return Err("Provide an SSH key path or enable ssh-agent.".into());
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

        Ok(cfg)
    }

    fn test_connection_from_form(&mut self, cx: &mut Context<Self>) {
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

        self.is_testing_connection = true;
        self.connect_error = None;
        self.connect_test_result = None;
        cx.notify();

        let engine_name = cfg.engine().display_name();
        let subtitle = cfg.subtitle();
        let rx = runtime::spawn_db(async move {
            let started = std::time::Instant::now();
            let driver = opengrip_drivers::connect(&cfg).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(started.elapsed().as_millis())
        });

        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                ws.is_testing_connection = false;
                match outcome {
                    Ok(ms) => {
                        ws.connect_test_result = Some(Ok(format!(
                            "Succeeded in {ms} ms · {engine_name} ({subtitle})"
                        )));
                    }
                    Err(err) => {
                        ws.connect_test_result = Some(Err(format!("Test failed: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn connect_and_add(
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
        cx.notify();

        let cfg_clone = cfg.clone();
        let rx = runtime::spawn_db(async move {
            let driver = opengrip_drivers::connect(&cfg_clone).await?;
            driver.test_connection().await?;
            Ok::<_, opengrip_core::DbError>(driver)
        });

        cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.is_connecting = false;
                match outcome {
                    Ok(driver) => {
                        if persist {
                            if let Err(err) = ws.store.save_connection(&cfg) {
                                tracing::warn!("Failed to persist connection: {err}");
                            }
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
                            true
                        } else {
                            ws.connections.push(ConnectionEntry {
                                config: cfg,
                                driver: Some(driver),
                                is_demo: false,
                                auto_commit: true,
                                in_transaction: false,
                                uncommitted_changes: 0,
                            });
                            false
                        };
                        ws.show_connect_modal = false;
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
                        ws.connect_error = Some(err.to_string());
                        ws.status_notice = Some("Connection failed".to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_max_rows(&mut self, max_rows: usize, cx: &mut Context<Self>) {
        self.max_rows = max_rows;
        let _ = self
            .store
            .set_setting(MAX_ROWS_SETTING_KEY, &max_rows.to_string());
        self.status_notice = Some(format!("Default query row limit set to {max_rows}"));
        cx.notify();
    }

    fn active_export_table_meta(&self) -> (String, String) {
        self.active_tab()
            .table_info
            .as_ref()
            .map(|t| (t.schema.clone(), t.name.clone()))
            .unwrap_or_else(|| (String::new(), "results".to_string()))
    }

    fn build_export_options(
        &self,
        format: DataExtractorFormat,
        include_headers: bool,
        delimiter: CsvDelimiter,
        max_rows: Option<usize>,
    ) -> ExportOptions {
        let (schema, table) = self.active_export_table_meta();
        ExportOptions {
            format,
            include_headers,
            delimiter,
            schema,
            table,
            engine: self.active_engine(),
            max_rows,
        }
    }

    fn copy_selection_formatted(&mut self, cx: &mut Context<Self>) {
        let opts = self.build_export_options(
            self.copy_format,
            self.copy_include_headers,
            CsvDelimiter::Comma,
            None,
        );
        let (payload, desc) = {
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            let res = del.current_result();
            if res.rows.is_empty() || res.columns.is_empty() {
                return;
            }
            let sel = del.selection();
            if !sel.is_empty() {
                let text = res.extract_formatted(Some(sel), &opts);
                let label = sel
                    .summary()
                    .map(|s| format!("{s} cell(s)"))
                    .unwrap_or_else(|| "selection".to_string());
                (text, label)
            } else {
                let text = res.extract_formatted(None, &opts);
                (text, format!("{} row(s)", res.rows.len()))
            }
        };
        if payload.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(payload));
        self.status_notice = Some(format!("Copied {desc} as {}", self.copy_format.label()));
        cx.notify();
    }

    fn select_all_grid_cells(&mut self, cx: &mut Context<Self>) {
        self.active_tab().table_state.update(cx, |table, cx| {
            table.delegate_mut().select_all();
            cx.notify();
        });
        cx.notify();
    }

    fn clear_grid_selection(&mut self, cx: &mut Context<Self>) {
        self.active_tab().table_state.update(cx, |table, cx| {
            table.delegate_mut().clear_selection();
            cx.notify();
        });
        cx.notify();
    }

    fn set_copy_format(&mut self, fmt: DataExtractorFormat, cx: &mut Context<Self>) {
        self.copy_format = fmt;
        self.copy_format_menu_pos = None;
        let _ = self.store.set_setting(COPY_FORMAT_SETTING_KEY, fmt.id());
        self.status_notice = Some(format!("Copy format set to {}", fmt.label()));
        cx.notify();
    }

    fn open_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (has_rows, has_multi_sel) = {
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            (
                !del.current_result().rows.is_empty(),
                del.selection().cell_count() > 1,
            )
        };
        if !has_rows {
            self.status_notice = Some("No query results available to download".into());
            cx.notify();
            return;
        }
        self.close_all_modals();
        self.export_format = self.copy_format;
        self.export_include_headers = self.copy_include_headers;
        self.export_selected_only = has_multi_sel;
        self.export_all_no_limit = false;
        self.export_is_fetching_all = false;
        self.show_export_modal = true;
        self.refresh_export_preview(window, cx);
        cx.notify();
    }

    fn open_export_modal_all_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.export_format = self.copy_format;
        self.export_include_headers = self.copy_include_headers;
        self.export_selected_only = false;
        self.export_all_no_limit = true;
        self.export_is_fetching_all = false;
        self.show_export_modal = true;
        self.refresh_export_preview(window, cx);
        cx.notify();
    }

    fn export_table_from_explorer(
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

    fn active_unlimited_export_sql(&self, cx: &App) -> Option<String> {
        let tab = self.active_tab();
        if tab.kind == TabKind::TableViewer {
            if let Some(ref tbl) = tab.table_info {
                let engine = self.active_engine();
                let mut sql = format!(
                    "SELECT * FROM {}",
                    qualified_table(&tbl.schema, &tbl.name, engine)
                );
                let where_clause = tab.filter_where_input.read(cx).value().trim().to_string();
                if !where_clause.is_empty() {
                    sql.push_str(&format!(" WHERE {where_clause}"));
                }
                let order_clause = tab.filter_order_input.read(cx).value().trim().to_string();
                if !order_clause.is_empty() {
                    sql.push_str(&format!(" ORDER BY {order_clause}"));
                }
                return Some(sql);
            }
        }
        tab.active_statement_result()
            .map(|r| r.source_sql.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn format_query_result_for_export(
        res: &opengrip_core::QueryResult,
        use_custom: bool,
        tpl: &(String, String, String),
        opts: &ExportOptions,
    ) -> String {
        if use_custom {
            res.render_custom_template(None, &tpl.0, &tpl.1, &tpl.2, None)
        } else {
            res.extract_formatted(None, opts)
        }
    }

    fn refresh_export_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preview = if self.export_use_custom_template {
            let hdr = self.export_tpl_header.read(cx).value().to_string();
            let row = self.export_tpl_row.read(cx).value().to_string();
            let ftr = self.export_tpl_footer.read(cx).value().to_string();
            let _ = self.store.set_setting(CUSTOM_TPL_HEADER_KEY, &hdr);
            let _ = self.store.set_setting(CUSTOM_TPL_ROW_KEY, &row);
            let _ = self.store.set_setting(CUSTOM_TPL_FOOTER_KEY, &ftr);
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            let sel = if self.export_selected_only && !del.selection().is_empty() {
                Some(del.selection())
            } else {
                None
            };
            del.current_result()
                .render_custom_template(sel, &hdr, &row, &ftr, Some(25))
        } else {
            let opts = self.build_export_options(
                self.export_format,
                self.export_include_headers,
                self.export_delimiter,
                Some(25),
            );
            let table = self.active_tab().table_state.read(cx);
            let del = table.delegate();
            let sel = if self.export_selected_only && !del.selection().is_empty() {
                Some(del.selection())
            } else {
                None
            };
            del.current_result().extract_formatted(sel, &opts)
        };
        let lang = if self.export_use_custom_template {
            "text"
        } else {
            self.export_format.preview_language()
        };
        self.export_preview_editor.update(cx, |ed, cx| {
            ed.set_highlighter(lang, cx);
            ed.set_value(preview, window, cx);
        });
    }

    fn build_full_export_payload(&self, cx: &App) -> (String, usize) {
        let table = self.active_tab().table_state.read(cx);
        let del = table.delegate();
        let res = del.current_result();
        let sel = if self.export_selected_only && !del.selection().is_empty() {
            Some(del.selection())
        } else {
            None
        };
        let row_count = match sel {
            Some(s) => s.sorted_rows_and_cols().0.len(),
            None => res.rows.len(),
        };
        if self.export_use_custom_template {
            let hdr = self.export_tpl_header.read(cx).value().to_string();
            let row = self.export_tpl_row.read(cx).value().to_string();
            let ftr = self.export_tpl_footer.read(cx).value().to_string();
            return (
                res.render_custom_template(sel, &hdr, &row, &ftr, None),
                row_count,
            );
        }
        let opts = self.build_export_options(
            self.export_format,
            self.export_include_headers,
            self.export_delimiter,
            None,
        );
        (res.extract_formatted(sel, &opts), row_count)
    }

    fn copy_from_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_is_fetching_all {
            return;
        }
        if self.export_all_no_limit {
            let Some(sql) = self.active_unlimited_export_sql(cx) else {
                self.status_notice = Some("No query available to fetch all rows".into());
                cx.notify();
                return;
            };
            let Some(driver) = self.active_driver() else {
                self.status_notice =
                    Some("Connect to the database first to export all rows".into());
                cx.notify();
                return;
            };
            let use_custom = self.export_use_custom_template;
            let tpl = (
                self.export_tpl_header.read(cx).value().to_string(),
                self.export_tpl_row.read(cx).value().to_string(),
                self.export_tpl_footer.read(cx).value().to_string(),
            );
            let opts = self.build_export_options(
                self.export_format,
                self.export_include_headers,
                self.export_delimiter,
                None,
            );
            let fmt_label = self.export_format.label();
            self.export_is_fetching_all = true;
            self.status_notice =
                Some("Fetching all rows (no limit) for clipboard export...".into());
            cx.notify();

            let rx = runtime::spawn_db(async move {
                let res = driver.execute_query(&sql, usize::MAX).await?;
                let row_count = res.rows.len();
                let payload = OpenGripWorkspace::format_query_result_for_export(
                    &res, use_custom, &tpl, &opts,
                );
                Ok::<_, opengrip_core::DbError>((payload, row_count))
            });

            cx.spawn_in(window, async move |this, cx| {
                let Ok(outcome) = rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.export_is_fetching_all = false;
                    match outcome {
                        Ok((payload, row_count)) => {
                            if !payload.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(payload));
                            }
                            ws.show_export_modal = false;
                            ws.status_notice = Some(format!(
                                "Copied all {row_count} row(s) (no limit) as {fmt_label}"
                            ));
                        }
                        Err(err) => {
                            ws.status_notice = Some(format!("Unlimited export failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let (payload, row_count) = self.build_full_export_payload(cx);
        if payload.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(payload));
        self.show_export_modal = false;
        self.status_notice = Some(format!(
            "Copied {row_count} row(s) as {}",
            self.export_format.label()
        ));
        cx.notify();
    }

    fn save_from_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.export_is_fetching_all {
            return;
        }
        let (_, table_name) = self.active_export_table_meta();
        let ext = self.export_format.extension();
        let fmt_label = self.export_format.label();
        let suggested = format!("{table_name}.{ext}");
        let dir = self.scripts_dir.clone();

        if self.export_all_no_limit {
            let Some(sql) = self.active_unlimited_export_sql(cx) else {
                self.status_notice = Some("No query available to fetch all rows".into());
                cx.notify();
                return;
            };
            let Some(driver) = self.active_driver() else {
                self.status_notice =
                    Some("Connect to the database first to export all rows".into());
                cx.notify();
                return;
            };
            let use_custom = self.export_use_custom_template;
            let tpl = (
                self.export_tpl_header.read(cx).value().to_string(),
                self.export_tpl_row.read(cx).value().to_string(),
                self.export_tpl_footer.read(cx).value().to_string(),
            );
            let opts = self.build_export_options(
                self.export_format,
                self.export_include_headers,
                self.export_delimiter,
                None,
            );
            let path_rx = cx.prompt_for_new_path(&dir, Some(&suggested));

            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(Some(path))) = path_rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.export_is_fetching_all = true;
                    ws.status_notice =
                        Some("Fetching all rows (no limit) and writing file...".into());
                    cx.notify();
                });

                let db_rx = runtime::spawn_db(async move {
                    let res = driver.execute_query(&sql, usize::MAX).await?;
                    let row_count = res.rows.len();
                    let payload = OpenGripWorkspace::format_query_result_for_export(
                        &res, use_custom, &tpl, &opts,
                    );
                    Ok::<_, opengrip_core::DbError>((payload, row_count))
                });

                let Ok(outcome) = db_rx.await else {
                    return;
                };
                let _ = this.update(cx, |ws, cx| {
                    ws.export_is_fetching_all = false;
                    match outcome {
                        Ok((payload, row_count)) => match std::fs::write(&path, payload) {
                            Ok(()) => {
                                ws.show_export_modal = false;
                                ws.status_notice = Some(format!(
                                    "Saved all {row_count} row(s) (no limit) as {fmt_label} to {}",
                                    path.display()
                                ));
                            }
                            Err(err) => {
                                ws.status_notice = Some(format!("Export write failed: {err}"));
                            }
                        },
                        Err(err) => {
                            ws.status_notice = Some(format!("Unlimited export failed: {err}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let (payload, row_count) = self.build_full_export_payload(cx);
        if payload.is_empty() {
            return;
        }
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, payload);
            let _ = this.update(cx, |ws, cx| {
                match write_res {
                    Ok(()) => {
                        ws.show_export_modal = false;
                        ws.status_notice = Some(format!(
                            "Saved {row_count} row(s) as {fmt_label} to {}",
                            path.display()
                        ));
                    }
                    Err(err) => {
                        ws.status_notice = Some(format!("Export failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_theme_preset(
        &mut self,
        preset: ThemePreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_preset = preset;
        self.active_custom_theme_id = None;
        preset.apply(Some(window), cx);
        Theme::global_mut(cx).mono_font_size = px(self.editor_font_size);
        let _ = self.store.set_setting(THEME_SETTING_KEY, preset.id());
        self.status_notice = Some(format!("Theme switched to {}", preset.label()));
        cx.notify();
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.theme_preset.next();
        self.apply_theme_preset(next, window, cx);
    }

    fn env_colors(&self, env: EnvironmentTag, cx: &App) -> (Hsla, Hsla) {
        match env {
            EnvironmentTag::Production => (cx.theme().danger, cx.theme().danger_foreground),
            EnvironmentTag::Staging => (cx.theme().warning, cx.theme().background),
            EnvironmentTag::Development => (cx.theme().info, cx.theme().background),
            EnvironmentTag::Local => (cx.theme().muted, cx.theme().muted_foreground),
        }
    }

    fn render_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_entry();
        let active_name = active
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let env_tag = active
            .map(|e| e.config.environment)
            .unwrap_or(EnvironmentTag::Local);
        let is_read_only = active.is_some_and(|e| e.config.read_only);
        let has_ssh = active.is_some_and(|e| e.config.ssh_tunnel.is_some());
        let (env_bg, env_fg) = self.env_colors(env_tag, cx);
        let is_fullscreen = window.is_fullscreen();

        h_flex()
            .id("macos-header-bar")
            .w_full()
            .h(px(38.))
            .pl(if is_fullscreen { px(10.) } else { px(76.) })
            .pr_2p5()
            .gap_2()
            .items_center()
            .bg(cx.theme().title_bar)
            .border_b_1()
            .border_color(cx.theme().border)
            .window_control_area(WindowControlArea::Drag)
            .on_click(cx.listener(|_ws, ev: &ClickEvent, window, _cx| {
                if ev.click_count() >= 2 {
                    window.zoom_window();
                }
            }))
            .child(
                h_flex()
                    .id("header-left-cluster")
                    .gap_1p5()
                    .items_center()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .id("header-conn-pill")
                            .h(px(26.))
                            .px_2()
                            .gap_1p5()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(|ws, _, window, cx| ws.open_palette(window, cx)))
                            .when_some(active.map(|e| e.config.engine()), |row, eng| {
                                row.child(render_engine_icon(eng, 14.))
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(active_name),
                            )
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
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("▾"),
                            ),
                    )
                    .when(has_ssh, |this| {
                        this.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_size(px(10.))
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
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().background)
                                .child("READ-ONLY"),
                        )
                    })
                    .when(self.is_connecting || self.is_switching_database, |this| {
                        let loader_text = if self.is_switching_database {
                            "Switching database...".to_string()
                        } else if let Some(cid) = self.connecting_connection_id {
                            let cname = self
                                .connection_by_id(cid)
                                .map(|c| c.config.name.as_str())
                                .unwrap_or("server");
                            format!("Connecting to {cname}...")
                        } else {
                            "Connecting...".to_string()
                        };
                        this.child(jb_loader_pill("header-conn-loader", loader_text, cx))
                    }),
            )
            .child(div().flex_1().h_full())
            .child(
                h_flex()
                    .id("header-right-cluster")
                    .gap_1()
                    .items_center()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        jb_icon_btn(
                            "er-diagram-btn",
                            UiIcon::ErDiagram,
                            14.,
                            false,
                            None,
                            "ER Diagram",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.close_all_modals();
                            ws.show_er_modal = true;
                            cx.notify();
                        })),
                    )
                    .child(
                        jb_icon_btn(
                            "schema-diff-btn",
                            UiIcon::Diff,
                            14.,
                            false,
                            None,
                            "Schema Diff",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| ws.open_schema_diff_modal(cx))),
                    )
                    .child(
                        jb_icon_btn(
                            "data-compare-btn",
                            UiIcon::Transfer,
                            14.,
                            false,
                            None,
                            "Data Compare",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| ws.open_data_compare_modal(cx))),
                    )
                    .child(
                        jb_icon_btn(
                            "layout-toggle-btn",
                            if self.results_on_right {
                                UiIcon::DockRight
                            } else {
                                UiIcon::DockBottom
                            },
                            14.,
                            false,
                            None,
                            if self.results_on_right {
                                "Dock Results Bottom"
                            } else {
                                "Dock Results Right"
                            },
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| ws.toggle_results_layout(cx))),
                    )
                    .child(jb_hairline_v(cx))
                    .child(
                        h_flex()
                            .id("palette-btn")
                            .h(px(24.))
                            .px_2()
                            .gap_1p5()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .tooltip(|_, cx| JbTooltip::build("Search Everywhere", Some("⌘K"), cx))
                            .on_click(cx.listener(|ws, _, window, cx| ws.open_palette(window, cx)))
                            .child(render_ui_icon(
                                UiIcon::Search,
                                12.,
                                cx.theme().muted_foreground,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Search ⌘K"),
                            ),
                    ),
            )
    }

    /// 40px JetBrains New UI vertical Tool Window Rail on the far-left edge.
    fn render_tool_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let db_active = self.show_sidebar && self.left_tool_window == LeftToolWindow::Database;
        let files_active = self.show_sidebar && self.left_tool_window == LeftToolWindow::Files;
        let history_active = self.bottom_tab == BottomTab::History;
        let sessions_active = self.show_sessions_modal;

        v_flex()
            .w(px(40.))
            .h_full()
            .py_2()
            .items_center()
            .justify_between()
            .bg(tokens.rail_bg)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .flex_shrink_0()
            .child(
                v_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        jb_rail_btn(
                            "rail-db",
                            UiIcon::DatabaseExplorer,
                            db_active,
                            "Database Explorer",
                            Some("⌘B"),
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.show_sidebar && ws.left_tool_window == LeftToolWindow::Database {
                                ws.show_sidebar = false;
                            } else {
                                ws.show_sidebar = true;
                                ws.left_tool_window = LeftToolWindow::Database;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        jb_rail_btn(
                            "rail-files",
                            UiIcon::Files,
                            files_active,
                            "Files (.sql Scripts)",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.show_sidebar && ws.left_tool_window == LeftToolWindow::Files {
                                ws.show_sidebar = false;
                            } else {
                                ws.show_sidebar = true;
                                ws.left_tool_window = LeftToolWindow::Files;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        jb_rail_btn(
                            "rail-history",
                            UiIcon::History,
                            history_active,
                            "Query History",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.bottom_tab == BottomTab::History {
                                ws.bottom_tab = BottomTab::Output;
                                cx.notify();
                            } else {
                                ws.bottom_tab = BottomTab::History;
                                ws.reload_history(cx);
                            }
                        })),
                    )
                    .child(
                        jb_rail_btn(
                            "rail-sessions",
                            UiIcon::Services,
                            sessions_active,
                            "Live Server Sessions",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.open_sessions_modal(cx);
                        })),
                    ),
            )
    }

    /// 40px JetBrains New UI vertical Tool Window Rail on the far-right edge (AI Assistant).
    fn render_right_tool_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        v_flex()
            .w(px(40.))
            .h_full()
            .py_2()
            .items_center()
            .justify_between()
            .bg(tokens.rail_bg)
            .border_l_1()
            .border_color(cx.theme().sidebar_border)
            .flex_shrink_0()
            .child(
                v_flex().gap_1p5().items_center().child(
                    jb_rail_btn(
                        "rail-ai-right",
                        UiIcon::AiSpark,
                        self.show_ai_sidebar,
                        "AI SQL Assistant",
                        None,
                        cx,
                    )
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.show_ai_sidebar = !ws.show_ai_sidebar;
                        ws.ai_error = None;
                        if ws.show_ai_sidebar {
                            if ws.ai_provider == AiProvider::Ollama {
                                ws.refresh_ollama_models(cx);
                            }
                            ws.ai_prompt_input.update(cx, |i, cx| i.focus(window, cx));
                        }
                        cx.notify();
                    })),
                ),
            )
    }

    fn render_connect_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
        let db_field_label = self.connect_engine.to_engine_kind().database_field_label();
        let uri_label = match self.connect_engine {
            ConnectFormEngine::Postgres => "URL (live-synced — supports ?sslmode=...)",
            ConnectFormEngine::MySql => "URL (live-synced — mysql://user:pass@host:3306/db)",
            ConnectFormEngine::Oracle => "URL (live-synced — oracle://user:pass@host:1521/service)",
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

        let menu_solid_bg = if matches!(cx.theme().mode, gpui_kit::component::ThemeMode::Light) {
            rgb(0xffffff)
        } else {
            rgb(0x2b2d30)
        };
        let mut engine_menu = v_flex()
            .id("connect-engine-menu")
            .absolute()
            .top(px(34.))
            .left_0()
            .w(px(230.))
            .py_1()
            .rounded_md()
            .bg(menu_solid_bg)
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
                    .w_full()
                    .p_4()
                    .gap_3()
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
                            .child(
                                v_flex()
                                    .w(px(190.))
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Folder (Optional)"),
                                    )
                                    .child(Input::new(&self.connect_folder_input).small()),
                            ),
                    )
                    .when(!is_file_engine, |this| {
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
                        )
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
                                            Button::new("toggle-ssh-agent")
                                                .small()
                                                .ghost()
                                                .label(if self.connect_ssh_use_agent {
                                                    "☑ ssh-agent"
                                                } else {
                                                    "☐ ssh-agent"
                                                })
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.connect_ssh_use_agent =
                                                        !ws.connect_ssh_use_agent;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .when(!self.connect_ssh_use_agent, |box_el| {
                                    box_el.child(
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
                                                            .child("SSH Private Key Path"),
                                                    )
                                                    .child(
                                                        Input::new(&self.connect_ssh_key_input)
                                                            .small(),
                                                    ),
                                            )
                                            .child(
                                                Button::new("browse-ssh-key")
                                                    .small()
                                                    .label("Browse Key...")
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.browse_ssh_key_file(window, cx);
                                                    })),
                                            ),
                                    )
                                }),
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
                    Button::new("test-connect-btn")
                        .secondary()
                        .small()
                        .label(if self.is_testing_connection {
                            "Testing..."
                        } else {
                            "Test Connection"
                        })
                        .on_click(cx.listener(|ws, _, _, cx| ws.test_connection_from_form(cx))),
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
                                    ws.show_connect_modal = false;
                                    ws.editing_connection_id = None;
                                    ws.connect_error = None;
                                    ws.connect_test_result = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("submit-connect")
                                .primary()
                                .small()
                                .label(if self.is_connecting {
                                    "Connecting..."
                                } else if is_editing {
                                    "Save & Connect"
                                } else {
                                    "Connect"
                                })
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.submit_new_connection(window, cx);
                                })),
                        ),
                ),
        );

        card
    }

    fn render_about_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let engines = [
            "PostgreSQL",
            "MySQL / MariaDB",
            "SQLite",
            "DuckDB",
            "ClickHouse",
            "Oracle",
            "LibSQL / Turso",
        ];

        let prism_badge = div()
            .w(px(72.))
            .h(px(72.))
            .rounded(px(16.))
            .p(px(9.))
            .bg(linear_gradient(
                135.,
                linear_color_stop(rgb(0x21D789), 0.0),
                linear_color_stop(rgb(0x7B5CFF), 1.0),
            ))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.25))
            .shadow_md()
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .size_full()
                    .rounded(px(10.))
                    .bg(rgb(0x16181F))
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.12))
                    .px(px(7.))
                    .py(px(6.))
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(21.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(rgb(0xFFFFFF))
                            .child("OG"),
                    )
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(linear_gradient(
                                90.,
                                linear_color_stop(rgb(0x21D789), 0.0),
                                linear_color_stop(rgb(0x3574F0), 1.0),
                            )),
                    ),
            );

        v_flex()
            .id("about-card")
            .size_full()
            .justify_between()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .px_6()
                    .pt_5()
                    .pb_4()
                    .gap_3()
                            .items_center()
                            .child(prism_badge)
                            .child(
                                v_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().foreground)
                                            .child("OpenGrip"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "Version {} · macOS Native SQL IDE",
                                                env!("CARGO_PKG_VERSION")
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_full()
                                    .bg(cx.theme().secondary)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().foreground)
                                    .child("100% Rust · GPUI (Metal) · Zero JVM"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .justify_center()
                                    .gap_1p5()
                                    .pt_1()
                                    .children(engines.into_iter().map(|eng| {
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(cx.theme().sidebar)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .text_size(px(10.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(eng)
                                    })),
                            )
                            .child(
                                div()
                                    .pt_1()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        "Double-click the title bar to fill screen (Zoom) · ⌃⌘F for Full Screen",
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .px_4()
                            .py_2p5()
                            .items_center()
                            .justify_between()
                            .bg(cx.theme().sidebar)
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("MIT License · Local-First · Keychain Protected"),
                            )
                            .child(
                                Button::new("about-close-btn")
                                    .xsmall()
                                    .primary()
                                    .label("Close")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.show_about_modal = false;
                                        cx.notify();
                                    })),
                            ),
                    )
    }

    fn render_settings_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let nav_tree = v_flex()
            .w(px(215.))
            .h_full()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .p_2()
            .justify_between()
            .child(
                v_flex()
                    .w_full()
                    .gap_0p5()
                    .child(
                        div()
                            .px_2p5()
                            .py_1()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("PREFERENCES"),
                    )
                    .children(SettingsCategory::ALL.iter().copied().map(|cat| {
                        let active = self.settings_category == cat;
                        h_flex()
                            .id(SharedString::from(format!("settings-nav-{cat:?}")))
                            .w_full()
                            .h(px(30.))
                            .px_2p5()
                            .gap_2()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if active {
                                cx.theme().primary
                            } else {
                                hsla(0., 0., 0., 0.)
                            })
                            .bg(if active {
                                cx.theme().sidebar_accent
                            } else {
                                hsla(0., 0., 0., 0.)
                            })
                            .hover(|s| {
                                if active {
                                    s
                                } else {
                                    s.bg(cx.theme().list_hover)
                                }
                            })
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.settings_category = cat;
                                ws.ollama_dropdown_open_settings = false;
                                if cat == SettingsCategory::AiAssistant
                                    && ws.ai_enabled
                                    && ws.ai_provider == AiProvider::Ollama
                                {
                                    ws.refresh_ollama_models(cx);
                                }
                                cx.notify();
                            }))
                            .child(render_ui_icon(
                                cat.icon(),
                                13.,
                                if active {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                },
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(cx.theme().foreground)
                                    .child(cat.label()),
                            )
                    })),
            );

        // Right pane content for the active JetBrains Settings category
        let mut detail_body = v_flex()
            .id("settings-detail-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .p_4()
            .gap_4()
            .overflow_y_scroll();

        match self.settings_category {
            SettingsCategory::Appearance => {
                let mut theme_list = v_flex().w_full().gap_1p5();
                for &preset in ThemePreset::ALL {
                    let is_active = self.theme_preset == preset;
                    let swatches = preset.preview_swatches();
                    theme_list = theme_list.child(
                        h_flex()
                            .id(SharedString::from(format!(
                                "settings-theme-{}",
                                preset.id()
                            )))
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if is_active {
                                cx.theme().primary
                            } else {
                                cx.theme().border
                            })
                            .bg(if is_active {
                                cx.theme().sidebar_accent
                            } else {
                                cx.theme().sidebar
                            })
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.apply_theme_preset(preset, window, cx);
                            }))
                            .child(
                                h_flex()
                                    .gap_2p5()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .p_1()
                                            .rounded_sm()
                                            .bg(cx.theme().background)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .children(swatches.into_iter().map(|hex| {
                                                div()
                                                    .w(px(12.))
                                                    .h(px(12.))
                                                    .rounded_full()
                                                    .bg(rgb(hex))
                                            })),
                                    )
                                    .child(
                                        v_flex()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().foreground)
                                                    .child(preset.label()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(preset.description()),
                                            ),
                                    ),
                            )
                            .when(is_active, |row| {
                                row.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().primary)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().primary_foreground)
                                        .child("Active"),
                                )
                            }),
                    );
                }

                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Color Theme"),
                            )
                            .child(theme_list),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Typography & Workspace Layout"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "SQL Editor Font ({:.0}px) · Results Grid Font ({:.0}px)",
                                                self.editor_font_size, self.grid_font_size
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                Button::new("ed-font-dec")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Ed −")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_editor_font_size(
                                                            ws.editor_font_size - 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("ed-font-inc")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Ed +")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_editor_font_size(
                                                            ws.editor_font_size + 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("grid-font-dec")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Grid −")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_grid_font_size(
                                                            ws.grid_font_size - 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("grid-font-inc")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Grid +")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_grid_font_size(
                                                            ws.grid_font_size + 1.0,
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Grid Row Density & Results Dock"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                Button::new("toggle-row-density")
                                                    .secondary()
                                                    .xsmall()
                                                    .label(if self.compact_rows {
                                                        "Density: Compact"
                                                    } else {
                                                        "Density: Comfortable"
                                                    })
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.toggle_compact_rows(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("settings-dock-bottom")
                                                    .xsmall()
                                                    .with_variant(if !self.results_on_right {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    })
                                                    .label("Dock Bottom")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        if ws.results_on_right {
                                                            ws.toggle_results_layout(cx);
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new("settings-dock-right")
                                                    .xsmall()
                                                    .with_variant(if self.results_on_right {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    })
                                                    .label("Dock Right")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        if !ws.results_on_right {
                                                            ws.toggle_results_layout(cx);
                                                        }
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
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
                                            .child(format!(
                                                "Custom External Themes ({})",
                                                self.custom_themes.len()
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                Button::new("export-theme-json")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Export Active JSON")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.export_active_theme_to_disk(cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("reload-custom-themes")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("↻ Reload")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.reload_custom_themes_from_disk(cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Drop *.json files in {}",
                                        custom_themes_dir().display()
                                    )),
                            )
                            .when(!self.custom_themes.is_empty(), |col| {
                                let mut row = h_flex().flex_wrap().gap_1p5();
                                for theme_def in self.custom_themes.clone() {
                                    let active = self.active_custom_theme_id.as_deref()
                                        == Some(theme_def.id.as_str());
                                    let tid = theme_def.id.clone();
                                    let tname = theme_def.name.clone();
                                    row = row.child(
                                        Button::new(SharedString::from(format!(
                                            "custom-theme-{tid}"
                                        )))
                                        .xsmall()
                                        .with_variant(if active {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Secondary
                                        })
                                        .label(tname)
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            ws.apply_custom_theme(theme_def.clone(), window, cx);
                                        })),
                                    );
                                }
                                col.child(row)
                            }),
                    );
            }
            SettingsCategory::EditorData => {
                let mut copy_fmt_pills = h_flex().flex_wrap().gap_1();
                for &fmt in DataExtractorFormat::ALL {
                    let is_active = self.copy_format == fmt;
                    copy_fmt_pills = copy_fmt_pills.child(
                        Button::new(SharedString::from(format!("settings-copy-fmt-{fmt:?}")))
                            .xsmall()
                            .with_variant(if is_active {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .label(fmt.short_label())
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.set_copy_format(fmt, cx);
                            })),
                    );
                }

                let shortcuts = [
                    ("⌘↵", "Run statement at caret / selection"),
                    ("⌘⇧↵", "Run full SQL script"),
                    ("⌘E", "Explain active query plan"),
                    ("⌘K", "Open Command Palette"),
                    ("⌘⇧F", "Find in Database objects"),
                    ("⌘B", "Toggle Database Explorer sidebar"),
                    ("⌘,", "Open Settings"),
                ];

                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Query Execution · Page Size"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Default rows fetched per page in Results grid"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(div().w(px(110.)).child(
                                                Input::new(&self.settings_max_rows_input).small(),
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("rows (default 500)"),
                                            ),
                                    ),
                            )
                            .when_some(self.settings_max_rows_error.clone(), |v, err| {
                                v.child(div().text_xs().text_color(cx.theme().danger).child(err))
                            }),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Data Extractor · Default Copy Format"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        "Format used by ⌘C when copying cells or rows from Results",
                                    ),
                            )
                            .child(copy_fmt_pills),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Keymap & Editor Mode"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Active keymap preset and modal editing"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                Button::new("keymap-macos")
                                                    .xsmall()
                                                    .with_variant(
                                                        if self.keymap_preset == "macos" {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        },
                                                    )
                                                    .label("macOS Native")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_keymap_preset("macos", cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("keymap-datagrip")
                                                    .xsmall()
                                                    .with_variant(
                                                        if self.keymap_preset == "datagrip" {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        },
                                                    )
                                                    .label("DataGrip")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.set_keymap_preset("datagrip", cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new("settings-vim-toggle")
                                                    .xsmall()
                                                    .with_variant(if self.vim_mode {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    })
                                                    .label(if self.vim_mode {
                                                        "Vim: ON"
                                                    } else {
                                                        "Vim: OFF"
                                                    })
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.toggle_vim_mode(cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .p_2p5()
                                    .gap_1()
                                    .rounded_md()
                                    .bg(cx.theme().sidebar)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .children(shortcuts.into_iter().map(|(keys, desc)| {
                                        h_flex()
                                            .w_full()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(desc),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(cx.theme().background)
                                                    .border_1()
                                                    .border_color(cx.theme().border)
                                                    .text_size(px(10.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().foreground)
                                                    .child(keys),
                                            )
                                    })),
                            ),
                    );
            }
            SettingsCategory::Security => {
                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Password Storage Backend"),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        Button::new("settings-vault-local")
                                            .xsmall()
                                            .with_variant(
                                                if self.store.password_storage_backend()
                                                    == PasswordStorageBackend::LocalVault
                                                {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Secondary
                                                },
                                            )
                                            .label("Local Encrypted Vault (No Prompts)")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                let _ = ws.store.set_password_storage_backend(
                                                    PasswordStorageBackend::LocalVault,
                                                );
                                                ws.status_notice = Some(
                                                    "Password storage: Local AES-256-GCM Vault (no Keychain prompts)"
                                                        .into(),
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("settings-vault-keychain")
                                            .xsmall()
                                            .with_variant(
                                                if self.store.password_storage_backend()
                                                    == PasswordStorageBackend::MacOsKeychain
                                                {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Secondary
                                                },
                                            )
                                            .label("macOS Keychain (Lazy)")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                let _ = ws.store.set_password_storage_backend(
                                                    PasswordStorageBackend::MacOsKeychain,
                                                );
                                                ws.status_notice = Some(
                                                    "Password storage: macOS Keychain (loaded lazily on connect)"
                                                        .into(),
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(cx.theme().sidebar)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if self.store.password_storage_backend()
                                        == PasswordStorageBackend::LocalVault
                                    {
                                        format!(
                                            "AES-256-GCM encrypted file (chmod 600): {}",
                                            self.store.vault_path().display()
                                        )
                                    } else {
                                        "Credentials are loaded lazily from macOS Keychain only when connecting or editing."
                                            .to_string()
                                    }),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Saved SQL Scripts Folder"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Default directory shown in the Files explorer and Save Script dialogs"),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex_1()
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_md()
                                            .bg(cx.theme().sidebar)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(self.scripts_dir.display().to_string()),
                                    )
                                    .child(
                                        Button::new("settings-choose-scripts-dir")
                                            .secondary()
                                            .small()
                                            .label("Choose Folder...")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.choose_scripts_folder(window, cx);
                                            })),
                                    ),
                            ),
                    );
            }
            SettingsCategory::AiAssistant => {
                if !self.ai_enabled {
                    detail_body = detail_body.child(
                        v_flex()
                            .w_full()
                            .p_5()
                            .gap_3()
                            .items_center()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(render_ui_icon(UiIcon::AiSpark, 22., cx.theme().primary))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("AI SQL Assistant is Disabled"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Strictly opt-in. Sends schema metadata only — never table rows. Zero telemetry."),
                            )
                            .child(
                                Button::new("settings-ai-enable-only-btn")
                                    .primary()
                                    .small()
                                    .label("Enable AI Assistant")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.ai_enabled = true;
                                        let _ = ws.store.set_setting(AI_ENABLED_KEY, "true");
                                        ws.ai_error = None;
                                        if ws.ai_provider == AiProvider::Ollama {
                                            ws.refresh_ollama_models(cx);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    );
                } else {
                    detail_body = detail_body
                        .child(
                            h_flex()
                                .w_full()
                                .p_3()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().foreground)
                                                .child("AI SQL Assistant is Enabled"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Sends active schema DDL & column names only — never table rows."),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .when(!self.show_ai_sidebar, |row| {
                                            row.child(
                                                Button::new("settings-ai-open-sidebar")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Open Sidebar")
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.show_settings_modal = false;
                                                        ws.ollama_dropdown_open_settings = false;
                                                        ws.show_ai_sidebar = true;
                                                        if ws.ai_provider == AiProvider::Ollama {
                                                            ws.refresh_ollama_models(cx);
                                                        }
                                                        ws.ai_prompt_input
                                                            .update(cx, |i, cx| i.focus(window, cx));
                                                        cx.notify();
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("settings-ai-disable-btn")
                                                .secondary()
                                                .xsmall()
                                                .label("Disable")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.ai_enabled = false;
                                                    ws.ollama_dropdown_open_settings = false;
                                                    let _ = ws
                                                        .store
                                                        .set_setting(AI_ENABLED_KEY, "false");
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child("Provider"),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            Button::new("ai-settings-prov-ollama")
                                                .small()
                                                .with_variant(
                                                    if self.ai_provider == AiProvider::Ollama {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    },
                                                )
                                                .label(AiProvider::Ollama.label())
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.set_ai_provider(
                                                        AiProvider::Ollama,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("ai-settings-prov-openai")
                                                .small()
                                                .with_variant(
                                                    if self.ai_provider
                                                        == AiProvider::OpenAiCompatible
                                                    {
                                                        ButtonVariant::Primary
                                                    } else {
                                                        ButtonVariant::Secondary
                                                    },
                                                )
                                                .label(AiProvider::OpenAiCompatible.label())
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.set_ai_provider(
                                                        AiProvider::OpenAiCompatible,
                                                        window,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child("Endpoint URL"),
                                )
                                .child(Input::new(&self.ai_endpoint_input).small()),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child(if self.ai_provider == AiProvider::Ollama {
                                            "Ollama Model (Detected from /api/tags)"
                                        } else {
                                            "Model Name"
                                        }),
                                )
                                .child(if self.ai_provider == AiProvider::Ollama {
                                    self.render_ollama_model_picker("ai-settings-ollama", true, cx)
                                        .into_any_element()
                                } else {
                                    Input::new(&self.ai_model_input)
                                        .small()
                                        .into_any_element()
                                }),
                        )
                        .when(self.ai_provider == AiProvider::OpenAiCompatible, |col| {
                            col.child(
                                v_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child("API Key"),
                                    )
                                    .child(Input::new(&self.ai_key_input).small().mask_toggle()),
                            )
                        });
                }
            }
            SettingsCategory::PluginsUpdates => {
                let plugins_dir = default_plugins_dir();
                let mut plugin_cards = v_flex().w_full().gap_1p5();
                if self.loaded_plugins.is_empty() {
                    plugin_cards = plugin_cards.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("No custom plugins loaded yet. Click 'Create Sample Plugin' to generate a starter JSON pack."),
                    );
                } else {
                    for p in &self.loaded_plugins {
                        plugin_cards = plugin_cards.child(
                            v_flex()
                                .w_full()
                                .p_2p5()
                                .gap_0p5()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().foreground)
                                                .child(format!("{} v{}", p.name, p.version)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().primary)
                                                .child(format!(
                                                    "{} template(s) · {} dialect(s)",
                                                    p.export_templates.len(),
                                                    p.dialect_extensions.len()
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(p.description.clone()),
                                ),
                        );
                    }
                }

                detail_body = detail_body
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Export Templates & Dialect Plugins"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Folder: {}", plugins_dir.display())),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("plugins-create-sample")
                                            .secondary()
                                            .small()
                                            .label("Create Sample Plugin")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                let dir = default_plugins_dir();
                                                match install_sample_plugin(&dir) {
                                                    Ok(path) => {
                                                        ws.loaded_plugins = load_plugins(&dir);
                                                        ws.status_notice = Some(format!(
                                                            "Installed sample plugin: {}",
                                                            path.display()
                                                        ));
                                                    }
                                                    Err(e) => {
                                                        ws.status_notice =
                                                            Some(format!("Plugin install failed: {e}"));
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("plugins-reload")
                                            .ghost()
                                            .small()
                                            .label("Reload Plugins")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.loaded_plugins =
                                                    load_plugins(&default_plugins_dir());
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(plugin_cards),
                    )
                    .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                    .child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(format!(
                                        "Software Updates (Current: v{})",
                                        env!("CARGO_PKG_VERSION")
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Opt-in manual check against GitHub Releases (zero background telemetry)."),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("check-updates-btn")
                                            .primary()
                                            .small()
                                            .label("Check for Updates")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.check_for_updates_now(cx);
                                            })),
                                    )
                                    .when_some(self.update_check_status.clone(), |row, msg| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().foreground)
                                                .child(msg),
                                        )
                                    }),
                            ),
                    );
            }
        }

        v_flex()
            .id("settings-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            // Two-Pane JetBrains Body (Left Category Tree + Right Detail Pane)
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(nav_tree)
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .bg(cx.theme().popover)
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .w_full()
                                    .px_4()
                                    .py_3()
                                    .gap_0p5()
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child(format!(
                                                "Settings  ›  {}",
                                                self.settings_category.label()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(self.settings_category.subtitle()),
                                    ),
                            )
                            .child(detail_body),
                    ),
            )
            // JetBrains-style Footer Bar
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Changes are saved automatically"),
                    )
                    .child(
                        Button::new("settings-done-btn")
                            .primary()
                            .small()
                            .label("OK")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_settings_modal = false;
                                ws.ollama_dropdown_open_settings = false;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_connection_context_menu(
        &self,
        conn_id: Uuid,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(entry) = self.connection_by_id(conn_id) else {
            return div().id("conn-ctx-empty");
        };
        let is_connected = entry.driver.is_some();
        let is_demo = entry.is_demo;
        let conn_name = entry.config.name.clone();

        let mut menu = v_flex()
            .id("conn-ctx-card")
            .absolute()
            .left(pos.x)
            .top(pos.y)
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
                        .id("ctx-reconnect")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.conn_context_menu = None;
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
                            ws.conn_context_menu = None;
                            ws.disconnect_connection(conn_id, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("⏏ Disconnect"),
                        ),
                );
        } else {
            menu = menu.child(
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
                        ws.conn_context_menu = None;
                        ws.reconnect_connection(conn_id, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⚡ Connect"),
                    ),
            );
        }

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
                            ws.conn_context_menu = None;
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
                            ws.conn_context_menu = None;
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
                                .child("⌘D"),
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
                            ws.conn_context_menu = None;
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
                                .child("⌘C"),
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
                        ws.conn_context_menu = None;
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
                            .child("⌘V"),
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
                            ws.confirm_delete_connection = Some(conn_id);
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
                    ws.conn_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.conn_context_menu = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);

        if self.left_tool_window == LeftToolWindow::Files {
            let mut scripts_list = v_flex().w_full().gap_0p5();
            if self.saved_scripts.is_empty() {
                scripts_list = scripts_list.child(
                    div()
                        .px_2()
                        .py_3()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No .sql files in folder. Press ⌘S to save a script."),
                );
            } else {
                for script in &self.saved_scripts {
                    let path = script.path.clone();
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
                                        Some("⌘T"),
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
                        .child(scripts_list),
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
                                            ws.git_repo_status = git_status(&ws.scripts_dir);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .when(self.git_repo_status.is_repo, |col| {
                            let mut changed = v_flex().w_full().gap_0p5();
                            for f in self.git_repo_status.files.iter().take(6) {
                                changed = changed.child(
                                    h_flex()
                                        .w_full()
                                        .gap_1p5()
                                        .text_size(px(10.))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cx.theme().warning)
                                                .child(f.status.clone()),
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
                            col.child(changed)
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
                                                    ws.git_repo_status =
                                                        git_status(&ws.scripts_dir);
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
                );
        }

        let schema_filter = self
            .schema_filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let mut schema_tree = v_flex().w_full().gap_0p5();
        if self.schemas.is_empty() {
            schema_tree = schema_tree.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No database objects found."),
            );
        } else {
            // Focus on active_schema when chosen in the top bar (respecting selective schema visibility)
            let hidden = self.hidden_schemas_by_conn.get(&self.active_connection_id);
            let visible_schemas: Vec<&SchemaInfo> = match &self.active_schema {
                Some(active) if self.schemas.len() > 1 => {
                    let matched: Vec<&SchemaInfo> = self
                        .schemas
                        .iter()
                        .filter(|s| s.name.eq_ignore_ascii_case(active))
                        .collect();
                    if matched.is_empty() {
                        self.schemas
                            .iter()
                            .filter(|s| {
                                hidden.is_none_or(|h| !h.contains(&s.name.to_ascii_lowercase()))
                            })
                            .collect()
                    } else {
                        matched
                    }
                }
                _ => self
                    .schemas
                    .iter()
                    .filter(|s| hidden.is_none_or(|h| !h.contains(&s.name.to_ascii_lowercase())))
                    .collect(),
            };

            for schema in visible_schemas {
                let schema_key = format!("schema:{}", schema.name);
                let filtering = !schema_filter.is_empty();
                let schema_expanded = filtering || self.expanded_tables.contains(&schema_key);
                let schema_key_toggle = schema_key.clone();

                let tables: Vec<&TableInfo> = schema
                    .tables
                    .iter()
                    .filter(|t| t.kind == TableKind::Table)
                    .filter(|t| {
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
                let views: Vec<&TableInfo> = schema
                    .tables
                    .iter()
                    .filter(|t| t.kind != TableKind::Table)
                    .filter(|t| !filtering || t.name.to_ascii_lowercase().contains(&schema_filter))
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
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            if !ws.expanded_tables.remove(&schema_key_toggle) {
                                ws.expanded_tables.insert(schema_key_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .overflow_hidden()
                                .child(render_tree_chevron(
                                    schema_expanded,
                                    cx.theme().muted_foreground,
                                ))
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
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if !ws.expanded_tables.remove(&tables_key_toggle) {
                                    ws.expanded_tables.insert(tables_key_toggle.clone());
                                }
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(render_tree_chevron(
                                        tables_expanded,
                                        cx.theme().muted_foreground,
                                    ))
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
                        let mut rows = v_flex().w_full().pl_2().gap_0p5();
                        for table in tables {
                            rows = rows.child(self.render_sidebar_table_node(table, cx));
                        }
                        tables_folder = tables_folder.child(rows);
                    }
                    folder_list = folder_list.child(tables_folder);

                    // 2. Views folder (if any views / materialized views)
                    if !views.is_empty() {
                        let views_folder_key = format!("folder:{}:views", schema.name);
                        let views_expanded =
                            filtering || self.expanded_tables.contains(&views_folder_key);
                        let views_key_toggle = views_folder_key.clone();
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
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    if !ws.expanded_tables.remove(&views_key_toggle) {
                                        ws.expanded_tables.insert(views_key_toggle.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(render_tree_chevron(
                                            views_expanded,
                                            cx.theme().muted_foreground,
                                        ))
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
                            let mut rows = v_flex().w_full().pl_2().gap_0p5();
                            for view in views {
                                rows = rows.child(self.render_sidebar_table_node(view, cx));
                            }
                            views_folder = views_folder.child(rows);
                        }
                        folder_list = folder_list.child(views_folder);
                    }

                    // 3. Functions & Procedures folder (clickable to inspect DDL)
                    if !routines.is_empty() {
                        let r_key = format!("folder:{}:routines", schema.name);
                        let r_expanded = filtering || self.expanded_tables.contains(&r_key);
                        let r_toggle = r_key.clone();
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
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    if !ws.expanded_tables.remove(&r_toggle) {
                                        ws.expanded_tables.insert(r_toggle.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(render_tree_chevron(
                                            r_expanded,
                                            cx.theme().muted_foreground,
                                        ))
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
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            ws.open_object_ddl_modal(
                                                r_schema.clone(),
                                                r_name.clone(),
                                                r_kind.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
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
                                .hover(|s| s.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    if !ws.expanded_tables.remove(&s_toggle) {
                                        ws.expanded_tables.insert(s_toggle.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(render_tree_chevron(
                                            s_expanded,
                                            cx.theme().muted_foreground,
                                        ))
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
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            ws.open_object_ddl_modal(
                                                seq_schema.clone(),
                                                seq_name.clone(),
                                                "SEQUENCE".to_string(),
                                                window,
                                                cx,
                                            );
                                        }))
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
                let db_click_name = db_name.clone();
                let db_key_toggle = db_key.clone();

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
                        .when(is_active_db, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            if is_active_db {
                                if !ws.expanded_tables.remove(&db_key_toggle) {
                                    ws.expanded_tables.insert(db_key_toggle.clone());
                                }
                                cx.notify();
                            } else {
                                ws.switch_active_database(db_click_name.clone(), cx);
                            }
                        }))
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .overflow_hidden()
                                .child(render_tree_chevron(
                                    db_expanded,
                                    cx.theme().muted_foreground,
                                ))
                                .child(render_engine_icon(EngineKind::Postgres, 12.))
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
                    db_block = db_block.child(
                        div()
                            .w_full()
                            .ml_2p5()
                            .pl_2()
                            .py_1()
                            .border_l_1()
                            .border_color(tokens.tree_guide)
                            .child(jb_loader_pill(
                                SharedString::from(format!("db-sub-loader-{db_name}")),
                                if is_switching_this_db {
                                    "Switching database…"
                                } else {
                                    "Loading schemas…"
                                },
                                cx,
                            )),
                    );
                } else if db_expanded {
                    if let Some(tree) = active_tree_opt.take() {
                        db_block = db_block.child(div().w_full().pl_2().child(tree));
                    }
                }
                db_tree = db_tree.child(db_block);
            }
            schema_tree = db_tree;
        }

        // Single unified DataGrip Database Explorer tree: Connections -> Databases -> Schemas -> Objects
        let mut unified_tree = v_flex().w_full().gap_0p5();
        let mut active_subtree_opt = Some(schema_tree);
        let filtering = !schema_filter.is_empty();

        for entry in &self.connections {
            let id = entry.config.id;
            let is_active = id == self.active_connection_id;
            let is_connected = entry.driver.is_some();
            let engine = entry.config.engine();
            let label = match &entry.config.folder {
                Some(folder) => format!("{folder} / {}", entry.config.name),
                None => entry.config.name.clone(),
            };
            let collapsed_key = format!("conn-collapsed:{id}");
            let is_expanded = is_active
                && is_connected
                && (filtering || !self.expanded_tables.contains(&collapsed_key));
            let collapsed_key_toggle = collapsed_key.clone();

            let is_connecting_this = self.connecting_connection_id == Some(id);
            let is_loading_dbs_under_conn =
                is_active && is_connected && self.is_loading_schema && self.databases.is_empty();
            let show_conn_expanded = is_expanded || is_connecting_this || is_loading_dbs_under_conn;

            let mut conn_node = v_flex().w_full().gap_0p5().child(
                div()
                    .id(SharedString::from(format!("conn-{id}")))
                    .w_full()
                    .h(px(24.))
                    .px_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.sidebar_focus_handle.focus(window, cx);
                        if is_active && is_connected {
                            if !ws.expanded_tables.remove(&collapsed_key_toggle) {
                                ws.expanded_tables.insert(collapsed_key_toggle.clone());
                            }
                            cx.notify();
                        } else {
                            ws.expanded_tables.remove(&collapsed_key_toggle);
                            ws.switch_connection(id, window, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                            ws.conn_context_menu = Some((id, ev.position));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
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
                                    .child(render_tree_chevron(
                                        show_conn_expanded,
                                        cx.theme().muted_foreground,
                                    ))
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
                                            .child(label),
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
                conn_node = conn_node.child(
                    div()
                        .w_full()
                        .ml_2p5()
                        .pl_1p5()
                        .py_1()
                        .border_l_1()
                        .border_color(tokens.tree_guide)
                        .child(jb_loader_pill(
                            SharedString::from(format!("conn-sub-loader-{id}")),
                            if is_connecting_this {
                                "Connecting…"
                            } else {
                                "Loading databases…"
                            },
                            cx,
                        )),
                );
            } else if is_expanded {
                if let Some(sub) = active_subtree_opt.take() {
                    conn_node = conn_node.child(
                        div()
                            .w_full()
                            .ml_2p5()
                            .pl_1p5()
                            .border_l_1()
                            .border_color(tokens.tree_guide)
                            .child(sub),
                    );
                }
            }
            unified_tree = unified_tree.child(conn_node);
        }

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
                                    false,
                                    None,
                                    "New Connection",
                                    Some("⌘⇧N"),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.open_new_connection_modal(window, cx);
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
                                    Some("⌘R"),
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
                    .flex_1()
                    .w_full()
                    .px_1p5()
                    .pb_2()
                    .overflow_y_scroll()
                    .child(unified_tree),
            )
    }

    fn render_editor_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let active_entry = self.active_entry();
        let active_tab = self.active_tab();
        let active_conn_id = self.active_connection_id;
        let conn_tabs: Vec<(usize, &QueryTab)> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.connection_id == active_conn_id)
            .collect();
        let can_close = conn_tabs.len() > 1;

        let supports_tx = active_entry
            .and_then(|e| e.driver.as_ref())
            .is_some_and(|d| d.supports_transactions());
        let auto_commit = active_entry.is_none_or(|e| e.auto_commit);
        let uncommitted_count = active_entry
            .filter(|e| e.in_transaction)
            .map(|e| e.uncommitted_changes)
            .unwrap_or(0);
        let has_uncommitted_tx = uncommitted_count > 0;
        let has_databases = !self.databases.is_empty();
        let db_label = if self.is_switching_database {
            "Switching...".to_string()
        } else {
            self.active_database
                .clone()
                .unwrap_or_else(|| "postgres".to_string())
        };
        let has_schemas = !self.schemas.is_empty();
        let schema_label = self
            .active_schema
            .clone()
            .unwrap_or_else(|| "All Schemas".to_string());

        let mut tab_strip = h_flex().h_full().items_center().overflow_hidden();
        for (idx, tab) in conn_tabs {
            let tab_id = tab.id;
            let is_active = idx == self.active_tab_idx;
            let is_renaming = self.renaming_tab_id == Some(tab_id);
            let env_tag = self
                .connection_by_id(tab.connection_id)
                .map(|c| c.config.environment)
                .unwrap_or(EnvironmentTag::Local);
            let (dot_color, _) = self.env_colors(env_tag, cx);
            let pending_n = tab.pending_edits_count();

            tab_strip = tab_strip
                .child(
                    h_flex()
                        .id(SharedString::from(format!("editor-tab-{}", tab.id)))
                        .h_full()
                        .px_2p5()
                        .gap_1p5()
                        .items_center()
                        .cursor_pointer()
                        .bg(if is_active {
                            cx.theme().tab_active
                        } else {
                            cx.theme().tab
                        })
                        .border_b_2()
                        .border_color(if is_active {
                            tokens.tab_underline
                        } else {
                            cx.theme().transparent
                        })
                        .hover(|s| {
                            if is_active {
                                s
                            } else {
                                s.bg(cx.theme().list_hover)
                            }
                        })
                        .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                            if ev.click_count() >= 2 {
                                ws.start_rename_tab(tab_id, window, cx);
                            } else {
                                ws.select_tab(idx, window, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                ws.tab_context_menu = Some((tab_id, ev.position));
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(div().w(px(5.)).h(px(5.)).rounded_full().bg(dot_color))
                        .child(if tab.kind == TabKind::TableViewer {
                            render_object_icon(SchemaObjectIcon::Table, 12., cx.theme().primary)
                                .into_any_element()
                        } else {
                            render_ui_icon(UiIcon::SqlFile, 12., cx.theme().info).into_any_element()
                        })
                        .child(if is_renaming {
                            div()
                                .id(SharedString::from(format!("rename-tab-box-{}", tab.id)))
                                .w(px(130.))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(Input::new(&self.tab_rename_input).xsmall())
                                .into_any_element()
                        } else {
                            div()
                                .text_xs()
                                .font_weight(if is_active {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_active {
                                    cx.theme().tab_active_foreground
                                } else {
                                    cx.theme().tab_foreground
                                })
                                .child(tab.title.clone())
                                .into_any_element()
                        })
                        .when(pending_n > 0, |el| {
                            el.child(
                                div()
                                    .px_1()
                                    .rounded_full()
                                    .bg(cx.theme().primary)
                                    .text_size(px(9.))
                                    .text_color(cx.theme().primary_foreground)
                                    .child(format!("{pending_n}")),
                            )
                        })
                        .when(can_close, |el| {
                            el.child(
                                div()
                                    .id(SharedString::from(format!("close-tab-{}", tab.id)))
                                    .px_0p5()
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .hover(|s| {
                                        s.text_color(cx.theme().foreground).bg(cx.theme().secondary)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |ws, _, _, cx| {
                                            ws.close_tab(idx, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child("×"),
                            )
                        }),
                )
                .child(jb_tab_divider(cx));
        }

        tab_strip = tab_strip.child(
            div().pl_1().child(
                jb_icon_btn(
                    "add-console-tab",
                    UiIcon::Plus,
                    13.,
                    false,
                    None,
                    "New SQL Console",
                    Some("⌘T"),
                    cx,
                )
                .on_click(cx.listener(|ws, _, window, cx| ws.new_console_tab(window, cx))),
            ),
        );

        let active_sql_text = active_tab.editor_state.read(cx).value().to_string();
        let all_stmts = split_statements(&active_sql_text);
        let stmt_count = all_stmts.len();
        let quick_stmts: Vec<String> = all_stmts.into_iter().take(6).map(str::to_string).collect();
        let split_tab_editor = self.split_editor_tab_id.and_then(|sid| {
            self.tabs
                .iter()
                .find(|t| t.id == sid && t.id != active_tab.id)
                .map(|t| (t.title.clone(), t.editor_state.clone()))
        });

        let mut stmt_run_strip = h_flex().gap_0p5().items_center();
        if quick_stmts.len() > 1 {
            for (sidx, stmt_sql) in quick_stmts.into_iter().enumerate() {
                stmt_run_strip = stmt_run_strip.child(
                    h_flex()
                        .id(SharedString::from(format!("run-stmt-pill-{sidx}")))
                        .h(px(20.))
                        .px_1p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .items_center()
                        .gap_0p5()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.execute_statements_in_active_tab(vec![stmt_sql.clone()], cx);
                        }))
                        .child(render_ui_icon(UiIcon::Play, 9., tokens.run_green))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{}", sidx + 1)),
                        ),
                );
            }
        }

        let conn_crumb = active_entry
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let mut breadcrumb_parts = vec![conn_crumb];
        if let Some(ref db) = self.active_database {
            breadcrumb_parts.push(db.clone());
        }
        if let Some(ref sch) = self.active_schema {
            breadcrumb_parts.push(sch.clone());
        }
        breadcrumb_parts.push(active_tab.title.clone());

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            // 1. JetBrains New UI 34px Editor Tab Strip (2px #3574F0 active underline)
            .child(
                h_flex()
                    .w_full()
                    .h(px(34.))
                    .pr_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(tab_strip),
            )
            // 2. DataGrip 30px Console Action Strip (Run, Stop, Explain, Tx, DB/Schema, Refactor)
            .child(
                h_flex()
                    .w_full()
                    .h(px(30.))
                    .px_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(
                                jb_icon_btn(
                                    "run-smart",
                                    UiIcon::Play,
                                    13.,
                                    false,
                                    Some(tokens.run_green),
                                    "Run Statement",
                                    Some("⌘↵"),
                                    cx,
                                )
                                .on_click(cx.listener(|ws, _, _, cx| ws.run_active_tab_smart(cx))),
                            )
                            .child(
                                jb_icon_btn(
                                    "run-all",
                                    UiIcon::PlayAll,
                                    13.,
                                    false,
                                    Some(tokens.run_green),
                                    "Run Full Script",
                                    Some("⌘⇧↵"),
                                    cx,
                                )
                                .on_click(
                                    cx.listener(|ws, _, _, cx| ws.run_active_tab_full_script(cx)),
                                ),
                            )
                            .when(active_tab.is_running, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "cancel-query",
                                        UiIcon::Stop,
                                        12.,
                                        false,
                                        Some(tokens.stop_red),
                                        "Stop Running Query",
                                        Some("⌘."),
                                        cx,
                                    )
                                    .on_click(
                                        cx.listener(|ws, _, _, cx| ws.cancel_active_query(cx)),
                                    ),
                                )
                            })
                            .child(
                                jb_icon_btn(
                                    "explain-btn",
                                    UiIcon::Explain,
                                    13.,
                                    false,
                                    None,
                                    "Explain Query Plan",
                                    Some("⌘E"),
                                    cx,
                                )
                                .on_click(cx.listener(|ws, _, _, cx| ws.explain_active_query(cx))),
                            )
                            .child(jb_hairline_v(cx))
                            .child(
                                h_flex()
                                    .id("tx-mode-toggle")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(if !auto_commit && supports_tx {
                                        tokens.rail_active_bg
                                    } else {
                                        cx.theme().transparent
                                    })
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .tooltip(|_, cx| {
                                        JbTooltip::build(
                                            "Toggle Transaction Mode (Auto / Manual)",
                                            None,
                                            cx,
                                        )
                                    })
                                    .text_size(px(11.))
                                    .text_color(if has_uncommitted_tx {
                                        cx.theme().warning
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.toggle_auto_commit(window, cx);
                                    }))
                                    .child(if !supports_tx || auto_commit {
                                        "Tx: Auto"
                                    } else if has_uncommitted_tx {
                                        "Tx: Manual ●"
                                    } else {
                                        "Tx: Manual"
                                    }),
                            )
                            .when(has_uncommitted_tx, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "tx-commit-btn",
                                        UiIcon::Commit,
                                        13.,
                                        false,
                                        Some(tokens.run_green),
                                        "Commit Transaction",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.commit_manual_transaction(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "tx-rollback-btn",
                                        UiIcon::Rollback,
                                        13.,
                                        false,
                                        Some(tokens.stop_red),
                                        "Rollback Transaction",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.rollback_manual_transaction(window, cx);
                                        },
                                    )),
                                )
                            })
                            .when(has_databases || has_schemas, |row| {
                                row.child(jb_hairline_v(cx))
                            })
                            .when(has_databases, |row| {
                                row.child(
                                    h_flex()
                                        .id("toolbar-database-dropdown")
                                        .h(px(22.))
                                        .gap_1()
                                        .items_center()
                                        .px_1p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(if self.database_dropdown_pos.is_some() {
                                            tokens.rail_active_bg
                                        } else {
                                            cx.theme().transparent
                                        })
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                                ws.schema_dropdown_pos = None;
                                                if ws.database_dropdown_pos.is_some() {
                                                    ws.database_dropdown_pos = None;
                                                } else {
                                                    ws.database_dropdown_pos = Some(ev.position);
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(render_engine_icon(EngineKind::Postgres, 11.))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .child(db_label.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child("▾"),
                                        ),
                                )
                            })
                            .when(has_schemas, |row| {
                                row.child(
                                    h_flex()
                                        .id("toolbar-schema-dropdown")
                                        .h(px(22.))
                                        .gap_1()
                                        .items_center()
                                        .px_1p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(if self.schema_dropdown_pos.is_some() {
                                            tokens.rail_active_bg
                                        } else {
                                            cx.theme().transparent
                                        })
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                                ws.database_dropdown_pos = None;
                                                if ws.schema_dropdown_pos.is_some() {
                                                    ws.schema_dropdown_pos = None;
                                                } else {
                                                    ws.schema_dropdown_pos = Some(ev.position);
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(render_object_icon(
                                            SchemaObjectIcon::Schema,
                                            11.,
                                            cx.theme().info,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .child(schema_label.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child("▾"),
                                        ),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_0p5()
                            .items_center()
                            .child(stmt_run_strip)
                            .child(
                                h_flex()
                                    .id("refactor-expand-star")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.refactor_expand_select_star(window, cx);
                                    }))
                                    .child("Expand *"),
                            )
                            .child(
                                h_flex()
                                    .id("refactor-qualify")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.refactor_qualify_columns(window, cx);
                                    }))
                                    .child("Qualify"),
                            )
                            .child(
                                h_flex()
                                    .id("refactor-cte")
                                    .h(px(22.))
                                    .px_1p5()
                                    .items_center()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.refactor_extract_cte(window, cx);
                                    }))
                                    .child("→ CTE"),
                            )
                            .child(jb_hairline_v(cx))
                            .child(
                                jb_icon_btn(
                                    "split-editor-btn",
                                    UiIcon::Split,
                                    13.,
                                    self.split_editor_tab_id.is_some(),
                                    None,
                                    "Split Editor",
                                    None,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.toggle_split_editor(window, cx);
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "format-sql-btn",
                                    UiIcon::Format,
                                    13.,
                                    false,
                                    None,
                                    "Format SQL",
                                    Some("⌘⌥L"),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.format_active_sql(window, cx);
                                    },
                                )),
                            )
                            .child(
                                jb_icon_btn(
                                    "save-script-btn",
                                    UiIcon::Save,
                                    13.,
                                    false,
                                    None,
                                    "Save SQL Script",
                                    Some("⌘S"),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        ws.save_active_tab_script(window, cx);
                                    },
                                )),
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
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("sql-editor-surface")
                            .flex_1()
                            .h_full()
                            .p_1()
                            .overflow_hidden()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                    ws.editor_context_menu = Some(ev.position);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(
                                Editor::new(&active_tab.editor_state)
                                    .bordered(false)
                                    .h(relative(1.))
                                    .text_size(px(self.editor_font_size))
                                    .gutter_style(
                                        GutterStyle::default().with_line_number_font_size(px(
                                            (self.editor_font_size - 1.0).max(9.0),
                                        )),
                                    ),
                            ),
                    )
                    .when_some(split_tab_editor, |row, (split_title, split_ed)| {
                        row.child(div().w(px(1.)).h_full().bg(cx.theme().border))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .h_full()
                                    .overflow_hidden()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .px_2()
                                            .py_0p5()
                                            .justify_between()
                                            .items_center()
                                            .bg(cx.theme().sidebar)
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(format!("Split · {split_title}")),
                                            )
                                            .child(
                                                Button::new("close-split-editor")
                                                    .ghost()
                                                    .xsmall()
                                                    .label("×")
                                                    .on_click(cx.listener(|ws, _, _, cx| {
                                                        ws.split_editor_tab_id = None;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div().flex_1().w_full().p_1().overflow_hidden().child(
                                            Editor::new(&split_ed)
                                                .bordered(false)
                                                .h(relative(1.))
                                                .text_size(px(self.editor_font_size))
                                                .gutter_style(
                                                    GutterStyle::default()
                                                        .with_line_number_font_size(px((self
                                                            .editor_font_size
                                                            - 1.0)
                                                            .max(9.0))),
                                                ),
                                        ),
                                    ),
                            )
                    }),
            )
            // 3. 22px JetBrains Editor Breadcrumb Bar
            .child(
                h_flex()
                    .w_full()
                    .h(px(22.))
                    .px_2p5()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().background)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(breadcrumb_parts.join("  ›  ")),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(if stmt_count == 1 {
                                "1 statement · ⌘↵ Run".to_string()
                            } else {
                                format!("{stmt_count} statements · ⌘↵ Run · ⌘⇧↵ Script")
                            }),
                    ),
            )
    }

    fn render_table_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let page_num = tab.page_index + 1;
        let has_prev = tab.page_index > 0;
        let has_next = tab
            .active_statement_result()
            .and_then(StatementResult::page_info)
            .map(|p| p.has_next())
            .unwrap_or_else(|| tab.active_result().is_some_and(|r| r.truncated));
        let editable = self.is_active_tab_editable();

        h_flex()
            .w_full()
            .px_2p5()
            .py_1p5()
            .gap_1p5()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .flex_1()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .flex_shrink_0()
                            .child("WHERE"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&tab.filter_where_input).xsmall()),
                    ),
            )
            .child(
                h_flex()
                    .w(px(235.))
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .border_1()
                            .border_color(cx.theme().border)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().primary)
                            .flex_shrink_0()
                            .child("ORDER BY"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&tab.filter_order_input).xsmall()),
                    ),
            )
            .child(
                Button::new("apply-filter")
                    .secondary()
                    .xsmall()
                    .label("Filter")
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.apply_table_filters(true, window, cx);
                    })),
            )
            .child(
                Button::new("clear-filter")
                    .ghost()
                    .xsmall()
                    .label("Clear")
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.clear_table_filters(window, cx);
                    })),
            )
            .child(
                Button::new("page-size")
                    .ghost()
                    .xsmall()
                    .label(format!("{} / pg", tab.page_size))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.active_tab_mut().next_page_size();
                        ws.apply_table_filters(true, window, cx);
                    })),
            )
            .child(
                h_flex()
                    .id("prev-page")
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .text_xs()
                    .text_color(if has_prev {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .when(!has_prev, |el| el.opacity(0.35))
                    .when(has_prev, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(|ws, _, window, cx| {
                                if ws.active_tab().page_index > 0 {
                                    ws.active_tab_mut().page_index -= 1;
                                    ws.apply_table_filters(false, window, cx);
                                }
                            }))
                    })
                    .child("◀"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Pg {page_num}")),
            )
            .child(
                h_flex()
                    .id("next-page")
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .text_xs()
                    .text_color(if has_next {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .when(!has_next, |el| el.opacity(0.35))
                    .when(has_next, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.active_tab_mut().page_index += 1;
                                ws.apply_table_filters(false, window, cx);
                            }))
                    })
                    .child("▶"),
            )
            .when(editable, |row| {
                row.child(
                    Button::new("insert-row-btn")
                        .secondary()
                        .xsmall()
                        .label("+ Row")
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.open_insert_modal(window, cx);
                        })),
                )
                .child(
                    Button::new("import-csv-btn")
                        .ghost()
                        .xsmall()
                        .label("Import CSV")
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.import_csv_into_active_table(window, cx);
                        })),
                )
            })
    }

    fn render_pending_changes_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.active_tab().pending_edits_count();
        let manual_mode = self.active_entry().is_some_and(|e| {
            !e.auto_commit && e.driver.as_ref().is_some_and(|d| d.supports_transactions())
        });

        h_flex()
            .w_full()
            .px_3()
            .py_1p5()
            .items_center()
            .justify_between()
            .bg(cx.theme().warning.opacity(0.18))
            .border_b_1()
            .border_color(cx.theme().warning)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().warning)
                    .child(if manual_mode {
                        format!(
                            "● {count} staged row edit(s) — click ↑ Apply to write into open transaction (then Commit/Rollback)"
                        )
                    } else {
                        format!(
                            "● {count} staged row edit(s) — click ↑ Apply to write changes to database"
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .child(
                        Button::new("discard-changes")
                            .ghost()
                            .xsmall()
                            .label("↩ Revert")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.discard_pending_edits(window, cx);
                            })),
                    )
                    .child(
                        Button::new("review-commit")
                            .secondary()
                            .xsmall()
                            .label("Preview SQL")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.open_diff_modal(window, cx);
                            })),
                    )
                    .child(
                        Button::new("apply-changes-bar")
                            .primary()
                            .xsmall()
                            .label(if self.is_committing {
                                "Applying..."
                            } else {
                                "↑ Apply"
                            })
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.commit_pending_edits(window, cx);
                            })),
                    ),
            )
    }

    fn render_cell_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let editable = self.is_active_tab_editable();
        let selected = tab.selected_cell;

        let (col_title, col_type, is_dirty, is_deleted, fk_target) = if let Some((r, c)) = selected
        {
            let meta = tab.active_result().and_then(|res| res.columns.get(c));
            let col_name = meta
                .map(|m| m.name.clone())
                .unwrap_or_else(|| format!("col {c}"));
            let dirty = tab
                .changeset
                .as_ref()
                .is_some_and(|cs| cs.cell_edits.contains_key(&(r, c)));
            let deleted = tab
                .changeset
                .as_ref()
                .is_some_and(|cs| cs.deleted_rows.contains_key(&r));
            let cell_val = tab
                .table_state
                .read(cx)
                .delegate()
                .display_value(r, c)
                .cloned();
            let fk = tab
                .table_info
                .as_ref()
                .and_then(|ti| ti.foreign_key_for_column(&col_name).cloned())
                .and_then(|fk| {
                    let val = cell_val?;
                    if val.is_null() { None } else { Some((fk, val)) }
                });
            (
                col_name,
                meta.map(|m| m.type_name.clone()).unwrap_or_default(),
                dirty,
                deleted,
                fk,
            )
        } else {
            (
                "No cell selected".to_string(),
                String::new(),
                false,
                false,
                None,
            )
        };

        v_flex()
            .w(px(320.))
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(format!("Inspector · {col_title}")),
                            )
                            .when_some(selected, |col, (r, c)| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "Row {}, Col {} · {}",
                                            r + 1,
                                            c + 1,
                                            col_type.to_lowercase()
                                        )),
                                )
                            }),
                    )
                    .child(
                        Button::new("close-inspector")
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_inspector = false;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(
                editable.then(|| self.selected_cell_column_spec()).flatten(),
                |panel, (_, _, nullable, kind)| match kind {
                    ColumnInputKind::Boolean => panel.child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .items_center()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("insp-bool-true")
                                    .xsmall()
                                    .secondary()
                                    .label("true")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(true),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("insp-bool-false")
                                    .xsmall()
                                    .secondary()
                                    .label("false")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(false),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .when(nullable, |row| {
                                row.child(
                                    Button::new("insp-bool-null")
                                        .xsmall()
                                        .ghost()
                                        .label("NULL")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.stage_direct_typed_cell_value(
                                                CellValue::Null,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    ),
                    ColumnInputKind::Date | ColumnInputKind::DateTime => {
                        let is_dt = kind == ColumnInputKind::DateTime;
                        panel.child(
                            v_flex()
                                .w_full()
                                .px_2()
                                .py_1p5()
                                .gap_1()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Button::new("insp-date-toggle")
                                                .xsmall()
                                                .secondary()
                                                .label("📅 Calendar")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.date_picker_open = !ws.date_picker_open;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("insp-date-today")
                                                .xsmall()
                                                .ghost()
                                                .label(if is_dt { "Now" } else { "Today" })
                                                .on_click(cx.listener(move |ws, _, window, cx| {
                                                    let val = if is_dt {
                                                        format!(
                                                            "{:04}-{:02}-{:02} {}",
                                                            ws.date_picker_year,
                                                            ws.date_picker_month,
                                                            6,
                                                            ws.date_picker_time
                                                        )
                                                    } else {
                                                        format!(
                                                            "{:04}-{:02}-{:02}",
                                                            ws.date_picker_year,
                                                            ws.date_picker_month,
                                                            6
                                                        )
                                                    };
                                                    ws.apply_picked_date_value(
                                                        val, true, window, cx,
                                                    );
                                                })),
                                        ),
                                )
                                .when(self.date_picker_open, |col| {
                                    col.child(self.render_calendar_date_picker(is_dt, true, cx))
                                }),
                        )
                    }
                    ColumnInputKind::Text {
                        max_len: Some(limit),
                    } => {
                        let cur_len = self.inspector_editor.read(cx).value().chars().count();
                        panel.child(
                            h_flex()
                                .w_full()
                                .px_2()
                                .py_1()
                                .justify_between()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Max length"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if cur_len > limit {
                                            cx.theme().danger
                                        } else {
                                            cx.theme().muted_foreground
                                        })
                                        .child(format!("{cur_len} / {limit} chars")),
                                ),
                        )
                    }
                    _ => panel,
                },
            )
            .when_some(self.cell_edit_error.clone(), |panel, err| {
                let tokens = DataGripTokens::for_theme(cx);
                panel.child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .bg(tokens.error_bg)
                        .border_y_1()
                        .border_color(tokens.error_border)
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.error_fg)
                        .child(format!("⚠ {err}")),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(
                        [
                            (CellInspectorMode::Raw, "Raw"),
                            (CellInspectorMode::Json, "JSON"),
                            (CellInspectorMode::Xml, "XML"),
                            (CellInspectorMode::Hex, "Hex"),
                        ]
                        .into_iter()
                        .map(|(mode, label)| {
                            let active = self.inspector_mode == mode;
                            Button::new(SharedString::from(format!("insp-mode-{label}")))
                                .xsmall()
                                .with_variant(if active {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Ghost
                                })
                                .label(label)
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.inspector_mode = mode;
                                    cx.notify();
                                }))
                        }),
                    ),
            )
            .child({
                let raw_val = self.inspector_editor.read(cx).value().to_string();
                match self.inspector_mode {
                    CellInspectorMode::Raw => div()
                        .flex_1()
                        .w_full()
                        .p_2()
                        .overflow_hidden()
                        .child(
                            Editor::new(&self.inspector_editor)
                                .readonly(!editable || selected.is_none())
                                .bordered(true)
                                .h(relative(1.)),
                        )
                        .into_any_element(),
                    CellInspectorMode::Json => {
                        let (pretty, valid) = format_json_preview(&raw_val);
                        v_flex()
                            .flex_1()
                            .w_full()
                            .p_2()
                            .gap_1p5()
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if valid {
                                                cx.theme().success
                                            } else {
                                                cx.theme().warning
                                            })
                                            .child(if valid { "Valid JSON" } else { "Not JSON" }),
                                    )
                                    .when(valid && editable, |row| {
                                        let pretty_apply = pretty.clone();
                                        let mini = minify_json_value(&raw_val);
                                        row.child(
                                            h_flex()
                                                .gap_1()
                                                .child(
                                                    Button::new("insp-json-pretty")
                                                        .ghost()
                                                        .xsmall()
                                                        .label("Pretty")
                                                        .on_click(cx.listener(
                                                            move |ws, _, window, cx| {
                                                                ws.inspector_editor.update(
                                                                    cx,
                                                                    |e, cx| {
                                                                        e.set_value(
                                                                            pretty_apply.clone(),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                                .when_some(mini, |r, m| {
                                                    r.child(
                                                        Button::new("insp-json-mini")
                                                            .ghost()
                                                            .xsmall()
                                                            .label("Minify")
                                                            .on_click(cx.listener(
                                                                move |ws, _, window, cx| {
                                                                    ws.inspector_editor.update(
                                                                        cx,
                                                                        |e, cx| {
                                                                            e.set_value(
                                                                                m.clone(),
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("insp-json-scroll")
                                    .flex_1()
                                    .w_full()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(cx.theme().sidebar)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .overflow_y_scroll()
                                    .font_family("JetBrains Mono")
                                    .text_size(px(11.))
                                    .text_color(cx.theme().foreground)
                                    .child(pretty),
                            )
                            .into_any_element()
                    }
                    CellInspectorMode::Xml => {
                        let xml_txt = format_xml_preview(&raw_val);
                        div()
                            .id("insp-xml-scroll")
                            .flex_1()
                            .w_full()
                            .m_2()
                            .p_2()
                            .rounded_sm()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_y_scroll()
                            .font_family("JetBrains Mono")
                            .text_size(px(11.))
                            .text_color(cx.theme().foreground)
                            .child(xml_txt)
                            .into_any_element()
                    }
                    CellInspectorMode::Hex => {
                        let hex_txt = format_hex_dump(raw_val.as_bytes());
                        div()
                            .id("insp-hex-scroll")
                            .flex_1()
                            .w_full()
                            .m_2()
                            .p_2()
                            .rounded_sm()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_y_scroll()
                            .font_family("JetBrains Mono")
                            .text_size(px(10.5))
                            .text_color(cx.theme().foreground)
                            .child(hex_txt)
                            .into_any_element()
                    }
                }
            })
            .when_some(
                self.selected_cell_fk_context(cx)
                    .and_then(|(val, _, incoming)| {
                        if incoming.is_empty() {
                            None
                        } else {
                            Some((val, incoming))
                        }
                    }),
                |panel, (val, incoming)| {
                    let first_rev = incoming[0].clone();
                    let label = format!(
                        "↙ Show Referencing Rows ({}.{} = {})",
                        first_rev.source_table,
                        first_rev.source_column,
                        val.display_text()
                    );
                    panel.child(
                        div()
                            .w_full()
                            .px_2()
                            .py_1()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("fk-rev-jump-btn")
                                    .ghost()
                                    .xsmall()
                                    .w_full()
                                    .label(label)
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.jump_to_referencing_table(&first_rev, &val, window, cx);
                                    })),
                            ),
                    )
                },
            )
            .when_some(fk_target, |panel, (fk, val)| {
                let label = format!(
                    "↗ Jump to {}.{} = {}",
                    fk.target_table,
                    fk.target_column,
                    val.display_text()
                );
                panel.child(
                    div()
                        .w_full()
                        .px_2()
                        .py_1p5()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            Button::new("fk-jump-btn")
                                .secondary()
                                .xsmall()
                                .w_full()
                                .label(label)
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.jump_to_foreign_key(&fk, &val, window, cx);
                                })),
                        ),
                )
            })
            .when_some(selected, |panel, (row_ix, _)| {
                panel
                    .when(editable, |p| {
                        p.child(
                            h_flex()
                                .w_full()
                                .px_2()
                                .py_1p5()
                                .gap_1()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .child(
                                    Button::new("apply-cell-edit")
                                        .primary()
                                        .xsmall()
                                        .label("Stage (↵)")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.apply_inspector_cell_edit(false, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("set-cell-null")
                                        .secondary()
                                        .xsmall()
                                        .label("NULL")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.apply_inspector_cell_edit(true, window, cx);
                                        })),
                                )
                                .when(is_dirty, |row| {
                                    row.child(
                                        Button::new("revert-cell-edit")
                                            .ghost()
                                            .xsmall()
                                            .label("Revert")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.revert_inspector_cell(window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("toggle-del-row")
                                        .danger()
                                        .xsmall()
                                        .label(if is_deleted { "Undo Del" } else { "Del Row" })
                                        .on_click(cx.listener(|ws, _, _, cx| {
                                            ws.toggle_delete_selected_row(cx);
                                        })),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                Button::new("copy-cell-val")
                                    .ghost()
                                    .xsmall()
                                    .label("Copy Cell")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        let txt = ws.inspector_editor.read(cx).value().to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                        ws.status_notice = Some("Copied cell value".to_string());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("copy-row-json")
                                    .ghost()
                                    .xsmall()
                                    .label("Row JSON")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(json) = ws
                                            .active_tab()
                                            .active_result()
                                            .and_then(|r| r.row_to_json_pretty(row_ix))
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(json));
                                            ws.status_notice =
                                                Some(format!("Copied row {} as JSON", row_ix + 1));
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("copy-row-sql")
                                    .ghost()
                                    .xsmall()
                                    .label("Row SQL")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        let engine = ws.active_engine();
                                        let (schema, table) = ws
                                            .active_tab()
                                            .table_info
                                            .as_ref()
                                            .map(|t| (t.schema.clone(), t.name.clone()))
                                            .unwrap_or_else(|| {
                                                (String::new(), "table_name".to_string())
                                            });
                                        if let Some(sql) =
                                            ws.active_tab().active_result().and_then(|r| {
                                                r.row_to_sql_insert(row_ix, &schema, &table, engine)
                                            })
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(sql));
                                            ws.status_notice = Some(format!(
                                                "Copied row {} as SQL INSERT",
                                                row_ix + 1
                                            ));
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::new("copy-row-md")
                                    .ghost()
                                    .xsmall()
                                    .label("Row MD")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(md) = ws
                                            .active_tab()
                                            .active_result()
                                            .and_then(|r| r.row_to_markdown(row_ix))
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(md));
                                            ws.status_notice = Some(format!(
                                                "Copied row {} as Markdown",
                                                row_ix + 1
                                            ));
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
            })
    }

    fn render_history_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let running_tabs: Vec<(Uuid, RunningQueryInfo)> = self
            .tabs
            .iter()
            .filter(|t| t.connection_id == self.active_connection_id && t.is_running)
            .filter_map(|t| t.running_query.clone().map(|info| (t.id, info)))
            .collect();

        let mut rows = v_flex().w_full().gap_1p5().p_2();

        for (tab_id, running) in &running_tabs {
            let elapsed_sec = running.started_at.elapsed().as_secs_f32();
            let elapsed_label = if elapsed_sec < 1.0 {
                format!("{} ms", running.started_at.elapsed().as_millis())
            } else {
                format!("{elapsed_sec:.1}s")
            };
            let snippet: String = running
                .sql
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let stop_tab_id = *tab_id;
            rows = rows.child(
                h_flex()
                    .id(SharedString::from(format!("hist-running-{tab_id}")))
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().warning.opacity(0.14))
                    .border_1()
                    .border_color(cx.theme().warning.opacity(0.65))
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .overflow_hidden()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(cx.theme().warning)
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().background)
                                            .child(format!("● RUNNING · {elapsed_label}")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().foreground)
                                            .truncate()
                                            .child(snippet),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · {} · Executing query...",
                                        running.engine.display_name(),
                                        running.connection_name
                                    )),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("hist-stop-{tab_id}")))
                            .danger()
                            .small()
                            .label("■ Stop")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.cancel_query_for_tab(stop_tab_id, cx);
                            })),
                    ),
            );
        }

        if self.history_entries.is_empty() && running_tabs.is_empty() {
            rows = rows.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching queries in history yet."),
            );
        } else {
            for item in &self.history_entries {
                let entry_id = item.id;
                let entry_for_dblclick = item.clone();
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
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                            if ev.click_count() >= 2 {
                                ws.open_history_detail_modal(
                                    entry_for_dblclick.clone(),
                                    window,
                                    cx,
                                );
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                                ws.history_context_menu = Some((entry_id, ev.position));
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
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
                                .id(SharedString::from(format!("hist-actions-{}", item.id)))
                                .gap_1()
                                .flex_shrink_0()
                                .items_center()
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "hist-run-{}",
                                        item.id
                                    )))
                                    .primary()
                                    .xsmall()
                                    .label("▶ Run")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.open_sql_in_new_tab(
                                            "history_query.sql",
                                            sql_run.clone(),
                                            window,
                                            cx,
                                        );
                                        ws.execute_statements_in_active_tab(
                                            vec![sql_run.clone()],
                                            cx,
                                        );
                                    })),
                                )
                                .child(
                                    jb_icon_btn(
                                        SharedString::from(format!("hist-del-{}", item.id)),
                                        UiIcon::Minus,
                                        12.,
                                        false,
                                        Some(cx.theme().danger),
                                        "Delete History Entry",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |ws, _, _, cx| {
                                            ws.delete_history_entry(entry_id, cx);
                                        },
                                    )),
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
                            .label("Clear")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                let conn_id = ws.active_connection_id;
                                let conn_name = ws
                                    .active_entry()
                                    .map(|e| e.config.name.clone())
                                    .unwrap_or_else(|| "connection".to_string());
                                let _ = ws.store.clear_history_for_connection(conn_id);
                                ws.history_entries.clear();
                                ws.status_notice =
                                    Some(format!("Cleared query history for {conn_name}"));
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

    fn start_rename_tab(&mut self, tab_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.title.clone())
        else {
            return;
        };
        self.renaming_tab_id = Some(tab_id);
        self.tab_rename_input.update(cx, |inp, cx| {
            inp.set_value(title, window, cx);
            inp.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_rename_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.renaming_tab_id.take() else {
            return;
        };
        let new_title = self.tab_rename_input.read(cx).value().trim().to_string();
        if !new_title.is_empty() {
            let mut renamed_conn = None;
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.title = new_title.clone();
                renamed_conn = Some(tab.connection_id);
            }
            if let Some(conn_id) = renamed_conn {
                self.persist_consoles_for_connection(conn_id, cx);
                self.status_notice = Some(format!("Renamed console tab to '{new_title}'"));
            }
        }
        cx.notify();
    }

    fn duplicate_tab(&mut self, tab_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some((title, sql)) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| (t.title.clone(), t.editor_state.read(cx).value().to_string()))
        else {
            return;
        };
        let copy_title = if let Some(stem) = title.strip_suffix(".sql") {
            format!("{stem}-copy.sql")
        } else {
            format!("{title} (Copy)")
        };
        self.open_sql_in_new_tab(&copy_title, sql, window, cx);
    }

    fn close_other_tabs(&mut self, keep_tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(conn_id) = self
            .tabs
            .iter()
            .find(|t| t.id == keep_tab_id)
            .map(|t| t.connection_id)
        else {
            return;
        };
        self.tabs
            .retain(|t| t.connection_id != conn_id || t.id == keep_tab_id);
        if let Some(new_idx) = self.tabs.iter().position(|t| t.id == keep_tab_id) {
            self.active_tab_idx = new_idx;
            self.active_tab_by_conn.insert(conn_id, keep_tab_id);
        }
        if self
            .split_editor_tab_id
            .is_some_and(|sid| !self.tabs.iter().any(|t| t.id == sid))
        {
            self.split_editor_tab_id = None;
        }
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    fn close_tabs_to_right(&mut self, pivot_tab_id: Uuid, cx: &mut Context<Self>) {
        let Some(pivot_pos) = self.tabs.iter().position(|t| t.id == pivot_tab_id) else {
            return;
        };
        let conn_id = self.tabs[pivot_pos].connection_id;
        let to_remove: HashSet<Uuid> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| *i > pivot_pos && t.connection_id == conn_id)
            .map(|(_, t)| t.id)
            .collect();
        if to_remove.is_empty() {
            return;
        }
        let prev_active_id = self.tabs.get(self.active_tab_idx).map(|t| t.id);
        self.tabs.retain(|t| !to_remove.contains(&t.id));
        if let Some(idx) = prev_active_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
            .or_else(|| self.tabs.iter().position(|t| t.id == pivot_tab_id))
        {
            self.active_tab_idx = idx;
            let active_id = self.tabs[idx].id;
            self.active_tab_by_conn.insert(conn_id, active_id);
        }
        if self
            .split_editor_tab_id
            .is_some_and(|sid| !self.tabs.iter().any(|t| t.id == sid))
        {
            self.split_editor_tab_id = None;
        }
        self.persist_consoles_for_connection(conn_id, cx);
        cx.notify();
    }

    fn render_editor_context_menu(
        &self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_solid_bg = if matches!(cx.theme().mode, gpui_kit::component::ThemeMode::Light) {
            rgb(0xffffff)
        } else {
            rgb(0x2b2d30)
        };

        let item_row = |id: &'static str, label: &'static str, shortcut: &'static str, cx: &App| {
            h_flex()
                .id(id)
                .w_full()
                .px_3()
                .py_1p5()
                .items_center()
                .justify_between()
                .gap_3()
                .cursor_pointer()
                .hover(|s| s.bg(cx.theme().list_hover))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child(label),
                )
                .when(!shortcut.is_empty(), |row| {
                    row.child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child(shortcut),
                    )
                })
        };

        let menu = v_flex()
            .id("editor-ctx-card")
            .absolute()
            .left(pos.x)
            .top(pos.y)
            .w(px(235.))
            .py_1()
            .rounded_md()
            .bg(menu_solid_bg)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                item_row("ed-ctx-run", "▶ Run Statement", "⌘↵", cx).on_click(cx.listener(
                    |ws, _, _, cx| {
                        ws.editor_context_menu = None;
                        ws.run_active_tab_smart(cx);
                    },
                )),
            )
            .child(
                item_row("ed-ctx-run-all", "▶▶ Run Full Script", "⌘⇧↵", cx).on_click(cx.listener(
                    |ws, _, _, cx| {
                        ws.editor_context_menu = None;
                        ws.run_active_tab_full_script(cx);
                    },
                )),
            )
            .child(
                item_row("ed-ctx-explain", "Explain Query Plan", "⌘E", cx).on_click(cx.listener(
                    |ws, _, _, cx| {
                        ws.editor_context_menu = None;
                        ws.explain_active_query(cx);
                    },
                )),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                item_row("ed-ctx-cut", "Cut", "⌘X", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.active_tab()
                            .editor_state
                            .update(cx, |ed, cx| ed.focus(window, cx));
                        window.dispatch_action(Box::new(gpui_kit::component::input::Cut), cx);
                        cx.notify();
                    },
                )),
            )
            .child(
                item_row("ed-ctx-copy", "Copy", "⌘C", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        let sel = ws
                            .active_tab()
                            .editor_state
                            .read(cx)
                            .selected_text()
                            .to_string();
                        if !sel.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(sel));
                        } else {
                            let full = ws.active_tab().editor_state.read(cx).value().to_string();
                            cx.write_to_clipboard(ClipboardItem::new_string(full));
                        }
                        ws.active_tab()
                            .editor_state
                            .update(cx, |ed, cx| ed.focus(window, cx));
                        ws.status_notice = Some("Copied SQL to clipboard".to_string());
                        cx.notify();
                    },
                )),
            )
            .child(
                item_row("ed-ctx-paste", "Paste", "⌘V", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.active_tab()
                            .editor_state
                            .update(cx, |ed, cx| ed.focus(window, cx));
                        window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
                        cx.notify();
                    },
                )),
            )
            .child(
                item_row("ed-ctx-select-all", "Select All", "⌘A", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.active_tab()
                            .editor_state
                            .update(cx, |ed, cx| ed.focus(window, cx));
                        window.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx);
                        cx.notify();
                    },
                )),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                item_row("ed-ctx-format", "Format SQL", "⌘⌥L", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.format_active_sql(window, cx);
                    },
                )),
            )
            .child(
                item_row("ed-ctx-goto-def", "Go to Definition", "F12", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.go_to_definition_at_cursor(window, cx);
                    },
                )),
            )
            .child(
                item_row("ed-ctx-find-usages", "Find Usages", "", cx).on_click(cx.listener(
                    |ws, _, _, cx| {
                        ws.editor_context_menu = None;
                        ws.find_usages_at_cursor(cx);
                    },
                )),
            )
            .child(
                item_row("ed-ctx-expand", "Expand SELECT *", "", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.refactor_expand_select_star(window, cx);
                    },
                )),
            )
            .child(
                item_row("ed-ctx-qualify", "Qualify Columns", "", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.refactor_qualify_columns(window, cx);
                    },
                )),
            )
            .child(
                item_row("ed-ctx-cte", "Extract Subquery to CTE", "", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.refactor_extract_cte(window, cx);
                    },
                )),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                item_row("ed-ctx-save", "Save SQL Script", "⌘S", cx).on_click(cx.listener(
                    |ws, _, window, cx| {
                        ws.editor_context_menu = None;
                        ws.save_active_tab_script(window, cx);
                    },
                )),
            );

        div()
            .id("editor-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.editor_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.editor_context_menu = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn render_tab_context_menu(
        &self,
        tab_id: Uuid,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some((tab_idx, tab)) = self.tabs.iter().enumerate().find(|(_, t)| t.id == tab_id)
        else {
            return div().id("tab-ctx-empty");
        };
        let conn_id = tab.connection_id;
        let conn_tabs: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.connection_id == conn_id)
            .map(|(i, _)| i)
            .collect();
        let can_close = conn_tabs.len() > 1;
        let has_right = conn_tabs.iter().any(|&i| i > tab_idx);

        let menu_solid_bg = if matches!(cx.theme().mode, gpui_kit::component::ThemeMode::Light) {
            rgb(0xffffff)
        } else {
            rgb(0x2b2d30)
        };

        let mut menu = v_flex()
            .id("tab-ctx-card")
            .absolute()
            .left(pos.x)
            .top(pos.y)
            .w(px(210.))
            .py_1()
            .rounded_md()
            .bg(menu_solid_bg)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .id("tab-ctx-rename")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.tab_context_menu = None;
                        ws.start_rename_tab(tab_id, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("✎ Rename Tab"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child("2× Click"),
                    ),
            )
            .child(
                h_flex()
                    .id("tab-ctx-duplicate")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.tab_context_menu = None;
                        ws.duplicate_tab(tab_id, window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⧉ Duplicate Tab"),
                    ),
            )
            .child(
                h_flex()
                    .id("tab-ctx-new")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, window, cx| {
                        ws.tab_context_menu = None;
                        ws.new_console_tab(window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("+ New SQL Console"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(cx.theme().muted_foreground)
                            .child("⌘T"),
                    ),
            );

        if can_close {
            menu = menu
                .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
                .child(
                    h_flex()
                        .id("tab-ctx-close")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.tab_context_menu = None;
                            ws.close_tab(tab_idx, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("✕ Close Tab"),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child("⌘W"),
                        ),
                )
                .child(
                    h_flex()
                        .id("tab-ctx-close-others")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.tab_context_menu = None;
                            ws.close_other_tabs(tab_id, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Close Other Tabs"),
                        ),
                );
            if has_right {
                menu = menu.child(
                    h_flex()
                        .id("tab-ctx-close-right")
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.tab_context_menu = None;
                            ws.close_tabs_to_right(tab_id, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Close Tabs to the Right"),
                        ),
                );
            }
        }

        div()
            .id("tab-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn delete_history_entry(&mut self, entry_id: i64, cx: &mut Context<Self>) {
        let _ = self.store.delete_history_entry(entry_id);
        self.history_entries.retain(|e| e.id != entry_id);
        if self
            .history_detail_entry
            .as_ref()
            .is_some_and(|e| e.id == entry_id)
        {
            self.history_detail_entry = None;
        }
        self.status_notice = Some("Deleted query history entry".to_string());
        cx.notify();
    }

    fn open_history_detail_modal(
        &mut self,
        entry: QueryHistoryEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_modals();
        let sql = entry.sql.clone();
        self.history_detail_editor.update(cx, |ed, cx| {
            ed.set_value(sql, window, cx);
        });
        self.history_detail_entry = Some(entry);
        cx.notify();
    }

    fn render_history_context_menu(
        &self,
        entry_id: i64,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(entry) = self
            .history_entries
            .iter()
            .find(|e| e.id == entry_id)
            .cloned()
        else {
            return div().id("hist-ctx-empty");
        };
        let sql_open = entry.sql.clone();
        let sql_copy = entry.sql.clone();
        let entry_for_details = entry.clone();

        let menu_solid_bg = if matches!(cx.theme().mode, gpui_kit::component::ThemeMode::Light) {
            rgb(0xffffff)
        } else {
            rgb(0x2b2d30)
        };

        let menu = v_flex()
            .id("hist-ctx-card")
            .absolute()
            .left(pos.x)
            .top(pos.y)
            .w(px(210.))
            .py_1()
            .rounded_md()
            .bg(menu_solid_bg)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .id("hist-ctx-open-console")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.history_context_menu = None;
                        ws.open_sql_in_new_tab("history_query.sql", sql_open.clone(), window, cx);
                        ws.bottom_tab = BottomTab::Output;
                        ws.status_notice =
                            Some("Opened history query in a new SQL console".to_string());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("↗ Open in New Console"),
                    ),
            )
            .child(
                h_flex()
                    .id("hist-ctx-details")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.history_context_menu = None;
                        ws.open_history_detail_modal(entry_for_details.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("ⓘ Show Details / Console Log..."),
                    ),
            )
            .child(
                h_flex()
                    .id("hist-ctx-copy")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.history_context_menu = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(sql_copy.clone()));
                        ws.status_notice = Some("Copied query SQL to clipboard".to_string());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("⎘ Copy SQL"),
                    ),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("hist-ctx-delete")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.history_context_menu = None;
                        ws.delete_history_entry(entry_id, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child("✕ Delete Entry"),
                    ),
            );

        div()
            .id("hist-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.history_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.history_context_menu = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn render_history_detail_modal(
        &self,
        entry: &QueryHistoryEntry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entry_id = entry.id;
        let sql_open = entry.sql.clone();
        let sql_copy = entry.sql.clone();
        let console_log = if entry.succeeded {
            format!(
                "[OK] Executed on {} ({})\nTimestamp: {}\nDuration:  {} ms\nRows:      {}",
                entry.connection_name,
                entry.engine.display_name(),
                entry.executed_at,
                entry.elapsed_ms,
                entry.row_count.unwrap_or(0)
            )
        } else {
            format!(
                "[ERROR] Execution failed on {} ({})\nTimestamp: {}\nDuration:  {} ms\n\nError Log:\n{}",
                entry.connection_name,
                entry.engine.display_name(),
                entry.executed_at,
                entry.elapsed_ms,
                entry
                    .error_message
                    .as_deref()
                    .unwrap_or("Unknown execution error")
            )
        };

        v_flex()
            .id("hist-detail-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(render_engine_icon(entry.engine, 16.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if entry.succeeded {
                                cx.theme().muted_foreground
                            } else {
                                cx.theme().danger
                            })
                            .child(format!(
                                "{} · {} · {} ms · {}",
                                entry.engine.display_name(),
                                entry.executed_at,
                                entry.elapsed_ms,
                                if entry.succeeded {
                                    format!("{} rows", entry.row_count.unwrap_or(0))
                                } else {
                                    "FAILED".to_string()
                                }
                            )),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .p_4()
                    .gap_2p5()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("SQL QUERY"),
                    )
                    .child(
                        div().flex_1().w_full().overflow_hidden().child(
                            Editor::new(&self.history_detail_editor)
                                .readonly(true)
                                .bordered(true)
                                .h(relative(1.)),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child("CONSOLE LOG"),
                    )
                    .child({
                        let tokens = DataGripTokens::for_theme(cx);
                        div()
                            .id("hist-detail-log-box")
                            .w_full()
                            .h(px(120.))
                            .p_2p5()
                            .rounded_md()
                            .bg(if entry.succeeded {
                                cx.theme().sidebar
                            } else {
                                tokens.error_bg
                            })
                            .border_1()
                            .border_color(if entry.succeeded {
                                cx.theme().border
                            } else {
                                tokens.error_border
                            })
                            .overflow_y_scroll()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .text_color(if entry.succeeded {
                                cx.theme().foreground
                            } else {
                                tokens.error_fg
                            })
                            .child(console_log)
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("hist-detail-delete")
                            .danger()
                            .small()
                            .label("Delete Entry")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.delete_history_entry(entry_id, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("hist-detail-copy")
                                    .secondary()
                                    .small()
                                    .label("Copy SQL")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            sql_copy.clone(),
                                        ));
                                        ws.status_notice =
                                            Some("Copied query SQL to clipboard".into());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hist-detail-open-console")
                                    .primary()
                                    .small()
                                    .label("Open in New Console")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.history_detail_entry = None;
                                        ws.open_sql_in_new_tab(
                                            "history_query.sql",
                                            sql_open.clone(),
                                            window,
                                            cx,
                                        );
                                        ws.bottom_tab = BottomTab::Output;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    fn render_results_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let tab = self.active_tab();
        let is_table_tab = tab.kind == TabKind::TableViewer;
        let has_pending = tab.pending_edits_count() > 0;
        let active_is_explain = tab.active_explain().is_some();

        let header_summary = if tab.is_running {
            "Executing...".to_string()
        } else if let Some(plan) = tab.active_explain() {
            let time_part = plan
                .total_time_ms
                .map(|ms| format!(" · {ms:.2} ms"))
                .unwrap_or_default();
            let explain_plans: Vec<_> = tab
                .results
                .iter()
                .filter_map(|r| match &r.content {
                    OutputContent::Explain(p) => Some(p),
                    _ => None,
                })
                .collect();
            let cmp_part = if explain_plans.len() >= 2 {
                let cmp = compare_explain_plans(
                    explain_plans[explain_plans.len() - 2],
                    explain_plans[explain_plans.len() - 1],
                );
                format!(" · Δ {}", cmp.summary)
            } else {
                String::new()
            };
            format!(
                "{} node(s) · {} bottleneck(s){time_part}{cmp_part}",
                plan.node_count(),
                plan.bottleneck_count()
            )
        } else if let Some(res) = tab.active_result() {
            if let Some(affected) = res.rows_affected {
                format!("{affected} row(s) affected · {} ms", res.elapsed_ms)
            } else {
                format!(
                    "{} rows × {} cols · {} ms",
                    res.rows.len(),
                    res.columns.len(),
                    res.elapsed_ms
                )
            }
        } else {
            "No results yet".to_string()
        };

        let mut bottom_tabs = h_flex().h_full().items_center().overflow_hidden();
        if tab.results.is_empty() {
            let sel = self.bottom_tab == BottomTab::Output;
            bottom_tabs = bottom_tabs.child(
                h_flex()
                    .id("tab-results-empty")
                    .h_full()
                    .px_2p5()
                    .items_center()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if sel {
                        tokens.tab_underline
                    } else {
                        cx.theme().transparent
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.bottom_tab = BottomTab::Output;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if sel {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if sel {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().tab_foreground
                            })
                            .child("Results"),
                    ),
            );
        } else {
            for (ridx, stmt_res) in tab.results.iter().enumerate() {
                let is_selected =
                    self.bottom_tab == BottomTab::Output && tab.active_result_idx == ridx;
                let is_pinned = stmt_res.pinned;
                let is_explain = stmt_res.is_explain();
                let tab_label = match stmt_res.query_result() {
                    Some(qres) if !qres.columns.is_empty() => {
                        format!("{} ({})", stmt_res.label, qres.rows.len())
                    }
                    _ => stmt_res.label.clone(),
                };
                let item_id = stmt_res.id;

                bottom_tabs = bottom_tabs
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("res-tab-{item_id}")))
                            .h_full()
                            .px_2p5()
                            .gap_1p5()
                            .items_center()
                            .cursor_pointer()
                            .bg(if is_selected {
                                cx.theme().tab_active
                            } else {
                                cx.theme().transparent
                            })
                            .border_b_2()
                            .border_color(if is_selected {
                                tokens.tab_underline
                            } else {
                                cx.theme().transparent
                            })
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.bottom_tab = BottomTab::Output;
                                ws.active_tab_mut().active_result_idx = ridx;
                                ws.active_tab_mut().sync_editable_table_from_active_result();
                                ws.active_tab().sync_active_result_to_table(cx);
                                cx.notify();
                            }))
                            .when(is_explain, |el| {
                                el.child(render_ui_icon(UiIcon::Explain, 11., cx.theme().warning))
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(if is_selected {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_selected {
                                        cx.theme().tab_active_foreground
                                    } else {
                                        cx.theme().tab_foreground
                                    })
                                    .child(tab_label),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("pin-res-{item_id}")))
                                    .p_0p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .when(!is_pinned, |el| el.opacity(0.4))
                                    .hover(|s| s.opacity(1.0).bg(cx.theme().secondary))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |ws, _, _, cx| {
                                            if let Some(pinned) =
                                                ws.active_tab_mut().toggle_pin_result(ridx)
                                            {
                                                ws.status_notice = Some(if pinned {
                                                    "Pinned result tab (preserved across new runs)"
                                                        .into()
                                                } else {
                                                    "Unpinned result tab".into()
                                                });
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(render_ui_icon(
                                        if is_pinned {
                                            UiIcon::PinFilled
                                        } else {
                                            UiIcon::Pin
                                        },
                                        11.,
                                        if is_pinned {
                                            cx.theme().primary
                                        } else {
                                            cx.theme().muted_foreground
                                        },
                                    )),
                            )
                            .when(!is_pinned, |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!("close-res-{item_id}")))
                                        .px_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .hover(|s| {
                                            s.text_color(cx.theme().foreground)
                                                .bg(cx.theme().secondary)
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |ws, _, _, cx| {
                                                ws.active_tab_mut().close_result_tab(ridx);
                                                ws.active_tab().sync_active_result_to_table(cx);
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child("×"),
                                )
                            }),
                    )
                    .child(jb_tab_divider(cx));
            }
        }

        let any_running_for_conn = self
            .tabs
            .iter()
            .any(|t| t.connection_id == self.active_connection_id && t.is_running);
        let hist_selected = self.bottom_tab == BottomTab::History;
        let audit_selected = self.bottom_tab == BottomTab::AuditLog;

        bottom_tabs = bottom_tabs
            .child(jb_hairline_v(cx))
            .child(
                h_flex()
                    .id("tab-history")
                    .h_full()
                    .px_2p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .bg(if hist_selected {
                        cx.theme().tab_active
                    } else {
                        cx.theme().transparent
                    })
                    .border_b_2()
                    .border_color(if hist_selected {
                        tokens.tab_underline
                    } else {
                        cx.theme().transparent
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.bottom_tab = BottomTab::History;
                        ws.reload_history(cx);
                    }))
                    .when(any_running_for_conn, |row| {
                        row.child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(tokens.run_green),
                        )
                    })
                    .child(render_ui_icon(
                        UiIcon::History,
                        12.,
                        if hist_selected {
                            cx.theme().primary
                        } else {
                            cx.theme().muted_foreground
                        },
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if hist_selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if hist_selected {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().tab_foreground
                            })
                            .child(format!("History ({})", self.history_entries.len())),
                    ),
            )
            .child(
                h_flex()
                    .id("tab-audit-log")
                    .h_full()
                    .px_2p5()
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .bg(if audit_selected {
                        cx.theme().tab_active
                    } else {
                        cx.theme().transparent
                    })
                    .border_b_2()
                    .border_color(if audit_selected {
                        tokens.tab_underline
                    } else {
                        cx.theme().transparent
                    })
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.bottom_tab = BottomTab::AuditLog;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if audit_selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if audit_selected {
                                cx.theme().tab_active_foreground
                            } else {
                                cx.theme().tab_foreground
                            })
                            .child(format!("SQL Log ({})", self.audit_log.len())),
                    ),
            );

        let body: AnyElement = match self.bottom_tab {
            BottomTab::History => self.render_history_view(cx),
            BottomTab::AuditLog => self.render_audit_log_view(cx),
            BottomTab::Output => {
                if !tab.live_messages.is_empty()
                    && (tab.is_running || (tab.last_error.is_none() && tab.results.is_empty()))
                {
                    let all_logs = tab.live_messages.join("\n");
                    let msg_count = tab.live_messages.len();
                    let is_live = tab.is_running;
                    let elapsed_suffix = tab
                        .running_query
                        .as_ref()
                        .map(|rq| format!(" · {:.1}s", rq.started_at.elapsed().as_secs_f32()))
                        .unwrap_or_default();
                    let title = if is_live {
                        format!(
                            "● Live Server Output ({msg_count} {}{elapsed_suffix})",
                            if msg_count == 1 {
                                "message"
                            } else {
                                "messages"
                            }
                        )
                    } else {
                        format!(
                            "Server Output (Stopped · {msg_count} {})",
                            if msg_count == 1 {
                                "message"
                            } else {
                                "messages"
                            }
                        )
                    };
                    let mut lines = v_flex().w_full().gap_1();
                    for (idx, msg) in tab.live_messages.iter().enumerate() {
                        let is_warn = msg.starts_with("[WARNING]");
                        let line_color = if is_warn {
                            cx.theme().warning_foreground
                        } else {
                            cx.theme().foreground
                        };
                        lines = lines.child(
                            div()
                                .id(SharedString::from(format!("live-srv-msg-{idx}")))
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .text_color(line_color)
                                .child(msg.clone()),
                        );
                    }
                    div()
                        .id("live-server-output-scroll")
                        .size_full()
                        .p_3()
                        .overflow_y_scroll()
                        .child(
                            v_flex()
                                .w_full()
                                .gap_2()
                                .p_3()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(if is_live {
                                                    cx.theme().primary
                                                } else {
                                                    cx.theme().foreground
                                                })
                                                .child(title),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1p5()
                                                .items_center()
                                                .when(is_live, |bar| {
                                                    bar.child(
                                                        Button::new("live-stop-query")
                                                            .danger()
                                                            .xsmall()
                                                            .label("■ Stop")
                                                            .on_click(cx.listener(
                                                                |ws, _, _, cx| {
                                                                    ws.cancel_active_query(cx);
                                                                },
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    Button::new("copy-live-server-output")
                                                        .secondary()
                                                        .xsmall()
                                                        .label("Copy Log")
                                                        .on_click(cx.listener(
                                                            move |ws, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        all_logs.clone(),
                                                                    ),
                                                                );
                                                                ws.status_notice = Some(
                                                                    "Copied server output to clipboard"
                                                                        .to_string(),
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                .child(lines),
                        )
                        .into_any_element()
                } else if let Some(err) = &tab.last_error {
                    let tokens = DataGripTokens::for_theme(cx);
                    div()
                        .id("results-error-scroll")
                        .size_full()
                        .p_4()
                        .overflow_y_scroll()
                        .child(
                            v_flex()
                                .p_3p5()
                                .gap_2()
                                .rounded_md()
                                .bg(tokens.error_bg)
                                .border_1()
                                .border_color(tokens.error_border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(tokens.error_title)
                                                .child("SQL / Connection Error"),
                                        )
                                        .child(
                                            Button::new("err-reconnect")
                                                .secondary()
                                                .xsmall()
                                                .label("↻ Reconnect")
                                                .on_click(cx.listener(|ws, _, window, cx| {
                                                    ws.reconnect_active_connection(window, cx);
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .text_xs()
                                        .text_color(tokens.error_fg)
                                        .child(err.clone()),
                                ),
                        )
                        .into_any_element()
                } else if let Some(plan) = tab.active_explain() {
                    render_explain_plan(plan, cx)
                } else {
                    let main_grid: AnyElement = if let Some(res) = tab.active_result() {
                        if res.columns.is_empty() {
                            let summary = res
                                .rows_affected
                                .map(|n| {
                                    format!(
                                        "Command completed cleanly ({n} rows affected · {} ms).",
                                        res.elapsed_ms
                                    )
                                })
                                .unwrap_or_else(|| {
                                    format!("Query returned no columns ({} ms).", res.elapsed_ms)
                                });
                            if res.messages.is_empty() {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(summary)
                                    .into_any_element()
                            } else {
                                let all_logs = res.messages.join("\n");
                                let msg_count = res.messages.len();
                                let mut lines = v_flex().w_full().gap_1();
                                for (idx, msg) in res.messages.iter().enumerate() {
                                    let is_warn = msg.starts_with("[WARNING]");
                                    let line_color = if is_warn {
                                        cx.theme().warning_foreground
                                    } else {
                                        cx.theme().foreground
                                    };
                                    lines = lines.child(
                                        div()
                                            .id(SharedString::from(format!("srv-msg-{idx}")))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_xs()
                                            .text_color(line_color)
                                            .child(msg.clone()),
                                    );
                                }
                                div()
                                    .id("server-output-scroll")
                                    .size_full()
                                    .p_3()
                                    .overflow_y_scroll()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap_2()
                                            .p_3()
                                            .rounded_md()
                                            .bg(cx.theme().sidebar)
                                            .border_1()
                                            .border_color(cx.theme().border)
                                            .child(
                                                h_flex()
                                                    .justify_between()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(cx.theme().foreground)
                                                            .child(format!(
                                                                "Server Output ({msg_count} {})",
                                                                if msg_count == 1 {
                                                                    "message"
                                                                } else {
                                                                    "messages"
                                                                }
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("copy-server-output")
                                                            .secondary()
                                                            .xsmall()
                                                            .label("Copy Log")
                                                            .on_click(cx.listener(
                                                                move |ws, _, _, cx| {
                                                                    cx.write_to_clipboard(
                                                                        ClipboardItem::new_string(
                                                                            all_logs.clone(),
                                                                        ),
                                                                    );
                                                                    ws.status_notice = Some(
                                                                        "Copied server output to clipboard"
                                                                            .to_string(),
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .child(lines)
                                            .child(
                                                div()
                                                    .pt_1()
                                                    .border_t_1()
                                                    .border_color(cx.theme().border)
                                                    .text_size(px(11.))
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(summary),
                                            ),
                                    )
                                    .into_any_element()
                            }
                        } else if self.show_chart_view {
                            if let Some(series) = extract_chart_series(res, self.chart_y_col, 40) {
                                let mut kind_bar = h_flex().gap_1().items_center();
                                for &kind in ChartKind::ALL {
                                    let active = self.chart_kind == kind;
                                    kind_bar =
                                        kind_bar.child(
                                            Button::new(SharedString::from(format!(
                                                "chart-kind-{}",
                                                kind.label()
                                            )))
                                            .xsmall()
                                            .with_variant(if active {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Secondary
                                            })
                                            .label(kind.label())
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.chart_kind = kind;
                                                cx.notify();
                                            })),
                                        );
                                }
                                let mut y_bar = h_flex().gap_1().items_center();
                                for (col_ix, col_name) in series.numeric_columns.iter().take(6) {
                                    let ci = *col_ix;
                                    let active = series.y_col_ix == ci;
                                    y_bar = y_bar.child(
                                        Button::new(SharedString::from(format!("chart-y-{ci}")))
                                            .xsmall()
                                            .with_variant(if active {
                                                ButtonVariant::Primary
                                            } else {
                                                ButtonVariant::Ghost
                                            })
                                            .label(col_name.clone())
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                ws.chart_y_col = Some(ci);
                                                cx.notify();
                                            })),
                                    );
                                }
                                v_flex()
                                    .size_full()
                                    .overflow_hidden()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .px_3()
                                            .py_1p5()
                                            .justify_between()
                                            .items_center()
                                            .bg(cx.theme().sidebar)
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(kind_bar)
                                                    .child(
                                                        div()
                                                            .w(px(1.))
                                                            .h(px(14.))
                                                            .bg(cx.theme().border),
                                                    )
                                                    .child(y_bar),
                                            )
                                            .child(
                                                Button::new("chart-export-svg")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("↓ Export SVG")
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.export_active_chart_svg(window, cx);
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div().flex_1().w_full().overflow_hidden().child(
                                            render_chart_canvas(&series, self.chart_kind, cx),
                                        ),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("No numeric columns found in this result set to plot a chart.")
                                    .into_any_element()
                            }
                        } else {
                            let mut dt =
                                DataTable::new(&tab.table_state).stripe(true).bordered(true);
                            if self.compact_rows && self.grid_font_size < 15.0 {
                                dt = dt.small();
                            } else if !self.compact_rows && self.grid_font_size >= 15.0 {
                                dt = dt.large();
                            }
                            let grid_box = div()
                                .flex_1()
                                .w_full()
                                .overflow_hidden()
                                .key_context("ResultsGrid")
                                .track_focus(&self.results_focus_handle)
                                .child(dt);
                            if res.messages.is_empty() {
                                grid_box.size_full().into_any_element()
                            } else {
                                let all_logs = res.messages.join("\n");
                                let mut banner_lines = v_flex().flex_1().gap_0p5();
                                for (idx, msg) in res.messages.iter().enumerate() {
                                    banner_lines = banner_lines.child(
                                        div()
                                            .id(SharedString::from(format!("grid-srv-msg-{idx}")))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(cx.theme().foreground)
                                            .child(msg.clone()),
                                    );
                                }
                                v_flex()
                                    .size_full()
                                    .overflow_hidden()
                                    .child(
                                        h_flex()
                                            .id("grid-server-output-banner")
                                            .w_full()
                                            .max_h(px(96.))
                                            .overflow_y_scroll()
                                            .px_3()
                                            .py_1p5()
                                            .gap_2()
                                            .items_start()
                                            .justify_between()
                                            .bg(cx.theme().sidebar)
                                            .border_b_1()
                                            .border_color(cx.theme().border)
                                            .child(banner_lines)
                                            .child(
                                                Button::new("copy-grid-server-output")
                                                    .secondary()
                                                    .xsmall()
                                                    .label("Copy Log")
                                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                all_logs.clone(),
                                                            ),
                                                        );
                                                        ws.status_notice = Some(
                                                            "Copied server output to clipboard"
                                                                .to_string(),
                                                        );
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(grid_box)
                                    .into_any_element()
                            }
                        }
                    } else {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Press ⌘↵ to run statement · ⌘⇧↵ to run script · ⌘E to EXPLAIN")
                            .into_any_element()
                    };

                    h_flex()
                        .size_full()
                        .overflow_hidden()
                        .child(div().flex_1().h_full().overflow_hidden().child(main_grid))
                        .when(self.show_inspector, |row| {
                            row.child(self.render_cell_inspector(cx))
                        })
                        .into_any_element()
                }
            }
        };

        let is_output_query = self.bottom_tab == BottomTab::Output && !active_is_explain;
        let editable = is_output_query && self.is_active_tab_editable();
        let pending_count = tab.pending_edits_count();
        let has_rows = is_output_query && tab.active_result().is_some_and(|r| !r.rows.is_empty());
        let active_page: Option<ResultPageInfo> =
            if is_output_query && tab.active_result().is_some_and(|r| !r.columns.is_empty()) {
                tab.active_statement_result()
                    .and_then(StatementResult::page_info)
            } else {
                None
            };
        let (sel_count, sel_summary, sel_stats_bar, is_transposed, hidden_cols) = {
            let tbl = tab.table_state.read(cx);
            let del = tbl.delegate();
            let sel = del.selection();
            let stats =
                CellSelectionStats::compute(del.current_result(), sel).map(|s| s.format_bar());
            (
                sel.cell_count(),
                sel.summary(),
                stats,
                del.is_transposed(),
                del.hidden_col_count(),
            )
        };
        let selected_row_deleted = tab.selected_cell.is_some_and(|(r, _)| {
            tab.changeset
                .as_ref()
                .is_some_and(|cs| cs.deleted_rows.contains_key(&r))
        });

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .h(px(32.))
                    .pr_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().tab_bar)
                    .border_t_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(bottom_tabs)
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .when(editable, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "res-add-row",
                                        UiIcon::Plus,
                                        13.,
                                        false,
                                        None,
                                        "Insert New Row",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.open_insert_modal(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-edit-cell",
                                        UiIcon::Edit,
                                        13.,
                                        false,
                                        None,
                                        "Edit Selected Cell",
                                        Some("↵"),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            if ws.active_tab().selected_cell.is_none() {
                                                if ws.active_tab().active_result().is_some_and(
                                                    |r| !r.rows.is_empty() && !r.columns.is_empty(),
                                                ) {
                                                    ws.active_tab_mut().selected_cell =
                                                        Some((0, 0));
                                                } else {
                                                    ws.status_notice = Some(
                                                        "Select a cell in the results grid to edit"
                                                            .into(),
                                                    );
                                                    cx.notify();
                                                    return;
                                                }
                                            }
                                            ws.open_inspector_focused(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-del-row",
                                        UiIcon::Minus,
                                        13.,
                                        selected_row_deleted,
                                        if selected_row_deleted {
                                            Some(tokens.stop_red)
                                        } else {
                                            None
                                        },
                                        if selected_row_deleted {
                                            "Undo Row Delete"
                                        } else {
                                            "Delete Selected Row"
                                        },
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            if ws.active_tab().selected_cell.is_none() {
                                                ws.status_notice = Some(
                                                "Click a row in the results grid first to delete it"
                                                    .into(),
                                            );
                                                cx.notify();
                                                return;
                                            }
                                            ws.toggle_delete_selected_row(cx);
                                        },
                                    )),
                                )
                                .when(pending_count > 0, |r| {
                                    r.child(
                                        h_flex()
                                            .id("res-apply-btn")
                                            .h(px(22.))
                                            .px_2()
                                            .gap_1()
                                            .items_center()
                                            .rounded_sm()
                                            .cursor_pointer()
                                            .bg(cx.theme().primary)
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(cx.theme().primary_foreground)
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.commit_pending_edits(window, cx);
                                            }))
                                            .child(render_ui_icon(
                                                UiIcon::Upload,
                                                12.,
                                                cx.theme().primary_foreground,
                                            ))
                                            .child(if self.is_committing {
                                                "Applying...".to_string()
                                            } else {
                                                format!("Apply ({pending_count})")
                                            }),
                                    )
                                    .child(
                                        Button::new("res-preview-sql-btn")
                                            .ghost()
                                            .xsmall()
                                            .label("SQL")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.open_diff_modal(window, cx);
                                            })),
                                    )
                                    .child(
                                        jb_icon_btn(
                                            "res-revert-btn",
                                            UiIcon::Rollback,
                                            13.,
                                            false,
                                            Some(tokens.stop_red),
                                            "Revert Pending Changes",
                                            None,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|ws, _, window, cx| {
                                                ws.discard_pending_edits(window, cx);
                                            }),
                                        ),
                                    )
                                })
                                .child(jb_hairline_v(cx))
                            })
                            .when(has_rows, |row| {
                                row.when_some(
                                    (sel_count > 1).then_some(sel_summary).flatten(),
                                    |r, badge| {
                                        r.child(
                                            Button::new("res-sel-clear")
                                                .secondary()
                                                .xsmall()
                                                .label(format!("{badge} ×"))
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.clear_grid_selection(cx);
                                                })),
                                        )
                                    },
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-copy-btn",
                                        UiIcon::Copy,
                                        13.,
                                        false,
                                        None,
                                        "Copy Selection",
                                        Some("⌘C"),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.copy_selection_formatted(cx);
                                        },
                                    )),
                                )
                                .child(
                                    div()
                                        .id("res-copy-fmt-trigger")
                                        .h(px(22.))
                                        .px_1p5()
                                        .flex()
                                        .items_center()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .hover(|s| s.bg(cx.theme().list_hover))
                                        .tooltip(|_, cx| {
                                            JbTooltip::build("Data Extractor Format", None, cx)
                                        })
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().secondary_foreground)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                                                if ws.copy_format_menu_pos.is_some() {
                                                    ws.copy_format_menu_pos = None;
                                                } else {
                                                    ws.copy_format_menu_pos = Some(ev.position);
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(format!("{} ▾", self.copy_format.short_label())),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-download-btn",
                                        UiIcon::Download,
                                        13.,
                                        false,
                                        None,
                                        "Export / Download Results",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, window, cx| {
                                            ws.open_export_modal(window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    jb_icon_btn(
                                        "res-chart-toggle-btn",
                                        UiIcon::Chart,
                                        13.,
                                        self.show_chart_view,
                                        None,
                                        "Toggle GPU Charts View",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.show_chart_view = !ws.show_chart_view;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(jb_hairline_v(cx))
                            })
                            .when(tab.is_running, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "res-stop-btn",
                                        UiIcon::Stop,
                                        12.,
                                        false,
                                        Some(tokens.stop_red),
                                        "Stop Running Query",
                                        Some("⌘."),
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.cancel_active_query(cx);
                                        },
                                    )),
                                )
                                .child(jb_hairline_v(cx))
                            })
                            .when_some(active_page, |row, page| {
                                let has_prev = page.has_prev() && !tab.is_running;
                                let has_next = page.has_next() && !tab.is_running;
                                row.child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .h(px(22.))
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .child(
                                            h_flex()
                                                .id("res-pager-prev")
                                                .px_1()
                                                .rounded_sm()
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if has_prev {
                                                    cx.theme().foreground
                                                } else {
                                                    cx.theme().muted_foreground
                                                })
                                                .when(!has_prev, |el| el.opacity(0.32))
                                                .when(has_prev, |el| {
                                                    el.cursor_pointer()
                                                        .hover(|s| s.bg(cx.theme().list_hover))
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.paginate_active_result(
                                                                    -1, window, cx,
                                                                );
                                                            },
                                                        ))
                                                })
                                                .child("◀"),
                                        )
                                        .child(
                                            div()
                                                .px_1()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(cx.theme().foreground)
                                                .child(page.range_label()),
                                        )
                                        .child(
                                            h_flex()
                                                .id("res-pager-next")
                                                .px_1()
                                                .rounded_sm()
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if has_next {
                                                    cx.theme().foreground
                                                } else {
                                                    cx.theme().muted_foreground
                                                })
                                                .when(!has_next, |el| el.opacity(0.32))
                                                .when(has_next, |el| {
                                                    el.cursor_pointer()
                                                        .hover(|s| s.bg(cx.theme().list_hover))
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.paginate_active_result(
                                                                    1, window, cx,
                                                                );
                                                            },
                                                        ))
                                                })
                                                .child("▶"),
                                        ),
                                )
                                .child(jb_hairline_v(cx))
                            })
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(header_summary),
                            )
                            .when(is_output_query && has_rows, |row| {
                                row.child(
                                    jb_icon_btn(
                                        "res-transpose-btn",
                                        UiIcon::Transpose,
                                        13.,
                                        is_transposed,
                                        None,
                                        "Transpose Grid (Rows ↔ Columns)",
                                        None,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.toggle_transpose_active_grid(cx);
                                        },
                                    )),
                                )
                                .when(hidden_cols > 0, |r| {
                                    r.child(
                                        Button::new("res-unhide-cols")
                                            .secondary()
                                            .xsmall()
                                            .label(format!("Show +{hidden_cols} cols"))
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.active_tab().table_state.update(cx, |t, cx| {
                                                    t.delegate_mut().show_all_cols();
                                                    t.refresh(cx);
                                                });
                                                cx.notify();
                                            })),
                                    )
                                })
                            })
                            .child(
                                jb_icon_btn(
                                    "toggle-inspector",
                                    UiIcon::Inspector,
                                    13.,
                                    self.show_inspector,
                                    None,
                                    "Toggle Cell Inspector",
                                    None,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |ws, _, window, cx| {
                                        if ws.show_inspector {
                                            ws.show_inspector = false;
                                            cx.notify();
                                        } else {
                                            ws.open_inspector_focused(window, cx);
                                        }
                                    },
                                )),
                            ),
                    ),
            )
            .when(is_output_query && (is_table_tab || editable), |v| {
                v.child(self.render_table_filter_bar(cx))
            })
            .when(
                is_output_query && self.inline_edit_active && editable,
                |v| v.child(self.render_inline_cell_editor_bar(cx)),
            )
            .when(is_output_query && has_pending, |v| {
                v.child(self.render_pending_changes_bar(cx))
            })
            .child(div().flex_1().w_full().overflow_hidden().child(body))
            .when_some(
                sel_stats_bar.filter(|_| is_output_query),
                |v, stats_text| {
                    v.child(
                        h_flex()
                            .w_full()
                            .h(px(24.))
                            .px_3()
                            .items_center()
                            .justify_between()
                            .bg(cx.theme().sidebar)
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(cx.theme().info)
                                    .child(stats_text),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Press Enter to inline-edit · ⌘C to copy"),
                            ),
                    )
                },
            )
    }

    fn render_calendar_date_picker(
        &self,
        include_time: bool,
        for_inspector: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let year = self.date_picker_year;
        let month = self.date_picker_month;
        let (month_name, first_wd, days_in_month) = calendar_month_grid(year, month);
        let time_str = self.date_picker_time.clone();

        let mut weeks = v_flex().gap_0p5();
        // Weekday header
        weeks = weeks.child(
            h_flex().gap_0p5().children(
                ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
                    .into_iter()
                    .map(|wd| {
                        div()
                            .w(px(26.))
                            .h(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground)
                            .child(wd)
                    }),
            ),
        );

        let mut day_cursor = 1u32;
        for week in 0..6 {
            if day_cursor > days_in_month {
                break;
            }
            let mut row = h_flex().gap_0p5();
            for col in 0..7u32 {
                if (week == 0 && col < first_wd) || day_cursor > days_in_month {
                    row = row.child(div().w(px(26.)).h(px(22.)));
                } else {
                    let d = day_cursor;
                    day_cursor += 1;
                    let t_for_day = time_str.clone();
                    row = row.child(
                        h_flex()
                            .id(SharedString::from(format!(
                                "cal-{}-{year}-{month}-{d}",
                                if for_inspector { "insp" } else { "inl" }
                            )))
                            .w(px(26.))
                            .h(px(22.))
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(cx.theme().primary)
                                    .text_color(cx.theme().primary_foreground)
                            })
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                let formatted = if include_time {
                                    format!("{year:04}-{month:02}-{d:02} {t_for_day}")
                                } else {
                                    format!("{year:04}-{month:02}-{d:02}")
                                };
                                ws.apply_picked_date_value(formatted, for_inspector, window, cx);
                            }))
                            .child(format!("{d}")),
                    );
                }
            }
            weeks = weeks.child(row);
        }

        let solid_bg = if matches!(cx.theme().mode, gpui_kit::component::ThemeMode::Light) {
            rgb(0xffffff)
        } else {
            rgb(0x2b2d30)
        };

        v_flex()
            .w(px(206.))
            .p_2()
            .gap_1p5()
            .rounded_md()
            .bg(solid_bg)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new(SharedString::from(format!(
                            "cal-prev-{}",
                            if for_inspector { "insp" } else { "inl" }
                        )))
                        .ghost()
                        .xsmall()
                        .label("◀")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.date_picker_month <= 1 {
                                ws.date_picker_month = 12;
                                ws.date_picker_year -= 1;
                            } else {
                                ws.date_picker_month -= 1;
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child(format!("{month_name} {year}")),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "cal-next-{}",
                            if for_inspector { "insp" } else { "inl" }
                        )))
                        .ghost()
                        .xsmall()
                        .label("▶")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            if ws.date_picker_month >= 12 {
                                ws.date_picker_month = 1;
                                ws.date_picker_year += 1;
                            } else {
                                ws.date_picker_month += 1;
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(weeks)
            .when(include_time, |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .pt_1()
                        .gap_1()
                        .items_center()
                        .justify_between()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(cx.theme().muted_foreground)
                                .child("Time:"),
                        )
                        .children(["00:00:00", "12:00:00", "23:59:59"].into_iter().map(|t| {
                            let is_sel = self.date_picker_time == t;
                            Button::new(SharedString::from(format!(
                                "cal-t-{}-{}",
                                if for_inspector { "insp" } else { "inl" },
                                t
                            )))
                            .xsmall()
                            .with_variant(if is_sel {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .label(&t[..5])
                            .on_click(cx.listener(
                                move |ws, _, _, cx| {
                                    ws.date_picker_time = t.to_string();
                                    cx.notify();
                                },
                            ))
                        })),
                )
            })
    }

    fn render_inline_cell_editor_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let spec = self.selected_cell_column_spec();
        let (col_label, data_type, nullable, kind) = spec
            .map(|(n, dt, nu, k)| (n, dt, nu, k))
            .unwrap_or_else(|| {
                (
                    "Cell".to_string(),
                    "text".to_string(),
                    true,
                    ColumnInputKind::Text { max_len: None },
                )
            });
        let row_prefix = self
            .active_tab()
            .selected_cell
            .map(|(r, _)| format!("Row {} · ", r + 1))
            .unwrap_or_default();
        let current_len = self.inline_edit_input.read(cx).value().chars().count();

        v_flex()
            .w_full()
            .bg(cx.theme().primary.opacity(0.08))
            .border_b_1()
            .border_color(cx.theme().primary.opacity(0.45))
            .child(
                h_flex()
                    .w_full()
                    .px_2p5()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().primary)
                                    .child(format!("✎ {row_prefix}{col_label}")),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(cx.theme().secondary)
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if nullable {
                                        data_type.clone()
                                    } else {
                                        format!("{data_type} · NOT NULL")
                                    }),
                            ),
                    )
                    .child(match kind {
                        ColumnInputKind::Boolean => h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .child(
                                Button::new("inline-bool-true")
                                    .primary()
                                    .xsmall()
                                    .label("✓ true")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(true),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("inline-bool-false")
                                    .secondary()
                                    .xsmall()
                                    .label("✕ false")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.stage_direct_typed_cell_value(
                                            CellValue::Bool(false),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .into_any_element(),
                        ColumnInputKind::Date | ColumnInputKind::DateTime => h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.inline_edit_input).xsmall()),
                            )
                            .child(
                                Button::new("inline-date-picker-btn")
                                    .secondary()
                                    .xsmall()
                                    .label("📅 Calendar")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.date_picker_open = !ws.date_picker_open;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                        ColumnInputKind::Text {
                            max_len: Some(limit),
                        } => h_flex()
                            .flex_1()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.inline_edit_input).xsmall()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if current_len > limit {
                                        cx.theme().danger
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(format!("{current_len}/{limit}")),
                            )
                            .into_any_element(),
                        _ => div()
                            .flex_1()
                            .child(Input::new(&self.inline_edit_input).xsmall())
                            .into_any_element(),
                    })
                    .when(kind != ColumnInputKind::Boolean, |row| {
                        row.child(
                            Button::new("inline-edit-stage")
                                .primary()
                                .xsmall()
                                .label("Stage (↵)")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.commit_inline_cell_edit(false, window, cx);
                                })),
                        )
                    })
                    .when(nullable, |row| {
                        row.child(
                            Button::new("inline-edit-null")
                                .secondary()
                                .xsmall()
                                .label("Set NULL")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.commit_inline_cell_edit(true, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("inline-edit-cancel")
                            .ghost()
                            .xsmall()
                            .label("Esc")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.inline_edit_active = false;
                                ws.cell_edit_error = None;
                                ws.date_picker_open = false;
                                ws.results_focus_handle.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .when(
                self.date_picker_open
                    && matches!(kind, ColumnInputKind::Date | ColumnInputKind::DateTime),
                |col| {
                    col.child(
                        div()
                            .px_2p5()
                            .pb_2()
                            .child(self.render_calendar_date_picker(
                                kind == ColumnInputKind::DateTime,
                                false,
                                cx,
                            )),
                    )
                },
            )
            .when_some(self.cell_edit_error.clone(), |col, err| {
                let tokens = DataGripTokens::for_theme(cx);
                col.child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .bg(tokens.error_bg)
                        .border_t_1()
                        .border_color(tokens.error_border)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.error_fg)
                        .child(format!("⚠ {err}")),
                )
            })
    }

    fn render_params_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut fields = v_flex().w_full().gap_2();
        for (name, inp) in &self.param_inputs {
            fields = fields.child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(130.))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().info)
                            .truncate()
                            .child(format!(":{name}")),
                    )
                    .child(div().flex_1().child(Input::new(inp).small())),
            );
        }

        let card = v_flex()
            .id("params-modal-card")
            .size_full()
            .justify_between()
            .bg(cx.theme().popover)
            .overflow_hidden()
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
                            .child("Bind parameter values (numbers, NULL, or text auto-quoted)"),
                    ),
            )
            .child(v_flex().w_full().p_4().gap_2p5().child(fields))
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
                        Button::new("cancel-params")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_params_modal = false;
                                ws.pending_param_statements.clear();
                                ws.param_inputs.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("run-with-params")
                            .primary()
                            .small()
                            .label("▶ Execute Query")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.submit_query_params_and_run(cx);
                            })),
                    ),
            );

        card
    }

    fn render_copy_format_menu(
        &self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_w = px(230.);
        let menu_left = (pos.x - menu_w + px(40.)).max(px(12.));
        let menu_top = (pos.y + px(12.)).min(px(500.));

        let mut menu = v_flex()
            .id("copy-fmt-menu-card")
            .absolute()
            .left(menu_left)
            .top(menu_top)
            .w(menu_w)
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
                    .child("COPY FORMAT (EXTRACTOR)"),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));

        for &fmt in DataExtractorFormat::ALL {
            let is_active = self.copy_format == fmt;
            menu = menu.child(
                h_flex()
                    .id(SharedString::from(format!("copy-fmt-opt-{}", fmt.id())))
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(is_active, |el| el.bg(cx.theme().sidebar_accent))
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_copy_format(fmt, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(cx.theme().foreground)
                            .child(fmt.label()),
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

        menu = menu
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border))
            .child(
                h_flex()
                    .id("copy-fmt-toggle-hdr")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.copy_include_headers = !ws.copy_include_headers;
                        cx.notify();
                    }))
                    .child(div().text_xs().text_color(cx.theme().foreground).child(
                        if self.copy_include_headers {
                            "☑ Include Column Headers"
                        } else {
                            "☐ Include Column Headers"
                        },
                    )),
            )
            .child(
                h_flex()
                    .id("copy-fmt-select-all")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.copy_format_menu_pos = None;
                        ws.select_all_grid_cells(cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("Select All Rows & Columns"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("⌘A"),
                    ),
            );

        div()
            .id("copy-fmt-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.copy_format_menu_pos = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.copy_format_menu_pos = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn render_export_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (total_rows, total_cols, sel_count, sel_summary) = {
            let tbl = self.active_tab().table_state.read(cx);
            let del = tbl.delegate();
            let res = del.current_result();
            let sel = del.selection();
            (
                res.rows.len(),
                res.columns.len(),
                sel.cell_count(),
                sel.summary(),
            )
        };
        let (_, table_name) = self.active_export_table_meta();
        let has_sel = sel_count > 0;
        let can_export_unlimited =
            self.active_driver().is_some() && self.active_unlimited_export_sql(cx).is_some();
        let show_delimiter = self.export_format == DataExtractorFormat::Csv;
        let show_headers_opt = matches!(
            self.export_format,
            DataExtractorFormat::Csv | DataExtractorFormat::Tsv | DataExtractorFormat::Markdown
        );

        let mut format_pills = h_flex().flex_wrap().gap_1p5().items_center();
        for &fmt in DataExtractorFormat::ALL {
            let is_active = !self.export_use_custom_template && self.export_format == fmt;
            format_pills = format_pills.child(
                Button::new(SharedString::from(format!("exp-fmt-{}", fmt.id())))
                    .xsmall()
                    .with_variant(if is_active {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .label(fmt.label())
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.export_use_custom_template = false;
                        ws.export_format = fmt;
                        ws.refresh_export_preview(window, cx);
                        cx.notify();
                    })),
            );
        }
        format_pills = format_pills.child(
            Button::new("exp-fmt-custom-template")
                .xsmall()
                .with_variant(if self.export_use_custom_template {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Secondary
                })
                .label("Custom Template")
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.export_use_custom_template = true;
                    ws.refresh_export_preview(window, cx);
                    cx.notify();
                })),
        );

        let mut delim_pills = h_flex().gap_1().items_center();
        for &delim in CsvDelimiter::ALL {
            let is_active = self.export_delimiter == delim;
            delim_pills = delim_pills.child(
                Button::new(SharedString::from(format!("exp-delim-{}", delim.label())))
                    .xsmall()
                    .with_variant(if is_active {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .label(delim.label())
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.export_delimiter = delim;
                        ws.refresh_export_preview(window, cx);
                        cx.notify();
                    })),
            );
        }

        v_flex()
            .id("export-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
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
                            .child(if self.export_all_no_limit {
                                format!(
                                    "{table_name} · All matching rows (no limit · re-runs query on export) × {total_cols} col(s) · Preview of first 25 loaded rows"
                                )
                            } else {
                                format!(
                                    "{table_name} · {total_rows} loaded row(s) × {total_cols} col(s) · Live preview of first 25 rows"
                                )
                            }),
                    ),
            )
                    .child(
                        v_flex()
                            .w_full()
                            .px_4()
                            .py_3()
                            .gap_2p5()
                            .bg(cx.theme().sidebar)
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("FORMAT"),
                                    )
                                    .child(format_pills),
                            )
                            .when(self.export_use_custom_template, |col| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .gap_1()
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .w(px(160.))
                                                        .child(Input::new(&self.export_tpl_header).small()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .child(Input::new(&self.export_tpl_row).small()),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(140.))
                                                        .child(Input::new(&self.export_tpl_footer).small()),
                                                )
                                                .child(
                                                    Button::new("exp-tpl-refresh")
                                                        .secondary()
                                                        .small()
                                                        .label("Preview")
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("Placeholders: {{col_name}}, {{0}}, {{1}}, {{_row}}"),
                                        ),
                                )
                            })
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child("SCOPE:"),
                                            )
                                            .child(
                                                Button::new("exp-scope-loaded")
                                                    .xsmall()
                                                    .with_variant(
                                                        if !self.export_selected_only
                                                            && !self.export_all_no_limit
                                                        {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        },
                                                    )
                                                    .label(format!("Loaded ({total_rows})"))
                                                    .on_click(cx.listener(|ws, _, window, cx| {
                                                        ws.export_selected_only = false;
                                                        ws.export_all_no_limit = false;
                                                        ws.refresh_export_preview(window, cx);
                                                        cx.notify();
                                                    })),
                                            )
                                            .when(can_export_unlimited, |row| {
                                                row.child(
                                                    Button::new("exp-scope-unlimited")
                                                        .xsmall()
                                                        .with_variant(if self.export_all_no_limit {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        })
                                                        .label("All Rows (No Limit)")
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.export_selected_only = false;
                                                                ws.export_all_no_limit = true;
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                            })
                                            .when(has_sel, |row| {
                                                let lbl = sel_summary
                                                    .clone()
                                                    .map(|s| format!("Selected ({s})"))
                                                    .unwrap_or_else(|| "Selected".to_string());
                                                row.child(
                                                    Button::new("exp-scope-sel")
                                                        .xsmall()
                                                        .with_variant(if self.export_selected_only {
                                                            ButtonVariant::Primary
                                                        } else {
                                                            ButtonVariant::Secondary
                                                        })
                                                        .label(lbl)
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.export_selected_only = true;
                                                                ws.export_all_no_limit = false;
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .when(show_headers_opt, |row| {
                                                row.child(
                                                    Button::new("exp-toggle-headers")
                                                        .ghost()
                                                        .xsmall()
                                                        .label(if self.export_include_headers {
                                                            "☑ Include Headers"
                                                        } else {
                                                            "☐ Include Headers"
                                                        })
                                                        .on_click(cx.listener(
                                                            |ws, _, window, cx| {
                                                                ws.export_include_headers =
                                                                    !ws.export_include_headers;
                                                                ws.refresh_export_preview(
                                                                    window, cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                            })
                                            .when(show_delimiter, |row| {
                                                row.child(delim_pills)
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .w_full()
                            .p_3()
                            .gap_1()
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().muted_foreground)
                                            .child("OUTPUT PREVIEW"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{table_name}.{}",
                                                self.export_format.extension()
                                            )),
                                    ),
                            )
                            .child(
                                div().flex_1().w_full().overflow_hidden().child(
                                    Editor::new(&self.export_preview_editor)
                                        .readonly(true)
                                        .bordered(true)
                                        .h(relative(1.)),
                                ),
                            ),
                    )
                    .child(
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
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Tip: Drag or Shift+Click cells, or Shift+Click column headers to select a range"),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("exp-copy-clip")
                                            .secondary()
                                            .small()
                                            .label(if self.export_is_fetching_all {
                                                "Exporting..."
                                            } else {
                                                "Copy to Clipboard"
                                            })
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.copy_from_export_modal(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("exp-save-xlsx")
                                            .secondary()
                                            .small()
                                            .label("Export Excel (.xlsx)...")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.save_xlsx_from_export_modal(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("exp-save-file")
                                            .primary()
                                            .small()
                                            .label(if self.export_is_fetching_all {
                                                "Exporting..."
                                            } else {
                                                "Save to File..."
                                            })
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.save_from_export_modal(window, cx);
                                            })),
                                    ),
                            ),
                    )
    }

    fn render_er_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let diagram = ErDiagram::from_schemas(&self.schemas);
        let mermaid_src = diagram.to_mermaid();
        let node_count = diagram.nodes.len();
        let edge_count = diagram.edges.len();

        let zoom = self.er_zoom.clamp(0.5, 1.6);
        let (pan_x, pan_y) = self.er_pan;
        let card_w = (230.0 * zoom).clamp(150.0, 340.0);

        let mut cards = h_flex()
            .flex_wrap()
            .gap_3()
            .p_3()
            .pl(px((12.0 + pan_x).max(0.0)))
            .pt(px((12.0 + pan_y).max(0.0)))
            .items_start();
        for node in &diagram.nodes {
            let tbl = node.table.clone();
            let mut cols = v_flex().w_full().gap_0p5().p_2();
            for col in node.table.columns.iter().take(12) {
                let is_fk = node.table.foreign_key_for_column(&col.name).is_some();
                cols = cols.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .when(col.is_primary_key, |r| {
                                    r.child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().warning)
                                            .child("PK"),
                                    )
                                })
                                .when(is_fk, |r| {
                                    r.child(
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
                                        .child(col.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(col.data_type.to_lowercase()),
                        ),
                );
            }

            cards = cards.child(
                v_flex()
                    .id(SharedString::from(format!(
                        "er-card-{}",
                        tbl.qualified_name()
                    )))
                    .w(px(card_w))
                    .rounded_md()
                    .bg(cx.theme().sidebar)
                    .border_1()
                    .border_color(cx.theme().border)
                    .cursor_pointer()
                    .hover(|s| s.border_color(cx.theme().primary))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.show_er_modal = false;
                        ws.preview_table(&tbl, window, cx);
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .justify_between()
                            .items_center()
                            .bg(cx.theme().tab_bar)
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(node.table.qualified_name()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(node.table.kind.badge()),
                            ),
                    )
                    .child(cols),
            );
        }

        let mut rel_list = v_flex().w_full().gap_1().p_2();
        if diagram.edges.is_empty() {
            rel_list = rel_list.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No foreign-key relationships detected."),
            );
        } else {
            for (idx, edge) in diagram.edges.iter().enumerate() {
                rel_list = rel_list.child(
                    div()
                        .id(SharedString::from(format!("er-edge-{idx}")))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .text_color(cx.theme().info)
                        .child(format!(
                            "{}.{}  ──▶  {}.{}",
                            edge.from_table, edge.from_column, edge.to_table, edge.to_column
                        )),
                );
            }
        }

        v_flex()
            .id("er-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{node_count} table(s) · {edge_count} foreign key(s)"
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("er-zoom-out")
                                    .ghost()
                                    .xsmall()
                                    .label("−")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_zoom = (ws.er_zoom - 0.15).max(0.5);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{:.0}%", zoom * 100.0)),
                            )
                            .child(
                                Button::new("er-zoom-in")
                                    .ghost()
                                    .xsmall()
                                    .label("+")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_zoom = (ws.er_zoom + 0.15).min(1.6);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-pan-reset")
                                    .ghost()
                                    .xsmall()
                                    .label("Reset")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.er_zoom = 1.0;
                                        ws.er_pan = (0.0, 0.0);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-copy-mermaid")
                                    .secondary()
                                    .small()
                                    .label("Copy Mermaid")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            mermaid_src.clone(),
                                        ));
                                        ws.status_notice =
                                            Some("Copied Mermaid erDiagram".to_string());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-copy-routed-svg")
                                    .secondary()
                                    .small()
                                    .label("Copy Routed SVG")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        let svg =
                                            ErDiagram::from_schemas(&ws.schemas).to_routed_svg();
                                        cx.write_to_clipboard(ClipboardItem::new_string(svg));
                                        ws.status_notice = Some(
                                            "Copied layered orthogonal-routed ER SVG".to_string(),
                                        );
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("er-export-svg")
                                    .primary()
                                    .small()
                                    .label("Export SVG...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.export_er_svg(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .id("er-cards-scroll")
                            .flex_1()
                            .h_full()
                            .overflow_y_scroll()
                            .child(cards),
                    )
                    .child(
                        v_flex()
                            .w(px(260.))
                            .h_full()
                            .flex_shrink_0()
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child("FOREIGN KEY RELATIONSHIPS"),
                            )
                            .child(
                                v_flex()
                                    .id("er-rel-scroll")
                                    .flex_1()
                                    .w_full()
                                    .overflow_y_scroll()
                                    .child(rel_list),
                            ),
                    ),
            )
    }

    fn render_ddl_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self
            .ddl_object_title
            .clone()
            .or_else(|| self.ddl_table.as_ref().map(TableInfo::qualified_name))
            .unwrap_or_else(|| "Object".to_string());
        let is_table = self
            .ddl_table
            .as_ref()
            .is_some_and(|t| t.kind == opengrip_core::TableKind::Table);

        v_flex()
            .id("ddl-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().muted_foreground)
                            .child(title.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("ddl-copy")
                                    .ghost()
                                    .small()
                                    .label("Copy DDL")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        let txt = ws.ddl_editor.read(cx).value().to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                        ws.status_notice = Some("Copied DDL".to_string());
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ddl-open-tab")
                                    .secondary()
                                    .small()
                                    .label("Open in Tab")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        let txt = ws.ddl_editor.read(cx).value().to_string();
                                        ws.show_ddl_modal = false;
                                        ws.open_sql_in_new_tab(
                                            format!("ddl_{title}.sql"),
                                            txt,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                div().flex_1().w_full().p_2().overflow_hidden().child(
                    Editor::new(&self.ddl_editor)
                        .readonly(true)
                        .bordered(true)
                        .h(relative(1.)),
                ),
            )
            .when(is_table, |card| {
                card.child(
                    h_flex()
                        .w_full()
                        .px_3()
                        .py_2p5()
                        .gap_2()
                        .items_center()
                        .bg(cx.theme().status_bar)
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground)
                                .child("Add Column:"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.ddl_add_col_name).small()),
                        )
                        .child(
                            div()
                                .w(px(160.))
                                .child(Input::new(&self.ddl_add_col_type).small()),
                        )
                        .child(
                            Button::new("ddl-gen-alter")
                                .primary()
                                .small()
                                .label("Generate ALTER SQL")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.stage_add_column_from_ddl(window, cx);
                                })),
                        ),
                )
            })
    }

    fn render_schema_diff_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let src_name = self
            .connections
            .get(self.diff_source_idx)
            .map(|c| c.config.name.clone())
            .unwrap_or_else(|| "None".to_string());
        let dst_name = self
            .connections
            .get(self.diff_target_idx)
            .map(|c| c.config.name.clone())
            .unwrap_or_else(|| "None".to_string());
        let conn_count = self.connections.len();

        let mut change_rows = v_flex().w_full().gap_1().p_2();
        if let Some(diff) = &self.schema_diff_result {
            if diff.is_empty() {
                change_rows = change_rows.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().success)
                        .child("✓ Schemas match — no migration changes needed."),
                );
            } else {
                for (i, ch) in diff.changes.iter().enumerate() {
                    let summary = ch.summary();
                    let included = !self.schema_diff_excluded.contains(&i);
                    let color = if !included {
                        cx.theme().muted_foreground
                    } else if summary.starts_with('+') {
                        cx.theme().success
                    } else if summary.starts_with('-') {
                        cx.theme().danger
                    } else {
                        cx.theme().warning
                    };
                    change_rows = change_rows.child(
                        h_flex()
                            .id(SharedString::from(format!("diff-ch-{i}")))
                            .w_full()
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if !ws.schema_diff_excluded.remove(&i) {
                                    ws.schema_diff_excluded.insert(i);
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if included {
                                        cx.theme().primary
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if included { "☑" } else { "☐" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(color)
                                    .truncate()
                                    .child(summary),
                            ),
                    );
                }
            }
        } else {
            change_rows = change_rows.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Pick a Source (Desired) and Target (Current) connection, then click Compare."),
            );
        }

        v_flex()
            .id("schema-diff-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("sdiff-src")
                                    .secondary()
                                    .small()
                                    .label(format!("Source: {src_name}"))
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if conn_count > 0 {
                                            ws.diff_source_idx =
                                                (ws.diff_source_idx + 1) % conn_count;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("→"),
                            )
                            .child(
                                Button::new("sdiff-dst")
                                    .secondary()
                                    .small()
                                    .label(format!("Target: {dst_name}"))
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if conn_count > 0 {
                                            ws.diff_target_idx =
                                                (ws.diff_target_idx + 1) % conn_count;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        Button::new("sdiff-run")
                            .primary()
                            .small()
                            .label(if self.is_diffing {
                                "Comparing..."
                            } else {
                                "Compare Schemas"
                            })
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.run_schema_diff(window, cx);
                            })),
                    ),
            )
            .when_some(self.schema_diff_status.clone(), |card, st| {
                card.child(
                    div()
                        .w_full()
                        .px_4()
                        .py_1p5()
                        .bg(cx.theme().tab_bar)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(st),
                )
            })
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .id("sdiff-changes-scroll")
                            .w(px(280.))
                            .h_full()
                            .flex_shrink_0()
                            .overflow_y_scroll()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(change_rows),
                    )
                    .child(
                        div().flex_1().h_full().p_2().overflow_hidden().child(
                            Editor::new(&self.schema_diff_editor)
                                .readonly(true)
                                .bordered(true)
                                .h(relative(1.)),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .justify_end()
                    .gap_2()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("sdiff-copy")
                            .ghost()
                            .small()
                            .label("Copy Migration SQL")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                let txt = ws.schema_diff_editor.read(cx).value().to_string();
                                cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                ws.status_notice = Some("Copied migration SQL".to_string());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("sdiff-open-tab")
                            .primary()
                            .small()
                            .label("Open in New SQL Tab")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                let txt = ws.schema_diff_editor.read(cx).value().to_string();
                                ws.show_schema_diff_modal = false;
                                ws.open_sql_in_new_tab("migration.sql", txt, window, cx);
                            })),
                    ),
            )
    }

    fn render_diff_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("diff-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                div().flex_1().w_full().p_2().overflow_hidden().child(
                    Editor::new(&self.diff_preview_editor)
                        .readonly(true)
                        .bordered(true)
                        .h(relative(1.)),
                ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Executed atomically inside a single transaction"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("diff-discard")
                                    .ghost()
                                    .small()
                                    .label("Discard All")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.discard_pending_edits(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("diff-commit")
                                    .primary()
                                    .small()
                                    .label(if self.is_committing {
                                        "Committing..."
                                    } else {
                                        "Commit Transaction"
                                    })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.commit_pending_edits(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_insert_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("insert-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                div().flex_1().w_full().p_2().overflow_hidden().child(
                    Editor::new(&self.insert_row_editor)
                        .bordered(true)
                        .h(relative(1.)),
                ),
            )
            .when_some(self.insert_error.clone(), |card, err| {
                let tokens = DataGripTokens::for_theme(cx);
                card.child(
                    div()
                        .mx_3()
                        .mb_2()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(tokens.error_bg)
                        .border_1()
                        .border_color(tokens.error_border)
                        .text_xs()
                        .text_color(tokens.error_fg)
                        .child(err),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().status_bar)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Edit JSON column values, then preview INSERT SQL"),
                    )
                    .child(
                        Button::new("stage-insert-btn")
                            .primary()
                            .small()
                            .label("Preview INSERT SQL")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.stage_insert_row(window, cx);
                            })),
                    ),
            )
    }

    fn render_palette_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = DataGripTokens::for_theme(cx);
        let mut list = v_flex().w_full().gap_0p5().p_1p5();
        if self.palette_items.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching tables, connections, scripts, or actions."),
            );
        } else {
            for (idx, item) in self.palette_items.iter().enumerate() {
                let is_selected = idx == self.palette_selected;
                let action = item.action.clone();
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("pal-item-{idx}")))
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .when(is_selected, |el| el.bg(tokens.selection_bg))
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
                                        .w(px(58.))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(cx.theme().secondary)
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().muted_foreground)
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
                                                .text_size(px(11.))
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
                                    .bg(cx.theme().secondary)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_size(px(10.))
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
            .pt(px(72.))
            .on_click(cx.listener(|ws, _, window, cx| ws.close_palette(window, cx)))
            .child(
                v_flex()
                    .id("palette-card")
                    .key_context("CommandPalette")
                    .w(px(640.))
                    .max_h(px(470.))
                    .rounded_lg()
                    .bg(cx.theme().popover)
                    .border_1()
                    .border_color(tokens.modal_border)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(28.))
                            .px_3()
                            .items_center()
                            .justify_between()
                            .bg(cx.theme().tab_bar)
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(render_ui_icon(UiIcon::Search, 12., cx.theme().primary))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child("Search Everywhere"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("All · Tables · Connections · Scripts · Actions"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .p_2()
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
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child("↑↓ Navigate · ↵ Select · Esc Close"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} matches", self.palette_items.len())),
                            ),
                    ),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active_entry();
        let conn_name = active
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Disconnected".to_string());
        let engine_label = active
            .map(|e| e.config.engine().display_name())
            .unwrap_or("SQL");
        let notice = self
            .status_notice
            .clone()
            .unwrap_or_else(|| "Ready".to_string());
        let tab = self.active_tab();
        let agg_stats = {
            let tbl = tab.table_state.read(cx);
            let del = tbl.delegate();
            CellSelectionStats::compute(del.current_result(), del.selection())
                .map(|s| s.format_bar())
        };
        let mut crumb = conn_name;
        if let Some(ref db) = self.active_database {
            crumb.push_str(&format!(" › {db}"));
        }
        if let Some(ref sch) = self.active_schema {
            crumb.push_str(&format!(" › {sch}"));
        }

        h_flex()
            .w_full()
            .h(px(24.))
            .px_2p5()
            .items_center()
            .justify_between()
            .bg(cx.theme().status_bar)
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .overflow_hidden()
                    .child(div().w(px(7.)).h(px(7.)).rounded_full().bg(
                        if tab.last_error.is_some() {
                            cx.theme().danger
                        } else if tab.is_running
                            || self.is_connecting
                            || self.is_testing_connection
                            || self.is_committing
                            || self.is_switching_database
                        {
                            cx.theme().warning
                        } else {
                            cx.theme().success
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(crumb),
                    )
                    .child(div().w(px(1.)).h(px(10.)).bg(cx.theme().border))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(notice),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_shrink_0()
                    .when_some(agg_stats, |row, stats| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().primary)
                                .child(stats),
                        )
                        .child(div().w(px(1.)).h(px(10.)).bg(cx.theme().border))
                    })
                    .when(self.vim_mode, |row| {
                        row.child(
                            div()
                                .id("status-vim-pill")
                                .px_1p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .bg(if self.vim_insert {
                                    cx.theme().primary
                                } else {
                                    cx.theme().warning
                                })
                                .text_size(px(10.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(cx.theme().primary_foreground)
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.vim_insert = !ws.vim_insert;
                                    cx.notify();
                                }))
                                .child(if self.vim_insert {
                                    "VIM INSERT"
                                } else {
                                    "VIM NORMAL"
                                }),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(engine_label),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child("UTF-8"),
                    ),
            )
    }
    fn render_table_context_menu(
        &self,
        table: &TableInfo,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let engine = self.active_engine();
        let qname = table.qualified_name();
        let quoted_tbl = qualified_table(&table.schema, &table.name, engine);
        let is_table = table.kind == TableKind::Table;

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
        let select_sql = format!("SELECT\n    {cols_select}\nFROM {quoted_tbl}\nLIMIT 500;\n");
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
            .left(pos.x)
            .top(pos.y)
            .w(px(230.))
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
                        ws.table_context_menu = None;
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
                            ws.table_context_menu = None;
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
                            ws.table_context_menu = None;
                            ws.close_all_modals();
                            ws.copy_table_source = Some(tbl_copy_conn.clone());
                            ws.copy_table_status = None;
                            ws.show_copy_table_modal = true;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child("Copy Table to Connection..."),
                        ),
                )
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
                        ws.table_context_menu = None;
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
                        ws.table_context_menu = None;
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
                        ws.table_context_menu = None;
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
                        ws.table_context_menu = None;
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
                        ws.table_context_menu = None;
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
                        ws.table_context_menu = None;
                        let ddl = generate_table_ddl(&tbl_copy_ddl, engine);
                        cx.write_to_clipboard(ClipboardItem::new_string(ddl));
                        ws.status_notice =
                            Some(format!("Copied DDL for {}", tbl_copy_ddl.qualified_name()));
                        cx.notify();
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
                            ws.table_context_menu = None;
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
            .child(div().my_0p5().w_full().h(px(1.)).bg(cx.theme().border))
            .child(
                h_flex()
                    .id("tbl-ctx-refresh")
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.table_context_menu = None;
                        ws.refresh_schema(cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child("↻ Refresh Schema"),
                    ),
            );

        div()
            .id("table-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|ws, _, _, cx| {
                ws.table_context_menu = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.table_context_menu = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn render_sidebar_table_node(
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
        let selected = self.selected_table.as_deref() == Some(qname.as_str());
        let table_for_preview = table.clone();
        let table_for_dblclick = table.clone();
        let table_for_ddl = table.clone();
        let table_for_ctx = table.clone();
        let node_key_toggle = node_key.clone();
        let cols_key_auto = cols_key.clone();

        let active_engine = self.active_engine();
        let row_meta = match active_engine {
            EngineKind::Redis => {
                let kind_badge = table
                    .comment
                    .as_deref()
                    .and_then(|c| c.split('·').next())
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("KEY");
                match table.row_estimate {
                    Some(n) if kind_badge != "STRING" => format!("{kind_badge} ({n})"),
                    _ => kind_badge.to_string(),
                }
            }
            EngineKind::MongoDb => table
                .row_estimate
                .map(|n| format!("{n} docs"))
                .unwrap_or_else(|| "coll".to_string()),
            _ => table
                .row_estimate
                .map(|n| format!("{n}"))
                .unwrap_or_else(|| table.kind.badge().to_string()),
        };

        let mut table_block = v_flex().w_full().child(
            h_flex()
                .id(SharedString::from(format!("tbl-{qname}")))
                .w_full()
                .px_1p5()
                .py_1()
                .rounded_md()
                .items_center()
                .justify_between()
                .gap_1()
                .cursor_pointer()
                .when(selected, |el| el.bg(cx.theme().sidebar_accent))
                .hover(|s| s.bg(cx.theme().list_hover))
                .on_click(cx.listener(move |ws, ev: &ClickEvent, _, cx| {
                    if ev.click_count() >= 2 {
                        ws.quick_select_table_into_result(&table_for_dblclick, cx);
                    } else {
                        if !ws.expanded_tables.remove(&node_key_toggle) {
                            ws.expanded_tables.insert(node_key_toggle.clone());
                            ws.expanded_tables.insert(cols_key_auto.clone());
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                        ws.selected_table = Some(table_for_ctx.qualified_name());
                        ws.conn_context_menu = None;
                        ws.table_context_menu = Some((table_for_ctx.clone(), ev.position));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .overflow_hidden()
                        .child(render_tree_chevron(expanded, cx.theme().muted_foreground))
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
                            Button::new(SharedString::from(format!("ddl-{qname}")))
                                .ghost()
                                .xsmall()
                                .label("DDL")
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.open_ddl_modal(table_for_ddl.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("preview-{qname}")))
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
            let mut sub = v_flex().w_full().pl_3().pr_1().py_0p5().gap_0p5();

            // Subfolder 1: Columns / Fields
            let cols_folder_label = match active_engine {
                EngineKind::MongoDb | EngineKind::Redis => "Fields",
                _ => "Columns",
            };
            let cols_expanded = self.expanded_tables.contains(&cols_key);
            let cols_toggle = cols_key.clone();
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
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        if !ws.expanded_tables.remove(&cols_toggle) {
                            ws.expanded_tables.insert(cols_toggle.clone());
                        }
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(render_tree_chevron(
                                cols_expanded,
                                cx.theme().muted_foreground,
                            ))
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
                let keys_toggle = keys_key.clone();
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
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            if !ws.expanded_tables.remove(&keys_toggle) {
                                ws.expanded_tables.insert(keys_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(render_tree_chevron(
                                    keys_expanded,
                                    cx.theme().muted_foreground,
                                ))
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
                let idx_toggle = idx_key.clone();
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
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            if !ws.expanded_tables.remove(&idx_toggle) {
                                ws.expanded_tables.insert(idx_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(render_tree_chevron(
                                    idx_expanded,
                                    cx.theme().muted_foreground,
                                ))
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
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.open_object_ddl_modal(
                                        ix_schema.clone(),
                                        ix_name.clone(),
                                        "INDEX".to_string(),
                                        window,
                                        cx,
                                    );
                                }))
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
                let trg_toggle = trg_key.clone();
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
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            if !ws.expanded_tables.remove(&trg_toggle) {
                                ws.expanded_tables.insert(trg_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(render_tree_chevron(
                                    trg_expanded,
                                    cx.theme().muted_foreground,
                                ))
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
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.open_object_ddl_modal(
                                        trg_schema.clone(),
                                        trg_name.clone(),
                                        "TRIGGER".to_string(),
                                        window,
                                        cx,
                                    );
                                }))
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

    fn render_schema_dropdown(
        &self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_w = px(250.);
        let menu_left = pos.x.max(px(12.));
        let menu_top = (pos.y + px(14.)).max(px(44.));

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
            let is_hidden = self
                .hidden_schemas_by_conn
                .get(&self.active_connection_id)
                .is_some_and(|h| h.contains(&name.to_ascii_lowercase()));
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
                    ws.schema_dropdown_pos = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.schema_dropdown_pos = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn render_database_dropdown(
        &self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_w = px(250.);
        let menu_left = pos.x.max(px(12.));
        let menu_top = (pos.y + px(14.)).max(px(44.));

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
                    .child(format!("DATABASES ({})", self.databases.len())),
            )
            .child(div().w_full().h(px(1.)).my_1().bg(cx.theme().border));

        for db in &self.databases {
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
                            .child(render_engine_icon(EngineKind::Postgres, 12.))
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
                    ws.database_dropdown_pos = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|ws, _, _, cx| {
                    ws.database_dropdown_pos = None;
                    cx.notify();
                }),
            )
            .child(menu)
    }

    fn open_transfer_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.detected_datagrip_dirs = detect_datagrip_dirs();
        self.transfer_status = None;
        self.show_transfer_modal = true;
        cx.notify();
    }

    fn exportable_connections(&self) -> Vec<ConnectionConfig> {
        self.connections
            .iter()
            .filter(|e| !e.is_demo)
            .map(|e| e.config.clone())
            .collect()
    }

    fn export_connections_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn copy_connections_to_clipboard(&mut self, cx: &mut Context<Self>) {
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

    fn apply_imported_connections(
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
            let mut tab = QueryTab::new(
                console.title.clone(),
                TabKind::Console,
                console.connection_id,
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

    fn import_connections_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn import_connections_from_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn import_datagrip_from_path(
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

    fn browse_and_import_datagrip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn render_transfer_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let exportable_count = self.exportable_connections().len();

        let mut dg_list = v_flex().w_full().gap_1p5();
        if self.detected_datagrip_dirs.is_empty() {
            dg_list = dg_list.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No local JetBrains DataGrip config directories auto-detected — browse for dataSources.xml or a DataGrip folder below."),
            );
        } else {
            for detected in &self.detected_datagrip_dirs {
                let path_for_import = detected.path.clone();
                let meta = format!(
                    "{} dataSources.xml{}",
                    detected.data_sources_count,
                    if detected.consoles_dir_exists {
                        " · consoles folder found"
                    } else {
                        ""
                    }
                );
                dg_list = dg_list.child(
                    h_flex()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().foreground)
                                        .child(detected.label.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(meta),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("imp-dg-{}", detected.label)))
                                .primary()
                                .xsmall()
                                .label("Import")
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.import_datagrip_from_path(
                                        path_for_import.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }

        let card = v_flex()
            .id("transfer-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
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
                            .child("Share connections via JSON or clipboard, or import DataGrip data sources + SQL consoles"),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_3p5()
                    .child(
                        v_flex()
                            .w_full()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(format!(
                                        "Export Saved Connections ({exportable_count})"
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Passwords and SSH secrets are always redacted and never exported."),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("export-conns-file")
                                            .secondary()
                                            .small()
                                            .label("Export to JSON File...")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.export_connections_to_file(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("export-conns-clip")
                                            .secondary()
                                            .small()
                                            .label("Copy JSON to Clipboard")
                                            .on_click(cx.listener(|ws, _, _, cx| {
                                                ws.copy_connections_to_clipboard(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Import Connections (OpenGrip JSON)"),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("import-conns-file")
                                            .secondary()
                                            .small()
                                            .label("Import from JSON File...")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.import_connections_from_file(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("import-conns-clip")
                                            .secondary()
                                            .small()
                                            .label("Import from Clipboard")
                                            .on_click(cx.listener(|ws, _, window, cx| {
                                                ws.import_connections_from_clipboard(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .p_3()
                            .gap_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Import from JetBrains DataGrip (Connections + Consoles)"),
                            )
                            .child(dg_list)
                            .child(
                                h_flex().gap_2().child(
                                    Button::new("browse-datagrip")
                                        .primary()
                                        .small()
                                        .label("Choose dataSources.xml or DataGrip Folder...")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.browse_and_import_datagrip(window, cx);
                                        })),
                                ),
                            ),
                    )
                    .when_some(self.transfer_status.clone(), |this, status| {
                        let (bg, fg, msg) = match status {
                            Ok(m) => (cx.theme().success.opacity(0.15), cx.theme().success, m),
                            Err(e) => (cx.theme().danger.opacity(0.15), cx.theme().danger, e),
                        };
                        this.child(
                            div()
                                .w_full()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(bg)
                                .text_xs()
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            );

        card
    }
    fn render_delete_connection_confirm_modal(
        &self,
        conn_id: Uuid,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(entry) = self.connection_by_id(conn_id) else {
            return div().into_any_element();
        };
        let conn_name = entry.config.name.clone();
        let conn_sub = entry.config.subtitle();

        let card = v_flex()
            .id("confirm-delete-conn-card")
            .size_full()
            .justify_between()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child({
                let tokens = DataGripTokens::for_theme(cx);
                h_flex()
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
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(format!(
                                "Are you sure you want to permanently delete \"{conn_name}\"?"
                            )),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(conn_sub),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("This will also remove its Keychain credentials, query history, and saved consoles."),
                    ),
            )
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
                        Button::new("cancel-del-conn")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.confirm_delete_connection = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-del-conn")
                            .danger()
                            .small()
                            .label("Delete Connection")
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.confirm_delete_connection = None;
                                ws.delete_saved_connection(conn_id, window, cx);
                            })),
                    ),
            );

        card.into_any_element()
    }
    fn refactor_expand_select_star(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self.active_tab().editor_state.read(cx).value().to_string();
        if let Some(expanded) = expand_select_star(&sql, &self.schemas) {
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(expanded, window, cx);
            });
            self.status_notice = Some("Refactored: Expanded SELECT * to explicit columns".into());
        } else {
            self.status_notice =
                Some("No expandable SELECT * found for loaded schema tables".into());
        }
        cx.notify();
    }

    fn refactor_qualify_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self.active_tab().editor_state.read(cx).value().to_string();
        if let Some(qualified) = qualify_columns(&sql, &self.schemas) {
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(qualified, window, cx);
            });
            self.status_notice = Some("Refactored: Qualified SELECT column names".into());
        } else {
            self.status_notice = Some("All SELECT columns are already qualified".into());
        }
        cx.notify();
    }

    fn refactor_extract_cte(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self.active_tab().editor_state.read(cx).value().to_string();
        if let Some(cte_sql) = extract_subquery_to_cte(&sql, "extracted_cte") {
            self.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(cte_sql, window, cx);
            });
            self.status_notice = Some("Refactored: Extracted subquery into WITH CTE".into());
        } else {
            self.status_notice =
                Some("No FROM (SELECT ...) subquery found to extract into a CTE".into());
        }
        cx.notify();
    }

    fn toggle_results_layout(&mut self, cx: &mut Context<Self>) {
        self.results_on_right = !self.results_on_right;
        let _ = self.store.set_setting(
            RESULTS_ON_RIGHT_KEY,
            if self.results_on_right {
                "true"
            } else {
                "false"
            },
        );
        self.status_notice = Some(if self.results_on_right {
            "Results docked on the right (ultrawide mode)".into()
        } else {
            "Results docked on the bottom".into()
        });
        cx.notify();
    }

    fn toggle_split_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.split_editor_tab_id.is_some() {
            self.split_editor_tab_id = None;
            cx.notify();
            return;
        }
        let active_id = self.active_tab().id;
        let conn_id = self.active_connection_id;
        if let Some(other) = self
            .tabs
            .iter()
            .find(|t| t.connection_id == conn_id && t.id != active_id)
        {
            self.split_editor_tab_id = Some(other.id);
        } else {
            let title = self.next_console_title_for(conn_id);
            let tab = QueryTab::new(
                title,
                TabKind::Console,
                conn_id,
                "-- Split console\n",
                None,
                None,
                self.sql_lsp.clone(),
                window,
                cx,
            );
            let new_id = tab.id;
            self.tabs.push(tab);
            let idx = self.tabs.len() - 1;
            self.subscribe_tab_events(idx, window, cx);
            self.persist_consoles_for_connection(conn_id, cx);
            self.split_editor_tab_id = Some(new_id);
        }
        cx.notify();
    }

    fn toggle_transpose_active_grid(&mut self, cx: &mut Context<Self>) {
        let next = !self
            .active_tab()
            .table_state
            .read(cx)
            .delegate()
            .is_transposed();
        self.active_tab().table_state.update(cx, |table, cx| {
            table.delegate_mut().set_transposed(next);
            table.refresh(cx);
        });
        self.status_notice = Some(if next {
            "Transposed Results grid (rows ↔ columns)".into()
        } else {
            "Restored standard Results grid".into()
        });
        cx.notify();
    }

    fn set_keymap_preset(&mut self, preset: &str, cx: &mut Context<Self>) {
        self.keymap_preset = preset.to_string();
        let _ = self.store.set_setting(KEYMAP_PRESET_KEY, preset);
        self.status_notice = Some(format!("Keymap preset set to {preset}"));
        cx.notify();
    }

    fn open_data_compare_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.show_data_compare_modal = true;
        self.data_compare_left_idx = 0;
        self.data_compare_right_idx = 1.min(self.active_tab().results.len().saturating_sub(1));
        self.recompute_data_compare();
        cx.notify();
    }

    fn recompute_data_compare(&mut self) {
        let results: Vec<&StatementResult> = self
            .active_tab()
            .results
            .iter()
            .filter(|r| r.query_result().is_some_and(|q| !q.columns.is_empty()))
            .collect();
        let Some(left_sr) = results.get(self.data_compare_left_idx) else {
            self.data_compare_result = None;
            return;
        };
        let Some(right_sr) = results.get(self.data_compare_right_idx) else {
            self.data_compare_result = None;
            return;
        };
        let (Some(left), Some(right)) = (left_sr.query_result(), right_sr.query_result()) else {
            self.data_compare_result = None;
            return;
        };
        let (schema, table) = right_sr
            .resolved_table()
            .or_else(|| left_sr.resolved_table())
            .map(|t| (t.schema.as_str(), t.name.as_str()))
            .unwrap_or(("main", "target_table"));
        self.data_compare_result = Some(compare_query_results(
            left,
            right,
            None,
            schema,
            table,
            self.active_engine(),
        ));
    }

    fn render_data_compare_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query_results: Vec<(usize, String)> = self
            .active_tab()
            .results
            .iter()
            .filter(|r| r.query_result().is_some_and(|q| !q.columns.is_empty()))
            .enumerate()
            .map(|(i, r)| {
                let rows = r.query_result().map(|q| q.rows.len()).unwrap_or(0);
                (i, format!("{} ({rows} rows)", r.label))
            })
            .collect();
        let total = query_results.len();
        let left_name = query_results
            .get(self.data_compare_left_idx)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| "None".to_string());
        let right_name = query_results
            .get(self.data_compare_right_idx)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| "None".to_string());

        let mut diff_list = v_flex().w_full().gap_1();
        let mut sync_sql = String::new();
        let mut summary =
            "Pin or run at least 2 query results in this tab to compare rows.".to_string();

        if let Some(diff) = &self.data_compare_result {
            sync_sql = diff.sync_sql.clone();
            summary = format!(
                "Key: {} · +{} added · −{} removed · ~{} modified · {} unchanged",
                diff.key_column,
                diff.added_count(),
                diff.removed_count(),
                diff.modified_count(),
                diff.unchanged_count
            );
            if diff.entries.is_empty() {
                diff_list = diff_list.child(
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(cx.theme().success)
                        .child("✓ Both result sets are identical!"),
                );
            } else {
                for entry in diff.entries.iter().take(80) {
                    let (badge, color) = match &entry.kind {
                        RowDiffKind::Added => ("+ ADD", cx.theme().success),
                        RowDiffKind::Removed => ("− DEL", cx.theme().danger),
                        RowDiffKind::Modified { .. } => ("~ MOD", cx.theme().warning),
                    };
                    let preview = entry
                        .left_row
                        .as_ref()
                        .or(entry.right_row.as_ref())
                        .map(|r| {
                            r.iter()
                                .take(5)
                                .map(CellValue::display_text)
                                .collect::<Vec<_>>()
                                .join(" | ")
                        })
                        .unwrap_or_default();
                    diff_list = diff_list.child(
                        h_flex()
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(cx.theme().sidebar)
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(54.))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(color)
                                    .child(badge),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(format!("key={}", entry.key)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(preview),
                            ),
                    );
                }
            }
        }

        let card = v_flex()
            .id("data-compare-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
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
                            .child(summary),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("dc-cycle-left")
                            .secondary()
                            .xsmall()
                            .label(format!("Source: {left_name}"))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if total > 0 {
                                    ws.data_compare_left_idx =
                                        (ws.data_compare_left_idx + 1) % total;
                                    ws.recompute_data_compare();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("vs"),
                    )
                    .child(
                        Button::new("dc-cycle-right")
                            .secondary()
                            .xsmall()
                            .label(format!("Target: {right_name}"))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if total > 0 {
                                    ws.data_compare_right_idx =
                                        (ws.data_compare_right_idx + 1) % total;
                                    ws.recompute_data_compare();
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("data-compare-scroll")
                    .flex_1()
                    .w_full()
                    .p_3()
                    .overflow_y_scroll()
                    .child(diff_list),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(!sync_sql.is_empty(), |row| {
                        let sql_open = sync_sql.clone();
                        row.child(
                            Button::new("dc-open-sync-sql")
                                .primary()
                                .small()
                                .label("Open Sync SQL in Console")
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.show_data_compare_modal = false;
                                    ws.open_sql_in_new_tab(
                                        "data_sync.sql".to_string(),
                                        sql_open.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                    }),
            );

        card
    }

    fn open_db_search_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.show_db_search_modal = true;
        self.db_search_input.update(cx, |inp, cx| {
            inp.focus(window, cx);
        });
        cx.notify();
    }

    fn render_db_search_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self
            .db_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();

        let mut results_list = v_flex().w_full().gap_1();
        let mut match_count = 0usize;

        for schema in &self.schemas {
            for tbl in &schema.tables {
                if match_count >= 60 {
                    break;
                }
                if query.is_empty() || tbl.name.to_ascii_lowercase().contains(&query) {
                    let tbl_clone = tbl.clone();
                    let kind_label = tbl.kind.badge();
                    match_count += 1;
                    results_list = results_list.child(
                        h_flex()
                            .id(SharedString::from(format!(
                                "dbs-tbl-{}",
                                tbl.qualified_name()
                            )))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .justify_between()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.show_db_search_modal = false;
                                ws.preview_table(&tbl_clone, window, cx);
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().primary)
                                            .child(kind_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(tbl.qualified_name()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} cols", tbl.columns.len())),
                            ),
                    );
                }
                if !query.is_empty() {
                    for col in &tbl.columns {
                        if match_count < 60 && col.name.to_ascii_lowercase().contains(&query) {
                            let tbl_clone = tbl.clone();
                            match_count += 1;
                            results_list = results_list.child(
                                h_flex()
                                    .id(SharedString::from(format!(
                                        "dbs-col-{}-{}",
                                        tbl.qualified_name(),
                                        col.name
                                    )))
                                    .w_full()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .justify_between()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.show_db_search_modal = false;
                                        ws.preview_table(&tbl_clone, window, cx);
                                    }))
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(cx.theme().info)
                                                    .child("COL"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().foreground)
                                                    .child(format!("{}.{}", tbl.name, col.name)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(col.data_type.to_lowercase()),
                                    ),
                            );
                        }
                    }
                    for ix in &tbl.indexes {
                        if match_count < 60 && ix.name.to_ascii_lowercase().contains(&query) {
                            let s = tbl.schema.clone();
                            let n = ix.name.clone();
                            match_count += 1;
                            results_list = results_list.child(
                                h_flex()
                                    .id(SharedString::from(format!("dbs-ix-{n}")))
                                    .w_full()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_sm()
                                    .justify_between()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().list_hover))
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.show_db_search_modal = false;
                                        ws.open_object_ddl_modal(
                                            s.clone(),
                                            n.clone(),
                                            "INDEX".into(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(cx.theme().success)
                                                    .child("IDX"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().foreground)
                                                    .child(ix.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tbl.name.clone()),
                                    ),
                            );
                        }
                    }
                }
            }
            for r in &schema.routines {
                if match_count < 60
                    && (query.is_empty() || r.name.to_ascii_lowercase().contains(&query))
                {
                    let s = schema.name.clone();
                    let n = r.name.clone();
                    let k = r.kind.clone();
                    match_count += 1;
                    results_list = results_list.child(
                        h_flex()
                            .id(SharedString::from(format!("dbs-rout-{s}-{n}")))
                            .w_full()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .justify_between()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.show_db_search_modal = false;
                                ws.open_object_ddl_modal(
                                    s.clone(),
                                    n.clone(),
                                    k.clone(),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().warning)
                                            .child(r.kind.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().foreground)
                                            .child(format!("{}.{}", schema.name, r.name)),
                                    ),
                            ),
                    );
                }
            }
        }

        if match_count == 0 {
            results_list = results_list.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching database objects found."),
            );
        }

        let card = v_flex()
            .id("db-search-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_3p5()
                    .py_2p5()
                    .gap_2p5()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.db_search_input).small()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{match_count} hits")),
                    ),
            )
            .child(
                v_flex()
                    .id("db-search-scroll")
                    .flex_1()
                    .w_full()
                    .p_2()
                    .overflow_y_scroll()
                    .child(results_list),
            );

        card
    }
    fn build_designer_ddl(&self, cx: &App) -> String {
        let engine = self.active_engine();
        if let Some(orig) = &self.designer_alter_target {
            let mut ops = self.designer_alter_ops.clone();
            // Diff current designer_columns against original table columns
            for orig_col in &orig.columns {
                if !self
                    .designer_columns
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(&orig_col.name))
                {
                    ops.push(AlterTableOp::DropColumn {
                        name: orig_col.name.clone(),
                    });
                }
            }
            for cur_col in &self.designer_columns {
                if let Some(orig_col) = orig
                    .columns
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(&cur_col.name))
                {
                    if !orig_col.data_type.eq_ignore_ascii_case(&cur_col.data_type) {
                        ops.push(AlterTableOp::AlterColumnType {
                            name: cur_col.name.clone(),
                            new_type: cur_col.data_type.clone(),
                            nullable: cur_col.nullable,
                        });
                    }
                    if orig_col.nullable != cur_col.nullable {
                        ops.push(AlterTableOp::SetColumnNullable {
                            name: cur_col.name.clone(),
                            nullable: cur_col.nullable,
                            data_type: cur_col.data_type.clone(),
                        });
                    }
                } else {
                    ops.push(AlterTableOp::AddColumn {
                        name: cur_col.name.clone(),
                        data_type: cur_col.data_type.clone(),
                        nullable: cur_col.nullable,
                        default_value: if cur_col.default_val.trim().is_empty() {
                            None
                        } else {
                            Some(cur_col.default_val.trim().to_string())
                        },
                    });
                }
            }
            let stmts = generate_alter_table_sql(&orig.schema, &orig.name, &ops, engine);
            if stmts.is_empty() {
                return format!(
                    "-- No changes yet for {}. Add, drop, or modify columns above.",
                    orig.qualified_name()
                );
            }
            return stmts.join("\n");
        }
        let schema = self
            .active_schema
            .clone()
            .unwrap_or_else(|| "main".to_string());
        let name = self.designer_table_name.read(cx).value().trim().to_string();
        let tbl_name = if name.is_empty() { "new_table" } else { &name };
        let qtable = qualified_table(&schema, tbl_name, engine);

        let mut lines = Vec::new();
        let mut pks = Vec::new();
        for col in &self.designer_columns {
            let mut def = format!(
                "    {} {}",
                quote_ident_for(&col.name, engine),
                col.data_type
            );
            if !col.nullable || col.is_pk {
                def.push_str(" NOT NULL");
            }
            if !col.default_val.trim().is_empty() {
                def.push_str(&format!(" DEFAULT {}", col.default_val.trim()));
            }
            lines.push(def);
            if col.is_pk {
                pks.push(quote_ident_for(&col.name, engine));
            }
        }
        if !pks.is_empty() {
            lines.push(format!("    PRIMARY KEY ({})", pks.join(", ")));
        }
        format!("CREATE TABLE {qtable} (\n{}\n);", lines.join(",\n"))
    }

    fn render_table_designer_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ddl_preview = self.build_designer_ddl(cx);
        let mut col_rows = v_flex().w_full().gap_1();
        for (idx, col) in self.designer_columns.iter().enumerate() {
            let pk_tag = if col.is_pk { "PK" } else { "" };
            let nn_tag = if !col.nullable { "NOT NULL" } else { "NULL" };
            col_rows = col_rows.child(
                h_flex()
                    .w_full()
                    .px_2p5()
                    .py_1()
                    .rounded_sm()
                    .bg(cx.theme().sidebar)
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
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(col.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().info)
                                    .child(col.data_type.clone()),
                            )
                            .when(!pk_tag.is_empty(), |r| {
                                r.child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(cx.theme().warning)
                                        .child(pk_tag),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(nn_tag),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("des-del-col-{idx}")))
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if idx < ws.designer_columns.len() {
                                    ws.designer_columns.remove(idx);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }

        let ddl_for_run = ddl_preview.clone();
        let ddl_for_tab = ddl_preview.clone();

        let card = v_flex()
            .id("table-designer-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Table Name"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer_table_name).small()),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.designer_col_name).small()),
                            )
                            .child(
                                div()
                                    .w(px(140.))
                                    .child(Input::new(&self.designer_col_type).small()),
                            )
                            .child(
                                div()
                                    .w(px(120.))
                                    .child(Input::new(&self.designer_col_default).small()),
                            )
                            .child(
                                Button::new("des-toggle-pk")
                                    .xsmall()
                                    .with_variant(if self.designer_col_pk {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("PK")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer_col_pk = !ws.designer_col_pk;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("des-toggle-nn")
                                    .xsmall()
                                    .with_variant(if !self.designer_col_nullable {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("NN")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.designer_col_nullable = !ws.designer_col_nullable;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("des-add-col")
                                    .primary()
                                    .small()
                                    .label("+ Add")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        let name = ws
                                            .designer_col_name
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let dtype = ws
                                            .designer_col_type
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let def = ws
                                            .designer_col_default
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !name.is_empty() && !dtype.is_empty() {
                                            ws.designer_columns.push(DesignerColumn {
                                                name,
                                                data_type: dtype,
                                                is_pk: ws.designer_col_pk,
                                                nullable: ws.designer_col_nullable,
                                                default_val: def,
                                            });
                                            ws.designer_col_pk = false;
                                            ws.designer_col_name
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            ws.designer_col_default
                                                .update(cx, |i, cx| i.set_value("", window, cx));
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("designer-cols-scroll")
                            .w_full()
                            .max_h(px(160.))
                            .overflow_y_scroll()
                            .child(col_rows),
                    )
                    .child(
                        div()
                            .w_full()
                            .p_2p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(ddl_preview),
                    ),
            )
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
                        Button::new("des-open-console")
                            .secondary()
                            .small()
                            .label("Open in Console")
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.show_table_designer_modal = false;
                                ws.open_sql_in_new_tab(
                                    "create_table.sql",
                                    ddl_for_tab.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("des-execute")
                            .primary()
                            .small()
                            .label("▶ Create Table")
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                ws.show_table_designer_modal = false;
                                ws.execute_statements_in_active_tab(vec![ddl_for_run.clone()], cx);
                            })),
                    ),
            );

        card
    }

    fn export_full_sql_dump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            self.dump_status = Some(Err("Connect to a database first.".into()));
            cx.notify();
            return;
        };
        let engine = self.active_engine();
        let tables: Vec<TableInfo> = self
            .schemas
            .iter()
            .flat_map(|s| s.tables.iter())
            .filter(|t| t.kind == TableKind::Table)
            .cloned()
            .collect();
        if tables.is_empty() {
            self.dump_status = Some(Err("No tables available to dump.".into()));
            cx.notify();
            return;
        }
        let default_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join("Desktop"))
            .ok()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.scripts_dir.clone());
        let save_rx = cx.prompt_for_new_path(&default_dir, Some("opengrip-dump.sql"));
        self.is_dumping = true;
        self.dump_status = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = save_rx.await else {
                let _ = this.update(cx, |ws, cx| {
                    ws.is_dumping = false;
                    cx.notify();
                });
                return;
            };
            let rx = runtime::spawn_db(async move {
                let mut bundle = Vec::new();
                for tbl in tables {
                    let ddl = generate_table_ddl(&tbl, engine);
                    let qres = driver
                        .preview_table(&tbl.schema, &tbl.name, 50_000)
                        .await
                        .unwrap_or_else(|_| opengrip_core::QueryResult::empty(0));
                    bundle.push((tbl, ddl, qres));
                }
                build_sql_dump(&bundle, engine)
            });
            let Ok(sql_dump) = rx.await else {
                return;
            };
            let write_res = std::fs::write(&path, &sql_dump);
            let _ = this.update(cx, |ws, cx| {
                ws.is_dumping = false;
                match write_res {
                    Ok(()) => {
                        let msg = format!(
                            "Exported SQL dump ({} bytes) to {}",
                            sql_dump.len(),
                            path.display()
                        );
                        ws.dump_status = Some(Ok(msg.clone()));
                        ws.status_notice = Some(msg);
                    }
                    Err(e) => {
                        ws.dump_status = Some(Err(format!("Failed writing dump: {e}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn restore_sql_dump_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select .sql Dump File to Restore".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let Ok(sql) = std::fs::read_to_string(&path) else {
                return;
            };
            let stmts: Vec<String> = split_statements(&sql)
                .into_iter()
                .map(str::to_string)
                .collect();
            let _ = this.update(cx, |ws, cx| {
                ws.show_dump_modal = false;
                ws.execute_statements_in_active_tab(stmts, cx);
            });
        })
        .detach();
    }

    fn render_dump_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tools_summary = format!(
            "Detected CLI tools: pg_dump={} · pg_restore={} · mysqldump={} · sqlite3={}",
            if self.dump_tools.pg_dump {
                "✓"
            } else {
                "—"
            },
            if self.dump_tools.pg_restore {
                "✓"
            } else {
                "—"
            },
            if self.dump_tools.mysqldump {
                "✓"
            } else {
                "—"
            },
            if self.dump_tools.sqlite3 {
                "✓"
            } else {
                "—"
            },
        );
        let card = v_flex()
            .id("dump-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Export a full transactional schema + data SQL dump using OpenGrip's pure-Rust exporter, or restore an existing .sql file."),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tools_summary),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("run-sql-dump")
                                    .primary()
                                    .small()
                                    .label(if self.is_dumping {
                                        "Exporting..."
                                    } else {
                                        "Export Full SQL Dump..."
                                    })
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.export_full_sql_dump(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("run-sql-restore")
                                    .secondary()
                                    .small()
                                    .label("Restore from .sql File...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.restore_sql_dump_file(window, cx);
                                    })),
                            ),
                    )
                    .when_some(self.dump_status.clone(), |v, st| {
                        let (bg, fg, msg) = match st {
                            Ok(m) => (cx.theme().success.opacity(0.15), cx.theme().success, m),
                            Err(e) => (cx.theme().danger.opacity(0.15), cx.theme().danger, e),
                        };
                        v.child(
                            div()
                                .w_full()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(bg)
                                .text_xs()
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            );

        card
    }

    fn choose_import_wizard_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select CSV, TSV, JSON, or JSONL Data File".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let parsed = parse_import_file(&path);
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "imported_data".to_string());
            let _ = this.update_in(cx, |ws, window, cx| match parsed {
                Ok(data) => {
                    ws.import_wizard_table_input.update(cx, |inp, cx| {
                        inp.set_value(stem, window, cx);
                    });
                    ws.import_wizard_status = Some(Ok(format!(
                        "Loaded {} ({} cols × {} rows)",
                        data.source_format,
                        data.headers.len(),
                        data.rows.len()
                    )));
                    ws.import_wizard_data = Some(data);
                    cx.notify();
                }
                Err(e) => {
                    ws.import_wizard_status = Some(Err(format!("Parse error: {e}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn execute_import_wizard(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.import_wizard_data.clone() else {
            return;
        };
        let Some(driver) = self.active_driver() else {
            self.import_wizard_status = Some(Err("Connect to a database first.".into()));
            cx.notify();
            return;
        };
        let table = self
            .import_wizard_table_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if table.is_empty() {
            return;
        }
        let schema = self
            .active_schema
            .clone()
            .unwrap_or_else(|| "main".to_string());
        let engine = self.active_engine();
        let mut stmts = Vec::new();
        if self.import_wizard_create_table {
            stmts.push(infer_create_table_sql(&schema, &table, &data, engine));
        }
        stmts.extend(build_import_inserts(&schema, &table, &data, engine));
        let row_total = data.rows.len();

        let rx = runtime::spawn_db(async move { driver.execute_transaction(&stmts).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => {
                    let msg = format!("Imported {row_total} row(s) into {table}");
                    ws.import_wizard_status = Some(Ok(msg.clone()));
                    ws.status_notice = Some(msg);
                    ws.show_import_wizard_modal = false;
                    ws.refresh_schema(cx);
                    cx.notify();
                }
                Err(e) => {
                    ws.import_wizard_status = Some(Err(format!("Import failed: {e}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_import_wizard_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preview_summary = self.import_wizard_data.as_ref().map(|d| {
            format!(
                "Format: {} · Columns: {} · Rows: {}",
                d.source_format,
                d.headers.join(", "),
                d.rows.len()
            )
        });
        let can_run = self.import_wizard_data.is_some();

        let card = v_flex()
            .id("import-wizard-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("pick-imp-wiz-file")
                                    .secondary()
                                    .small()
                                    .label("Choose Data File...")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.choose_import_wizard_file(window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.import_wizard_table_input).small()),
                            )
                            .child(
                                Button::new("toggle-imp-create")
                                    .xsmall()
                                    .with_variant(if self.import_wizard_create_table {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(if self.import_wizard_create_table {
                                        "☑ Auto CREATE TABLE"
                                    } else {
                                        "☐ Existing Table"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.import_wizard_create_table =
                                            !ws.import_wizard_create_table;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when_some(preview_summary, |v, text| {
                        v.child(
                            div()
                                .p_2p5()
                                .rounded_md()
                                .bg(cx.theme().sidebar)
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(text),
                        )
                    })
                    .when_some(self.import_wizard_status.clone(), |v, st| {
                        let (bg, fg, msg) = match st {
                            Ok(m) => (cx.theme().success.opacity(0.15), cx.theme().success, m),
                            Err(e) => (cx.theme().danger.opacity(0.15), cx.theme().danger, e),
                        };
                        v.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(bg)
                                .text_xs()
                                .text_color(fg)
                                .child(msg),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(can_run, |row| {
                        row.child(
                            Button::new("exec-imp-wiz")
                                .primary()
                                .small()
                                .label("▶ Import Atomically")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.execute_import_wizard(cx);
                                })),
                        )
                    }),
            );

        card
    }

    fn render_prod_confirm_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let conn_name = self
            .active_entry()
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "PRODUCTION".to_string());
        let typed = self.prod_confirm_input.read(cx).value().trim().to_string();
        let matches_name = typed == conn_name;
        let warnings_text = self.prod_confirm_warnings.join(" · ");

        let tokens = DataGripTokens::for_theme(cx);
        let card = v_flex()
            .id("prod-confirm-card")
            .size_full()
            .justify_between()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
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
                            .font_weight(FontWeight::BOLD)
                            .text_color(tokens.error_title)
                            .child("⚠ Production Destructive Query Guard"),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .p_4()
                    .gap_2p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(format!("Detected: {warnings_text}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Type the exact production connection name \"{conn_name}\" to proceed:"
                            )),
                    )
                    .child(Input::new(&self.prod_confirm_input).small()),
            )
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
                        Button::new("cancel-prod-guard")
                            .secondary()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.show_prod_confirm_modal = false;
                                ws.prod_confirm_statements.clear();
                                ws.prod_confirm_input
                                    .update(cx, |i, cx| i.set_value("", window, cx));
                                cx.notify();
                            })),
                    )
                    .when(matches_name, |row| {
                        row.child(
                            Button::new("confirm-prod-guard")
                                .danger()
                                .small()
                                .label("Execute on PROD")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    let stmts = std::mem::take(&mut ws.prod_confirm_statements);
                                    ws.show_prod_confirm_modal = false;
                                    ws.prod_confirm_input
                                        .update(cx, |i, cx| i.set_value("", window, cx));
                                    ws.execute_statements_checked_params(stmts, cx);
                                })),
                        )
                    }),
            );

        card
    }

    // =========================================================================
    // P3 (v0.12.0): Vim Mode, Custom Themes, Charts SVG, Session Monitor & AI
    // =========================================================================

    fn toggle_vim_mode(&mut self, cx: &mut Context<Self>) {
        self.vim_mode = !self.vim_mode;
        self.vim_insert = true;
        let _ = self
            .store
            .set_setting(VIM_MODE_KEY, if self.vim_mode { "true" } else { "false" });
        self.status_notice = Some(if self.vim_mode {
            "Vim mode enabled (click status pill to switch INSERT/NORMAL)".to_string()
        } else {
            "Vim mode disabled".to_string()
        });
        cx.notify();
    }

    fn apply_custom_theme(
        &mut self,
        def: CustomThemeDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        def.apply(Some(window), cx);
        Theme::global_mut(cx).mono_font_size = px(self.editor_font_size);
        self.active_custom_theme_id = Some(def.id.clone());
        self.status_notice = Some(format!("Applied custom theme '{}'", def.name));
        cx.notify();
    }

    fn export_active_theme_to_disk(&mut self, cx: &mut Context<Self>) {
        match export_preset_theme_json(self.theme_preset) {
            Ok(path) => {
                self.custom_themes = load_custom_themes();
                self.status_notice = Some(format!("Exported theme JSON to {}", path.display()));
            }
            Err(err) => {
                self.status_notice = Some(format!("Theme export failed: {err}"));
            }
        }
        cx.notify();
    }

    fn reload_custom_themes_from_disk(&mut self, cx: &mut Context<Self>) {
        self.custom_themes = load_custom_themes();
        self.status_notice = Some(format!(
            "Loaded {} custom theme(s) from {}",
            self.custom_themes.len(),
            custom_themes_dir().display()
        ));
        cx.notify();
    }

    fn set_ai_provider(
        &mut self,
        provider: AiProvider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai_provider = provider;
        let ep = provider.default_endpoint().to_string();
        let model = if provider == AiProvider::Ollama && !self.ollama_models.is_empty() {
            if self.ollama_models.contains(&self.ai_ollama_model) {
                self.ai_ollama_model.clone()
            } else {
                self.ollama_models[0].clone()
            }
        } else {
            provider.default_model().to_string()
        };
        let _ = self.store.set_setting(AI_PROVIDER_KEY, provider.id());
        let _ = self.store.set_setting(AI_ENDPOINT_KEY, &ep);
        let _ = self.store.set_setting(AI_MODEL_KEY, &model);
        if provider == AiProvider::Ollama {
            self.ai_ollama_model = model.clone();
            self.refresh_ollama_models(cx);
        }
        self.ai_endpoint_input
            .update(cx, |i, cx| i.set_value(ep, window, cx));
        self.ai_model_input
            .update(cx, |i, cx| i.set_value(model, window, cx));
        cx.notify();
    }

    fn refresh_ollama_models(&mut self, cx: &mut Context<Self>) {
        if self.ollama_models_loading {
            return;
        }
        let endpoint = self.ai_endpoint_input.read(cx).value().trim().to_string();
        let target_endpoint = if endpoint.is_empty() {
            AiProvider::Ollama.default_endpoint().to_string()
        } else {
            endpoint
        };
        self.ollama_models_loading = true;
        self.ollama_models_error = None;
        cx.notify();

        let task =
            runtime::runtime().spawn(async move { fetch_ollama_models(&target_endpoint).await });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.ollama_models_loading = false;
                match res {
                    Ok(Ok(models)) => {
                        ws.ollama_models_error = if models.is_empty() {
                            Some("No models pulled in Ollama (run `ollama pull <model>`)".into())
                        } else {
                            None
                        };
                        if !models.is_empty()
                            && (ws.ai_ollama_model.is_empty()
                                || !models.contains(&ws.ai_ollama_model))
                        {
                            ws.ai_ollama_model = models[0].clone();
                            let _ = ws.store.set_setting(AI_MODEL_KEY, &ws.ai_ollama_model);
                        }
                        ws.ollama_models = models;
                    }
                    Ok(Err(err)) => {
                        ws.ollama_models.clear();
                        ws.ollama_models_error = Some(err.to_string());
                    }
                    Err(err) => {
                        ws.ollama_models_error = Some(format!("Ollama fetch failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_ollama_model_picker(
        &self,
        id_prefix: &'static str,
        is_settings: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = if is_settings {
            self.ollama_dropdown_open_settings
        } else {
            self.ollama_dropdown_open_sidebar
        };
        let display_label = if self.ollama_models_loading {
            "Loading Ollama models...".to_string()
        } else if !self.ollama_models.is_empty() {
            if self.ollama_models.contains(&self.ai_ollama_model) {
                self.ai_ollama_model.clone()
            } else {
                self.ollama_models[0].clone()
            }
        } else if !self.ai_ollama_model.is_empty() {
            format!("{} (offline)", self.ai_ollama_model)
        } else {
            "No Ollama models".to_string()
        };

        let mut list = v_flex()
            .id(SharedString::from(format!("{id_prefix}-menu")))
            .w_full()
            .max_h(px(160.))
            .mt_1()
            .py_1()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .overflow_y_scroll();

        if self.ollama_models.is_empty() {
            list = list.child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.ollama_models_loading {
                        "Querying Ollama /api/tags..."
                    } else {
                        "No local models found. Start Ollama and click ↻."
                    }),
            );
        } else {
            for model in &self.ollama_models {
                let m = model.clone();
                let is_sel = self.ai_ollama_model == *model;
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("{id_prefix}-opt-{model}")))
                        .w_full()
                        .px_2p5()
                        .py_1()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .cursor_pointer()
                        .when(is_sel, |el| el.bg(cx.theme().sidebar_accent))
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.ai_ollama_model = m.clone();
                            let _ = ws.store.set_setting(AI_MODEL_KEY, &m);
                            ws.ai_model_input
                                .update(cx, |i, cx| i.set_value(m.clone(), window, cx));
                            if is_settings {
                                ws.ollama_dropdown_open_settings = false;
                            } else {
                                ws.ollama_dropdown_open_sidebar = false;
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if is_sel {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(model.clone()),
                        )
                        .when(is_sel, |row| {
                            row.child(div().text_xs().text_color(cx.theme().primary).child("✓"))
                        }),
                );
            }
        }

        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("{id_prefix}-trigger")))
                            .flex_1()
                            .h(px(26.))
                            .px_2()
                            .gap_1p5()
                            .items_center()
                            .justify_between()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(if is_open {
                                cx.theme().primary
                            } else {
                                cx.theme().border
                            })
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if is_settings {
                                    ws.ollama_dropdown_open_settings =
                                        !ws.ollama_dropdown_open_settings;
                                    if ws.ollama_dropdown_open_settings
                                        && ws.ollama_models.is_empty()
                                    {
                                        ws.refresh_ollama_models(cx);
                                    }
                                } else {
                                    ws.ollama_dropdown_open_sidebar =
                                        !ws.ollama_dropdown_open_sidebar;
                                    if ws.ollama_dropdown_open_sidebar
                                        && ws.ollama_models.is_empty()
                                    {
                                        ws.refresh_ollama_models(cx);
                                    }
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .truncate()
                                    .child(display_label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if is_open { "▴" } else { "▾" }),
                            ),
                    )
                    .child(
                        jb_icon_btn(
                            SharedString::from(format!("{id_prefix}-refresh")),
                            UiIcon::Refresh,
                            12.,
                            false,
                            None,
                            "Refresh Ollama Models",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.refresh_ollama_models(cx);
                        })),
                    ),
            )
            .when(is_open, |col| col.child(list))
            .when_some(self.ollama_models_error.clone(), |col, err| {
                col.child(
                    div()
                        .text_size(px(10.))
                        .text_color(cx.theme().warning)
                        .truncate()
                        .child(err),
                )
            })
    }

    fn export_active_chart_svg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(res) = self.active_tab().active_result() else {
            return;
        };
        let Some(series) = extract_chart_series(res, self.chart_y_col, 40) else {
            self.status_notice = Some("No numeric chart data to export".into());
            cx.notify();
            return;
        };
        let svg = build_chart_svg(&series, self.chart_kind);
        let suggested = format!("{}_chart.svg", series.y_col_name);
        let dir = self.scripts_dir.clone();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let res = std::fs::write(&path, svg);
            let _ = this.update(cx, |ws, cx| {
                ws.status_notice = Some(match res {
                    Ok(()) => format!("Exported chart SVG to {}", path.display()),
                    Err(e) => format!("SVG export failed: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn open_sessions_modal(&mut self, cx: &mut Context<Self>) {
        self.close_all_modals();
        self.show_sessions_modal = true;
        self.refresh_sessions(cx);
    }

    fn refresh_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            self.sessions_error = Some("Connect to a database first.".to_string());
            self.sessions_loading = false;
            cx.notify();
            return;
        };
        self.sessions_loading = true;
        self.sessions_error = None;
        cx.notify();

        let task = runtime::runtime().spawn(async move {
            let sessions = driver.load_sessions().await;
            let locks = driver.load_locks().await.unwrap_or_default();
            let roles = driver.load_roles().await.unwrap_or_default();
            (sessions, locks, roles)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.sessions_loading = false;
                match res {
                    Ok((Ok(list), locks, roles)) => {
                        ws.sessions_list = list;
                        ws.locks_list = locks;
                        ws.roles_list = roles;
                        ws.sessions_error = None;
                    }
                    Ok((Err(err), locks, roles)) => {
                        ws.locks_list = locks;
                        ws.roles_list = roles;
                        ws.sessions_error = Some(err.to_string());
                    }
                    Err(err) => {
                        ws.sessions_error = Some(format!("Session task failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn kill_server_session(&mut self, pid: String, cx: &mut Context<Self>) {
        let Some(driver) = self.active_driver() else {
            return;
        };
        let pid_clone = pid.clone();
        let task = runtime::runtime().spawn(async move { driver.kill_session(&pid_clone).await });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| match res {
                Ok(Ok(())) => {
                    ws.status_notice = Some(format!("Terminated session PID {pid}"));
                    ws.refresh_sessions(cx);
                }
                Ok(Err(err)) => {
                    ws.sessions_error = Some(err.to_string());
                    cx.notify();
                }
                Err(err) => {
                    ws.sessions_error = Some(format!("Kill session failed: {err}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_sessions_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let conn_name = self
            .active_entry()
            .map(|e| format!("{} ({})", e.config.name, e.config.engine().display_name()))
            .unwrap_or_else(|| "Active Connection".to_string());

        let mut rows_col = v_flex().w_full().gap_1();
        rows_col = rows_col.child(
            h_flex().w_full().pb_2().gap_1p5().items_center().children(
                [
                    (
                        ServerMonitorTab::Sessions,
                        format!("Sessions ({})", self.sessions_list.len()),
                    ),
                    (
                        ServerMonitorTab::Locks,
                        format!("Locks ({})", self.locks_list.len()),
                    ),
                    (
                        ServerMonitorTab::Roles,
                        format!("Roles & Grants ({})", self.roles_list.len()),
                    ),
                ]
                .into_iter()
                .map(|(tab, label)| {
                    let active = self.monitor_tab == tab;
                    Button::new(SharedString::from(format!("mon-tab-{tab:?}")))
                        .xsmall()
                        .with_variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .label(label)
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.monitor_tab = tab;
                            cx.notify();
                        }))
                }),
            ),
        );
        if self.sessions_loading {
            rows_col = rows_col.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Loading server sessions, locks & roles..."),
            );
        } else if self.monitor_tab == ServerMonitorTab::Locks {
            if self.locks_list.is_empty() {
                rows_col = rows_col.child(
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No active blocking locks reported."),
                );
            } else {
                for l in &self.locks_list {
                    let blocked_txt = l
                        .blocked_by_pid
                        .as_ref()
                        .map(|b| format!("BLOCKED BY {b}"))
                        .unwrap_or_else(|| {
                            if l.granted {
                                "GRANTED".into()
                            } else {
                                "WAITING".into()
                            }
                        });
                    rows_col = rows_col.child(
                        v_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .gap_0p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(cx.theme().primary)
                                            .child(format!("PID {}", l.pid)),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().foreground)
                                            .child(l.relation.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(l.mode.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if l.blocked_by_pid.is_some() {
                                                cx.theme().danger
                                            } else {
                                                cx.theme().success
                                            })
                                            .child(blocked_txt),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .truncate()
                                    .child(l.query.clone()),
                            ),
                    );
                }
            }
        } else if self.monitor_tab == ServerMonitorTab::Roles {
            if self.roles_list.is_empty() {
                rows_col = rows_col.child(
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("No database roles reported for this engine."),
                );
            } else {
                for r in &self.roles_list {
                    let flags = format!(
                        "{}{}",
                        if r.is_superuser { "SUPERUSER · " } else { "" },
                        if r.can_login { "LOGIN" } else { "NOLOGIN" }
                    );
                    let members = if r.member_of.is_empty() {
                        "—".to_string()
                    } else {
                        r.member_of.join(", ")
                    };
                    rows_col = rows_col.child(
                        h_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .justify_between()
                            .items_center()
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child(r.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(cx.theme().primary)
                                            .child(flags),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Member of: {members}")),
                            ),
                    );
                }
            }
        } else if self.sessions_list.is_empty() {
            rows_col = rows_col.child(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No active remote sessions reported (embedded engines SQLite/DuckDB/LibSQL do not expose server process lists)."),
            );
        } else {
            for s in &self.sessions_list {
                let pid_kill = s.pid.clone();
                rows_col = rows_col.child(
                    h_flex()
                        .w_full()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .rounded_md()
                        .bg(cx.theme().sidebar)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_0p5()
                                .overflow_hidden()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cx.theme().primary)
                                                .child(format!("PID {}", s.pid)),
                                        )
                                        .child(
                                            div()
                                                .text_color(cx.theme().foreground)
                                                .child(format!("{}@{}", s.user, s.database)),
                                        )
                                        .child(
                                            div()
                                                .px_1()
                                                .rounded_sm()
                                                .bg(cx.theme().secondary)
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("{} · {}", s.state, s.duration)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate()
                                        .child(if s.query.trim().is_empty() {
                                            "<idle>".to_string()
                                        } else {
                                            s.query.clone()
                                        }),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("kill-sess-{}", s.pid)))
                                .danger()
                                .xsmall()
                                .label("Kill")
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.kill_server_session(pid_kill.clone(), cx);
                                })),
                        ),
                );
            }
        }

        let card = v_flex()
            .id("sessions-modal-card")
            .size_full()
            .bg(cx.theme().popover)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2p5()
                    .justify_between()
                    .items_center()
                    .bg(cx.theme().sidebar)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(conn_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Inspect active backend queries and terminate stuck sessions"),
                            ),
                    )
                    .child(
                        Button::new("sessions-refresh-btn")
                            .secondary()
                            .xsmall()
                            .label("↻ Refresh")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.refresh_sessions(cx);
                            })),
                    ),
            )
            .when_some(self.sessions_error.clone(), |col, err| {
                let tokens = DataGripTokens::for_theme(cx);
                col.child(
                    div()
                        .mx_4()
                        .mt_2()
                        .p_2p5()
                        .rounded_md()
                        .bg(tokens.error_bg)
                        .border_1()
                        .border_color(tokens.error_border)
                        .text_xs()
                        .text_color(tokens.error_fg)
                        .child(err),
                )
            })
            .child(
                div()
                    .id("sessions-scroll-list")
                    .flex_1()
                    .p_3()
                    .overflow_y_scroll()
                    .child(rows_col),
            );

        card
    }

    fn run_ai_sql_request(&mut self, cx: &mut Context<Self>) {
        if !self.ai_enabled {
            self.ai_error = Some(
                "AI Assistant is disabled by default. Enable it first in Settings (⌘,) or below."
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let prompt = self.ai_prompt_input.read(cx).value().trim().to_string();
        if prompt.is_empty() {
            self.ai_error = Some("Enter a question or SQL task first.".to_string());
            cx.notify();
            return;
        }

        let endpoint = self.ai_endpoint_input.read(cx).value().trim().to_string();
        let model = if self.ai_provider == AiProvider::Ollama {
            self.ai_ollama_model.trim().to_string()
        } else {
            self.ai_model_input.read(cx).value().trim().to_string()
        };
        if model.is_empty() {
            self.ai_error = Some("Select an AI model first.".to_string());
            cx.notify();
            return;
        }
        let api_key = self.ai_key_input.read(cx).value().trim().to_string();
        let _ = self.store.set_setting(AI_ENDPOINT_KEY, &endpoint);
        let _ = self.store.set_setting(AI_MODEL_KEY, &model);

        let conn_name = self
            .active_entry()
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| "Unknown".to_string());
        let provider_label = self.ai_provider.label().to_string();
        let model_for_hist = model.clone();
        let prompt_for_hist = prompt.clone();

        let cfg = AiRequestConfig {
            provider: self.ai_provider,
            endpoint,
            model,
            api_key: (!api_key.is_empty()).then_some(api_key),
        };
        let engine = self.active_engine();
        let schemas = self.schemas.clone();
        let current_sql = self.active_tab().editor_state.read(cx).value().to_string();

        self.ai_loading = true;
        self.ai_show_history = false;
        self.ai_active_prompt = Some(prompt.clone());
        self.ai_error = None;
        cx.notify();

        let task = runtime::runtime().spawn(async move {
            generate_sql_with_ai(&cfg, engine, &schemas, &current_sql, &prompt).await
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |ws, cx| {
                ws.ai_loading = false;
                match res {
                    Ok(Ok(reply)) => {
                        let extracted_sql = extract_sql_from_reply(&reply);
                        let _ = ws.store.record_ai_history(&NewAiHistoryEntry {
                            connection_name: conn_name,
                            engine,
                            provider: provider_label,
                            model: model_for_hist,
                            prompt: prompt_for_hist,
                            response: reply.clone(),
                            extracted_sql,
                        });
                        ws.ai_history = ws.store.list_ai_history(100).unwrap_or_default();
                        ws.ai_response = reply;
                        ws.ai_error = None;
                    }
                    Ok(Err(err)) => {
                        ws.ai_error = Some(err.to_string());
                    }
                    Err(err) => {
                        ws.ai_error = Some(format!("AI request task failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_ai_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let extracted_sql = if self.ai_response.is_empty() {
            String::new()
        } else {
            extract_sql_from_reply(&self.ai_response)
        };
        let sql_for_insert = extracted_sql.clone();
        let sql_for_copy = extracted_sql.clone();

        let header = h_flex()
            .w_full()
            .h(px(32.))
            .flex_shrink_0()
            .px_2p5()
            .justify_between()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(render_ui_icon(UiIcon::AiSpark, 13., cx.theme().primary))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child("AI Assistant"),
                    )
                    .when(self.ai_enabled, |row| {
                        row.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().secondary)
                                .text_size(px(9.))
                                .text_color(cx.theme().muted_foreground)
                                .child("Schema-Only"),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_0p5()
                    .items_center()
                    .child(
                        jb_icon_btn(
                            "ai-sidebar-settings-btn",
                            UiIcon::Settings,
                            13.,
                            false,
                            None,
                            "AI Assistant Settings",
                            None,
                            cx,
                        )
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.open_settings_at(SettingsCategory::AiAssistant, cx);
                        })),
                    )
                    .child(
                        Button::new("ai-close-btn")
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.show_ai_sidebar = false;
                                cx.notify();
                            })),
                    ),
            );

        // When AI Assistant is disabled, show ONLY the enable button (no model controls, history, or composer).
        if !self.ai_enabled {
            return v_flex()
                .id("ai-assistant-sidebar")
                .size_full()
                .overflow_hidden()
                .bg(cx.theme().sidebar)
                .border_l_1()
                .border_color(cx.theme().sidebar_border)
                .child(header)
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .p_5()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(render_ui_icon(UiIcon::AiSpark, 24., cx.theme().primary))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child("AI SQL Assistant is disabled"),
                        )
                        .child(
                            Button::new("ai-sidebar-enable-only-btn")
                                .primary()
                                .small()
                                .label("Enable AI Assistant")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.ai_enabled = true;
                                    let _ = ws.store.set_setting(AI_ENABLED_KEY, "true");
                                    ws.ai_error = None;
                                    if ws.ai_provider == AiProvider::Ollama {
                                        ws.refresh_ollama_models(cx);
                                    }
                                    ws.ai_prompt_input.update(cx, |i, cx| i.focus(window, cx));
                                    cx.notify();
                                })),
                        ),
                );
        }

        let history_count = self.ai_history.len();
        let controls = v_flex()
            .w_full()
            .flex_shrink_0()
            .px_2p5()
            .py_2()
            .gap_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            // Chat / History segmented switcher
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("ai-tab-chat")
                                    .xsmall()
                                    .with_variant(if !self.ai_show_history {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("Chat")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.ai_show_history = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ai-tab-history")
                                    .xsmall()
                                    .with_variant(if self.ai_show_history {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label(format!("History ({history_count})"))
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.ai_show_history = true;
                                        ws.ai_history =
                                            ws.store.list_ai_history(100).unwrap_or_default();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("ai-modal-prov-ollama")
                                    .xsmall()
                                    .with_variant(if self.ai_provider == AiProvider::Ollama {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .label("Ollama")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.set_ai_provider(AiProvider::Ollama, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("ai-modal-prov-openai")
                                    .xsmall()
                                    .with_variant(
                                        if self.ai_provider == AiProvider::OpenAiCompatible {
                                            ButtonVariant::Primary
                                        } else {
                                            ButtonVariant::Secondary
                                        },
                                    )
                                    .label("OpenAI")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.set_ai_provider(
                                            AiProvider::OpenAiCompatible,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(if self.ai_provider == AiProvider::Ollama {
                self.render_ollama_model_picker("sidebar-ollama", false, cx)
                    .into_any_element()
            } else {
                Input::new(&self.ai_model_input).xsmall().into_any_element()
            });

        let main_scroll_area: AnyElement = if self.ai_show_history {
            let mut list = v_flex().w_full().gap_2();
            if self.ai_history.is_empty() {
                list = list.child(
                    v_flex()
                        .w_full()
                        .p_3()
                        .gap_1()
                        .rounded_md()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child("No AI history yet"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Prompts and generated SQL replies are saved here automatically."),
                        ),
                );
            } else {
                list = list.child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{history_count} saved prompt(s)")),
                        )
                        .child(
                            Button::new("ai-hist-clear-all")
                                .ghost()
                                .xsmall()
                                .label("Clear All")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    let _ = ws.store.clear_ai_history();
                                    ws.ai_history.clear();
                                    cx.notify();
                                })),
                        ),
                );

                for item in self.ai_history.clone() {
                    let entry_id = item.id;
                    let prompt_open = item.prompt.clone();
                    let resp_open = item.response.clone();
                    let sql_insert = if item.extracted_sql.is_empty() {
                        item.response.clone()
                    } else {
                        item.extracted_sql.clone()
                    };
                    let sql_copy = sql_insert.clone();
                    let ts_short = item
                        .created_at
                        .get(0..16)
                        .unwrap_or(&item.created_at)
                        .replace('T', " ");
                    let preview_sql = item
                        .extracted_sql
                        .lines()
                        .take(3)
                        .collect::<Vec<_>>()
                        .join("\n");

                    list =
                        list.child(
                            v_flex()
                                .id(SharedString::from(format!("ai-hist-card-{entry_id}")))
                                .w_full()
                                .p_2p5()
                                .gap_1p5()
                                .rounded_md()
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .justify_between()
                                        .items_start()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().foreground)
                                                .child(item.prompt.clone()),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-del-{entry_id}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("×")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                let _ = ws.store.delete_ai_history_entry(entry_id);
                                                ws.ai_history.retain(|h| h.id != entry_id);
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} · {} · {}",
                                            item.engine.display_name(),
                                            item.model,
                                            ts_short
                                        )),
                                )
                                .when(!preview_sql.is_empty(), |card| {
                                    card.child(
                                        div()
                                            .w_full()
                                            .px_2()
                                            .py_1()
                                            .rounded_sm()
                                            .bg(cx.theme().sidebar)
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_size(px(11.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(preview_sql),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-open-{entry_id}"
                                            )))
                                            .secondary()
                                            .xsmall()
                                            .label("View")
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.ai_active_prompt = Some(prompt_open.clone());
                                                ws.ai_response = resp_open.clone();
                                                ws.ai_error = None;
                                                ws.ai_show_history = false;
                                                ws.ai_prompt_input.update(cx, |i, cx| {
                                                    i.set_value(prompt_open.clone(), window, cx);
                                                });
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-insert-{entry_id}"
                                            )))
                                            .primary()
                                            .xsmall()
                                            .label("Insert SQL")
                                            .on_click(cx.listener(move |ws, _, window, cx| {
                                                ws.open_sql_in_new_tab(
                                                    "ai_query.sql",
                                                    sql_insert.clone(),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "ai-hist-copy-{entry_id}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .label("Copy")
                                            .on_click(cx.listener(move |ws, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    sql_copy.clone(),
                                                ));
                                                ws.status_notice =
                                                    Some("Copied AI SQL to clipboard".into());
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        );
                }
            }

            div()
                .id("ai-history-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .p_2p5()
                .overflow_y_scroll()
                .child(list)
                .into_any_element()
        } else {
            let tokens = DataGripTokens::for_theme(cx);
            let chat_content = v_flex()
                .w_full()
                .gap_2()
                .when_some(self.ai_error.clone(), |col, err| {
                    col.child(
                        div()
                            .p_2p5()
                            .rounded_md()
                            .bg(tokens.error_bg)
                            .border_1()
                            .border_color(tokens.error_border)
                            .text_xs()
                            .text_color(tokens.error_fg)
                            .child(err),
                    )
                })
                .when_some(self.ai_active_prompt.clone(), |col, prompt_txt| {
                    col.child(
                        v_flex()
                            .w_full()
                            .p_2p5()
                            .gap_0p5()
                            .rounded_md()
                            .bg(cx.theme().sidebar_accent)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().muted_foreground)
                                    .child("YOU"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(prompt_txt),
                            ),
                    )
                })
                .when(self.ai_loading, |col| {
                    col.child(
                        h_flex()
                            .p_2p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(render_ui_icon(UiIcon::AiSpark, 12., cx.theme().primary))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Generating SQL from schema context..."),
                            ),
                    )
                })
                .when(self.ai_response.is_empty() && !self.ai_loading, |col| {
                    col.child(
                        v_flex()
                            .p_3()
                            .gap_1p5()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Ask in natural language"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Sends table & column metadata only — never table rows. Zero telemetry."),
                            )
                            .child(
                                div()
                                    .pt_1()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "Context: {} · {} schema(s) attached",
                                        self.active_engine().display_name(),
                                        self.schemas.len()
                                    )),
                            ),
                    )
                })
                .when(!self.ai_response.is_empty(), |col| {
                    col.child(
                        v_flex()
                            .w_full()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("ai-response-box")
                                    .w_full()
                                    .p_2p5()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(self.ai_response.clone()),
                            )
                            .when(!extracted_sql.is_empty(), |card| {
                                card.child(
                                    h_flex()
                                        .w_full()
                                        .px_2()
                                        .py_1p5()
                                        .gap_1p5()
                                        .items_center()
                                        .justify_between()
                                        .bg(cx.theme().sidebar)
                                        .border_t_1()
                                        .border_color(cx.theme().border)
                                        .child(
                                            h_flex()
                                                .gap_1()
                                                .child(
                                                    Button::new("ai-insert-sql-btn")
                                                        .primary()
                                                        .xsmall()
                                                        .label("Insert into Console")
                                                        .on_click(cx.listener(
                                                            move |ws, _, window, cx| {
                                                                ws.open_sql_in_new_tab(
                                                                    "ai_query.sql",
                                                                    sql_for_insert.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("ai-copy-sql-btn")
                                                        .secondary()
                                                        .xsmall()
                                                        .label("Copy SQL")
                                                        .on_click(cx.listener(
                                                            move |ws, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        sql_for_copy.clone(),
                                                                    ),
                                                                );
                                                                ws.status_notice = Some(
                                                                    "Copied AI SQL to clipboard"
                                                                        .into(),
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            Button::new("ai-clear-resp-btn")
                                                .ghost()
                                                .xsmall()
                                                .label("Clear")
                                                .on_click(cx.listener(|ws, _, _, cx| {
                                                    ws.ai_response.clear();
                                                    ws.ai_active_prompt = None;
                                                    ws.ai_error = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            }),
                    )
                });

            div()
                .id("ai-sidebar-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .p_2p5()
                .overflow_y_scroll()
                .child(chat_content)
                .into_any_element()
        };

        v_flex()
            .id("ai-assistant-sidebar")
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_color(cx.theme().sidebar_border)
            .child(header)
            .child(controls)
            .child(main_scroll_area)
            // Bottom Prompt Composer (Enter submits, Shift+Enter inserts newline)
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .p_2p5()
                    .gap_1p5()
                    .bg(cx.theme().background)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .w_full()
                            .h(px(76.))
                            .rounded_md()
                            .bg(cx.theme().sidebar)
                            .border_1()
                            .border_color(cx.theme().border)
                            .overflow_hidden()
                            .child(
                                Editor::new(&self.ai_prompt_input)
                                    .bordered(false)
                                    .h(relative(1.)),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{} · ↵ send · ⇧↵ newline",
                                        self.active_engine().display_name()
                                    )),
                            )
                            .child(
                                Button::new("ai-generate-btn")
                                    .primary()
                                    .xsmall()
                                    .label(if self.ai_loading {
                                        "Generating..."
                                    } else {
                                        "Generate SQL"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        if !ws.ai_loading {
                                            ws.run_ai_sql_request(cx);
                                        }
                                    })),
                            ),
                    ),
            )
    }
}

impl Focusable for OpenGripWorkspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for OpenGripWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus_results {
            self.pending_focus_results = false;
            self.results_focus_handle.focus(window, cx);
        }
        if let Some(target_tab_id) = self.pending_open_export_tab {
            if let Some(tab) = self.tabs.iter().find(|t| t.id == target_tab_id) {
                if !tab.is_running && tab.active_result().is_some() {
                    self.pending_open_export_tab = None;
                    self.open_export_modal_all_rows(window, cx);
                } else if !tab.is_running && tab.last_error.is_some() {
                    self.pending_open_export_tab = None;
                }
            } else {
                self.pending_open_export_tab = None;
            }
        }
        // Lazily hydrate Query Parameters modal inputs when opened without a Window reference
        if self.show_params_modal
            && self.param_inputs.is_empty()
            && !self.pending_param_statements.is_empty()
        {
            let joined = self.pending_param_statements.join("\n;\n");
            let names = unique_param_names(&joined);
            for (idx, name) in names.into_iter().enumerate() {
                let default_val = self
                    .recent_param_values
                    .get(&name)
                    .cloned()
                    .unwrap_or_default();
                let inp = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(format!("Value for :{name}"))
                        .default_value(default_val)
                });
                if idx == 0 {
                    inp.update(cx, |i, cx| i.focus(window, cx));
                }
                self.param_inputs.push((name, inp));
            }
        }

        self.sync_native_dialog_window(cx);

        v_flex()
            .relative()
            .size_full()
            .key_context("OpenGrip")
            .track_focus(&self.focus_handle)
            .on_drop(cx.listener(|ws, paths: &ExternalPaths, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.handle_dropped_paths(paths, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &RunQuery, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.run_active_tab_smart(cx);
            }))
            .on_action(cx.listener(|ws, _: &RunScript, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.run_active_tab_full_script(cx);
            }))
            .on_action(cx.listener(|ws, _: &ExplainQuery, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.explain_active_query(cx);
            }))
            .on_action(cx.listener(|ws, _: &FormatSql, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.format_active_sql(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ExpandSelectStar, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.refactor_expand_select_star(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &QualifyColumns, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.refactor_qualify_columns(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ExtractCte, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.refactor_extract_cte(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &CancelQuery, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.cancel_active_query(cx);
            }))
            .on_action(cx.listener(|ws, _: &TogglePalette, window, cx| {
                if ws.show_palette {
                    ws.close_palette(window, cx);
                } else if !ws.has_open_modal() {
                    ws.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ToggleConnect, window, cx| {
                if ws.show_connect_modal {
                    ws.show_connect_modal = false;
                    ws.editing_connection_id = None;
                    ws.connect_engine_dropdown_open = false;
                    cx.notify();
                } else if !ws.has_open_modal() {
                    ws.open_new_connection_modal(window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &OpenSettings, _, cx| {
                if ws.show_settings_modal {
                    ws.show_settings_modal = false;
                    cx.notify();
                } else if !ws.has_open_modal() {
                    ws.open_settings_modal(cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &OpenAbout, _, cx| {
                if ws.show_about_modal {
                    ws.show_about_modal = false;
                    cx.notify();
                } else if !ws.has_open_modal() {
                    ws.close_all_modals();
                    ws.show_about_modal = true;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|_ws, _: &MinimizeWindow, window, _cx| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_ws, _: &ZoomWindow, window, _cx| {
                window.zoom_window();
            }))
            .on_action(cx.listener(|_ws, _: &ToggleFullScreen, window, _cx| {
                window.toggle_fullscreen();
            }))
            .on_action(cx.listener(|ws, _: &ToggleSidebar, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.show_sidebar = !ws.show_sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ToggleResultsLayout, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.toggle_results_layout(cx);
            }))
            .on_action(cx.listener(|ws, _: &ToggleChartView, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.show_chart_view = !ws.show_chart_view;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ToggleTranspose, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.toggle_transpose_active_grid(cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenTransfer, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.open_transfer_modal(cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenErDiagram, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.close_all_modals();
                ws.show_er_modal = true;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &OpenSchemaDiff, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.open_schema_diff_modal(cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenDataCompare, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.open_data_compare_modal(cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenTableDesigner, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.close_all_modals();
                ws.show_table_designer_modal = true;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &OpenDumpRestore, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.close_all_modals();
                ws.dump_tools = detect_native_dump_tools();
                ws.dump_status = None;
                ws.show_dump_modal = true;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &OpenImportWizard, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.close_all_modals();
                ws.import_wizard_status = None;
                ws.show_import_wizard_modal = true;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &OpenSessionMonitor, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.open_sessions_modal(cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenAiAssistant, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.show_ai_sidebar = !ws.show_ai_sidebar;
                ws.ai_error = None;
                if ws.show_ai_sidebar {
                    if ws.ai_provider == AiProvider::Ollama {
                        ws.refresh_ollama_models(cx);
                    }
                    ws.ai_prompt_input.update(cx, |i, cx| i.focus(window, cx));
                }
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &OpenDbSearch, window, cx| {
                if ws.show_db_search_modal {
                    ws.show_db_search_modal = false;
                    cx.notify();
                } else if !ws.has_open_modal() {
                    ws.open_db_search_modal(window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &NewTab, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.new_console_tab(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &CloseTab, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                let idx = ws.active_tab_idx;
                ws.close_tab(idx, cx);
            }))
            .on_action(cx.listener(|ws, _: &SaveScript, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                if ws.active_tab().pending_edits_count() > 0 {
                    ws.open_diff_modal(window, cx);
                } else {
                    ws.save_active_tab_script(window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &RefreshSchema, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.refresh_schema(cx);
            }))
            .on_action(cx.listener(|ws, _: &DismissOverlay, window, cx| {
                if ws.inline_edit_active {
                    ws.inline_edit_active = false;
                    ws.results_focus_handle.focus(window, cx);
                    cx.notify();
                } else if ws.show_params_modal {
                    ws.show_params_modal = false;
                    ws.pending_param_statements.clear();
                    ws.param_inputs.clear();
                    cx.notify();
                } else if ws.database_dropdown_pos.is_some() {
                    ws.database_dropdown_pos = None;
                    cx.notify();
                } else if ws.schema_dropdown_pos.is_some() {
                    ws.schema_dropdown_pos = None;
                    cx.notify();
                } else if ws.copy_format_menu_pos.is_some() {
                    ws.copy_format_menu_pos = None;
                    cx.notify();
                } else if ws.renaming_tab_id.is_some() {
                    ws.renaming_tab_id = None;
                    cx.notify();
                } else if ws.editor_context_menu.is_some() {
                    ws.editor_context_menu = None;
                    cx.notify();
                } else if ws.tab_context_menu.is_some() {
                    ws.tab_context_menu = None;
                    cx.notify();
                } else if ws.history_context_menu.is_some() {
                    ws.history_context_menu = None;
                    cx.notify();
                } else if ws.history_detail_entry.is_some() {
                    ws.history_detail_entry = None;
                    cx.notify();
                } else if ws.conn_context_menu.is_some() {
                    ws.conn_context_menu = None;
                    cx.notify();
                } else if ws.table_context_menu.is_some() {
                    ws.table_context_menu = None;
                    cx.notify();
                } else if ws.confirm_delete_connection.is_some() {
                    ws.confirm_delete_connection = None;
                    cx.notify();
                } else if ws.show_sessions_modal {
                    ws.show_sessions_modal = false;
                    cx.notify();
                } else if ws.show_prod_confirm_modal {
                    ws.show_prod_confirm_modal = false;
                    ws.prod_confirm_statements.clear();
                    cx.notify();
                } else if ws.show_table_designer_modal {
                    ws.show_table_designer_modal = false;
                    cx.notify();
                } else if ws.show_dump_modal {
                    ws.show_dump_modal = false;
                    cx.notify();
                } else if ws.show_import_wizard_modal {
                    ws.show_import_wizard_modal = false;
                    cx.notify();
                } else if ws.show_db_search_modal {
                    ws.show_db_search_modal = false;
                    cx.notify();
                } else if ws.show_data_compare_modal {
                    ws.show_data_compare_modal = false;
                    cx.notify();
                } else if ws.show_transfer_modal {
                    ws.show_transfer_modal = false;
                    cx.notify();
                } else if ws.show_export_modal {
                    ws.show_export_modal = false;
                    cx.notify();
                } else if ws.show_about_modal {
                    ws.show_about_modal = false;
                    cx.notify();
                } else if ws.ollama_dropdown_open_settings {
                    ws.ollama_dropdown_open_settings = false;
                    cx.notify();
                } else if ws.show_settings_modal {
                    ws.show_settings_modal = false;
                    cx.notify();
                } else if ws.connect_engine_dropdown_open {
                    ws.connect_engine_dropdown_open = false;
                    cx.notify();
                } else if ws.show_connect_modal {
                    ws.show_connect_modal = false;
                    ws.editing_connection_id = None;
                    ws.connect_error = None;
                    ws.connect_test_result = None;
                    cx.notify();
                } else if ws.show_diff_modal {
                    ws.show_diff_modal = false;
                    cx.notify();
                } else if ws.show_insert_modal {
                    ws.show_insert_modal = false;
                    cx.notify();
                } else if ws.show_er_modal {
                    ws.show_er_modal = false;
                    cx.notify();
                } else if ws.show_ddl_modal {
                    ws.show_ddl_modal = false;
                    cx.notify();
                } else if ws.show_schema_diff_modal {
                    ws.show_schema_diff_modal = false;
                    cx.notify();
                } else if ws.show_palette {
                    ws.close_palette(window, cx);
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
            .on_action(cx.listener(|ws, _: &CopyGridSelection, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.copy_selection_formatted(cx);
            }))
            .on_action(cx.listener(|ws, _: &SelectAllGrid, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.select_all_grid_cells(cx);
            }))
            .on_action(cx.listener(|ws, _: &EditSelectedCell, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.open_inline_cell_editor(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &JumpToForeignKey, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.jump_to_selected_foreign_key(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &GoToDefinition, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.go_to_definition_at_cursor(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &Quit, window, cx| {
                ws.persist_all_consoles(cx);
                ws.persist_window_size(window.viewport_size());
                cx.quit();
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_toolbar(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(self.render_tool_rail(cx))
                    .child(div().flex_1().h_full().overflow_hidden().child({
                        let editor_results: AnyElement = if self.results_on_right {
                            h_resizable("editor-results-split-h")
                                .child(
                                    resizable_panel()
                                        .size(px(460.))
                                        .size_range(px(240.)..px(900.))
                                        .child(self.render_editor_pane(cx)),
                                )
                                .child(resizable_panel().child(self.render_results_pane(cx)))
                                .into_any_element()
                        } else {
                            v_resizable("editor-results-split")
                                .child(
                                    resizable_panel()
                                        .size(px(260.))
                                        .size_range(px(110.)..px(580.))
                                        .child(self.render_editor_pane(cx)),
                                )
                                .child(resizable_panel().child(self.render_results_pane(cx)))
                                .into_any_element()
                        };

                        let center_with_left: AnyElement = if self.show_sidebar {
                            h_resizable("main-horizontal-split")
                                .child(
                                    resizable_panel()
                                        .size(px(270.))
                                        .size_range(px(190.)..px(460.))
                                        .child(self.render_sidebar(cx)),
                                )
                                .child(resizable_panel().child(editor_results))
                                .into_any_element()
                        } else {
                            editor_results
                        };

                        if self.show_ai_sidebar {
                            h_resizable("main-ai-right-split")
                                .child(resizable_panel().child(center_with_left))
                                .child(
                                    resizable_panel()
                                        .size(px(340.))
                                        .size_range(px(260.)..px(560.))
                                        .child(self.render_ai_sidebar(cx)),
                                )
                                .into_any_element()
                        } else {
                            center_with_left
                        }
                    }))
                    .child(self.render_right_tool_rail(cx)),
            )
            .child(self.render_status_bar(cx))
            // Transient context menus & popovers (suppressed whenever a modal dialog is open)
            .when(
                !self.has_open_modal() && self.has_transient_menu(),
                |this| {
                    this.child(
                        deferred(
                            div()
                                .id("transient-menu-layer")
                                .absolute()
                                .inset_0()
                                .size_full()
                                .occlude()
                                .when_some(self.editor_context_menu, |d, pos| {
                                    d.child(self.render_editor_context_menu(pos, cx))
                                })
                                .when_some(self.tab_context_menu, |d, (tab_id, pos)| {
                                    d.child(self.render_tab_context_menu(tab_id, pos, cx))
                                })
                                .when_some(self.history_context_menu, |d, (entry_id, pos)| {
                                    d.child(self.render_history_context_menu(entry_id, pos, cx))
                                })
                                .when_some(self.conn_context_menu, |d, (conn_id, pos)| {
                                    d.child(self.render_connection_context_menu(conn_id, pos, cx))
                                })
                                .when_some(self.table_context_menu.as_ref(), |d, (tbl, pos)| {
                                    d.child(self.render_table_context_menu(tbl, *pos, cx))
                                })
                                .when_some(self.copy_format_menu_pos, |d, pos| {
                                    d.child(self.render_copy_format_menu(pos, cx))
                                })
                                .when_some(self.database_dropdown_pos, |d, pos| {
                                    d.child(self.render_database_dropdown(pos, cx))
                                })
                                .when_some(self.schema_dropdown_pos, |d, pos| {
                                    d.child(self.render_schema_dropdown(pos, cx))
                                }),
                        )
                        .with_priority(30),
                    )
                },
            )
            // Global Modal Isolation Shield: paints above all workspace surfaces & occludes all
            // background clicks, hovers, right-clicks, drag handles, tooltips, and scroll wheels.
            // Native macOS dialog windows float above this shield; clicking the dimmed workspace
            // refocuses the active dialog window.
            .when(self.has_open_modal(), |this| {
                let is_native_dialog = self.active_dialog_kind().is_some();
                this.child(
                    deferred(
                        div()
                            .id("global-modal-shield")
                            .absolute()
                            .inset_0()
                            .size_full()
                            .occlude()
                            .when(is_native_dialog, |d| d.bg(hsla(0., 0., 0., 0.25)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|ws, _, _, cx| {
                                    cx.stop_propagation();
                                    if let DialogWindowState::Open(_, handle) =
                                        ws.dialog_window_state
                                    {
                                        cx.defer(move |cx| {
                                            let _ = handle.update(cx, |_, window, _| {
                                                window.activate_window()
                                            });
                                        });
                                    }
                                }),
                            )
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .on_mouse_move(|_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .when(self.show_palette, |d| {
                                d.child(self.render_palette_overlay(cx))
                            }),
                    )
                    .with_priority(50),
                )
            })
    }
}

fn parse_console_number(title: &str) -> Option<usize> {
    title
        .strip_prefix("console-")
        .and_then(|s| s.strip_suffix(".sql"))
        .and_then(|n| n.parse::<usize>().ok())
}
