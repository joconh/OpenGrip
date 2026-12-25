use crate::ai::{
    AiChatMessage, AiProvider, AiRequestConfig, AiRole, SqlDiffLineKind, build_explain_plan_prompt,
    build_fix_error_prompt, compute_sql_line_diff, extract_sql_from_reply, fetch_ollama_models,
    stream_sql_with_ai,
};
use crate::assets::{
    SchemaObjectIcon, UiIcon, render_engine_icon, render_object_icon, render_tree_chevron,
    render_ui_icon,
};
use crate::charts::{ChartKind, build_chart_svg, extract_chart_series, render_chart_canvas};
use crate::keymap::{
    CustomKeybindings, KeymapPreset, Platform, ShortcutId, effective_keystroke,
    effective_shortcut_label, find_keybinding_conflicts, format_keystroke_label,
    keystroke_from_key_down, reapply_keybindings,
};
use crate::m1_helpers::{
    format_hex_dump, format_json_preview, format_xml_preview, minify_json_value,
};
use crate::palette::{
    ExportFormat, PaletteAction, PaletteItem, PaletteTab, build_palette_items_for_tab_ext,
};
use crate::popover_menu::{
    ActivePopover, ExplorerNodeMenuKind, clamp_popover_origin, popover_card, popover_divider,
    popover_item, popover_section_header,
};
use crate::runtime;
use crate::scratch::{
    ScratchLanguage, ScratchLanguageChoice, detect_scratch_language, format_scratch_content,
};
use crate::sql_lsp::{
    SharedActiveSchema, SharedEngine, SharedLiveTemplates, SharedPlugins, SharedSchemas,
    SqlLspProvider, sync_editor_fold_regions,
};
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
    ActiveTheme as _, Disableable as _, ResizableState, Sizable as _, Theme, h_flex, h_resizable,
    resizable_panel, v_flex, v_resizable,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_core::{
    AuthType, CellEdit, CellSelectionStats, CellValue, ColumnInputKind, ConnectionConfig,
    ConnectionTarget, CsvDelimiter, DataExtractorFormat, DatabaseDriver, DbError, EngineKind,
    EnvironmentTag, ExportOptions, ForeignKeyInfo, LockInfo, OracleConnectionType,
    ReverseForeignKeyRef, RoleInfo, SchemaInfo, SessionInfo, SqlAuditCategory, SqlAuditEntry,
    SshAuth, SshTunnelConfig, SslMode, StructuredConnectionFields, TableInfo, TableKind,
    build_table_query, calendar_month_grid, classify_column_type, classify_column_type_with_meta,
    csv_to_insert_statements, extract_check_in_values, find_referencing_foreign_keys,
    find_table_in_schemas, limited_select, parse_connection_url_any, parse_time_hms_ms,
    qualified_table, quote_ident_for, sql_literal, validate_and_parse_cell_input,
};
use opengrip_sql::{
    AlterTableOp, CompareDirection, CompareOptions, DataDiff, DefinitionTarget, ErDiagram,
    ErLayeredLayout, LiveTemplate, RoutineParam, RowDiffKind, SafetyWarning, SchemaDiff,
    ScriptUsage, analyze_sql, bind_query_params_batch, build_count_query,
    build_execute_routine_sql, build_explain_analyze_sql, build_explain_sql,
    builtin_sql_live_templates, compare_explain_plans, compare_query_results_with_options,
    diff_schemas, expand_select_star, extract_single_select_table, extract_subquery_to_cte,
    find_usages_in_sources, format_sql, generate_add_column_sql, generate_alter_table_sql,
    generate_sqlite_table_rebuild_sql, generate_sync_sql_for_selection, generate_table_ddl,
    is_explain_analyze_mutating, parse_explain_result_with_mode, parse_routine_parameters,
    qualify_columns, rename_sql_identifier, resolve_definition_at_offset, split_statements_for,
    statement_at_offset_for, statement_range_at_offset_for, supports_explain_analyze,
    unique_param_names, wrap_paginated_select,
};
use opengrip_storage::{
    AiHistoryEntry, CachedConnectionMetadata, CustomExportTemplate, DetectedDataGripDir,
    DumpOptions, GitRepoStatus, ImportColumnMapping, ImportParseOptions, NativeDumpTools,
    NewAiHistoryEntry, NewHistoryEntry, OpenGripPlugin, ParsedImportData, PasswordStorageBackend,
    QueryHistoryEntry, SavedConsole, SavedScript, SavedSnippet, WorkspaceStore,
    build_import_inserts_mapped, build_native_dump_command, default_plugins_dir,
    default_scratches_dir, default_scripts_dir, detect_datagrip_dirs, detect_native_dump_tools,
    export_connections_json, git_checkout_branch, git_diff_file, git_discard_file,
    git_list_branches, git_stage_and_commit, git_stage_file, git_status, import_connections_json,
    import_from_datagrip_path, infer_create_table_sql_mapped, install_sample_plugin,
    list_scratches, list_scripts, load_plugins, map_column_type, next_scratch_path,
    parse_github_release_json, parse_import_file_with_options, read_script,
    rename_scratch_extension, render_plugin_template, sort_tables_by_fk_dependencies, write_script,
    write_sql_dump_footer, write_sql_dump_header, write_sql_dump_table_chunk,
    write_sql_dump_table_ddl, write_xlsx_file,
};
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

mod chrome;
mod connections;
mod editor;
mod explorer;
mod results;
mod tools;

const DEFAULT_MAX_ROWS: usize = 500;
const SCRIPTS_DIR_SETTING_KEY: &str = "scripts_dir";
const THEME_SETTING_KEY: &str = "theme_preset";
const ACTIVE_CUSTOM_THEME_KEY: &str = "active_custom_theme_id";
const SHOW_SIDEBAR_KEY: &str = "show_sidebar";
const SHOW_RESULTS_PANE_KEY: &str = "show_results_pane";
const MAX_ROWS_SETTING_KEY: &str = "max_rows";
const COPY_FORMAT_SETTING_KEY: &str = "copy_format";
const EDITOR_FONT_SIZE_KEY: &str = "editor_font_size";
const GRID_FONT_SIZE_KEY: &str = "grid_font_size";
const COMPACT_ROWS_KEY: &str = "compact_rows";
const SHOW_DEMO_CONNECTION_KEY: &str = "show_demo_connection";
const LAST_ACTIVE_CONNECTION_KEY: &str = "last_active_connection_id";
const HIDDEN_SCHEMAS_KEY: &str = "hidden_schemas_by_conn";
const SCHEMA_VIS_CONFIGURED_KEY: &str = "schema_vis_configured_conns";
const HIDDEN_DATABASES_KEY: &str = "hidden_databases_by_conn";
const RESULTS_ON_RIGHT_KEY: &str = "results_on_right";
const KEYMAP_PRESET_KEY: &str = "keymap_preset";
const CUSTOM_KEYBINDINGS_KEY: &str = "custom_keybindings";
const AI_ENABLED_KEY: &str = "ai_enabled";
const AI_PROVIDER_KEY: &str = "ai_provider";
const AI_ENDPOINT_KEY: &str = "ai_endpoint";
const AI_MODEL_KEY: &str = "ai_model";
const CUSTOM_TPL_HEADER_KEY: &str = "custom_tpl_header";
const CUSTOM_TPL_ROW_KEY: &str = "custom_tpl_row";
const CUSTOM_TPL_FOOTER_KEY: &str = "custom_tpl_footer";
const CUSTOM_LIVE_TEMPLATES_KEY: &str = "custom_live_templates";
const LEFT_TOOL_WINDOW_KEY: &str = "ui.left_tool_window";
const SHOW_AI_SIDEBAR_KEY: &str = "ui.show_ai_sidebar";
const OPEN_SCRATCHES_KEY: &str = "ui.open_scratches_json";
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
        RenameSymbol,
        SelectNextOccurrence,
        JumpToMatchingBracket,
        FoldAll,
        UnfoldAll,
        ToggleFold,
        ExpandSelectStar,
        QualifyColumns,
        ExtractCte,
        CancelQuery,
        TogglePalette,
        OpenPaletteActions,
        OpenPaletteConnections,
        OpenPaletteObjects,
        PaletteNextTab,
        PalettePrevTab,
        ToggleConnect,
        ToggleSidebar,
        ToggleResultsLayout,
        ToggleChartView,
        ToggleTranspose,
        ToggleInspector,
        ToggleTheme,
        OpenTransfer,
        OpenErDiagram,
        OpenSchemaDiff,
        OpenDataCompare,
        OpenTableDesigner,
        InspectTableDdl,
        OpenDumpRestore,
        OpenImportWizard,
        OpenSessionMonitor,
        OpenAiAssistant,
        OpenDiffPreview,
        OpenInsertRow,
        OpenExportDialog,
        ExportCsv,
        ExportJsonl,
        ExportSql,
        ExportMarkdown,
        ImportCsv,
        ReconnectActive,
        ShowHistory,
        RenameFolder,
        OpenDbSearch,
        OpenSettings,
        OpenAbout,
        HideApp,
        HideOtherApps,
        ShowAllApps,
        MinimizeWindow,
        ZoomWindow,
        ToggleFullScreen,
        NewScratchFile,
        NewTab,
        CloseTab,
        NextTab,
        PrevTab,
        ReopenClosedTab,
        TogglePinTab,
        ToggleResultsPane,
        ToggleSplitEditor,
        OpenFindReplace,
        OpenReplace,
        QuickFix,
        OpenColumnPicker,
        SaveScript,
        RefreshSchema,
        DismissOverlay,
        PaletteUp,
        PaletteDown,
        PaletteConfirm,
        CopyGridSelection,
        SelectAllGrid,
        EditSelectedCell,
        GridMoveUp,
        GridMoveDown,
        GridMoveLeft,
        GridMoveRight,
        GridMoveHome,
        GridMoveEnd,
        GridMovePageUp,
        GridMovePageDown,
        GridTabNext,
        GridTabPrev,
        GridSetNull,
        GridPaste,
        GridCloneRow,
        GridUndo,
        GridRedo,
        JumpToForeignKey,
        GoToDefinition,
        CopyConnection,
        PasteConnection,
        DuplicateConnection,
        ExplorerUp,
        ExplorerDown,
        ExplorerRight,
        ExplorerLeft,
        ExplorerEnter,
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
    cached_databases: Vec<String>,
    cached_active_database: Option<String>,
    /// Schemas per database, read from the disk cache on first use. Access it through
    /// [`ConnectionEntry::schema_cache`], so an unread cache is never saved back as empty.
    schema_cache: OnceCell<HashMap<String, Vec<SchemaInfo>>>,
    cached_active_schema: Option<String>,
}

impl ConnectionEntry {
    fn schema_cache(&self, store: &WorkspaceStore) -> &HashMap<String, Vec<SchemaInfo>> {
        self.schema_cache.get_or_init(|| {
            store
                .load_connection_metadata_cache(self.config.id)
                .ok()
                .flatten()
                .map(|cache| cache.schemas_by_db)
                .unwrap_or_default()
        })
    }

    fn schema_cache_mut(
        &mut self,
        store: &WorkspaceStore,
    ) -> &mut HashMap<String, Vec<SchemaInfo>> {
        self.schema_cache(store);
        self.schema_cache.get_mut().expect("initialized above")
    }

    fn clear_schema_cache(&mut self) {
        self.cached_databases.clear();
        self.cached_active_database = None;
        self.schema_cache = OnceCell::from(HashMap::new());
        self.cached_active_schema = None;
    }
}

/// Drag-and-drop payload for organizing connections and nested folders in the Database Explorer.
#[derive(Clone, Debug)]
enum ExplorerDragItem {
    Connections {
        ids: Vec<Uuid>,
        label: String,
        engine: Option<EngineKind>,
    },
    Folder {
        path: String,
        name: String,
    },
}

/// Compute Finder-style contiguous range selection between `anchor` and `clicked`
/// using the visible ordered list of non-demo connection IDs.
pub(super) fn compute_connection_range_selection(
    visible_ids: &[Uuid],
    anchor: Option<Uuid>,
    clicked: Uuid,
) -> Vec<Uuid> {
    let Some(clicked_pos) = visible_ids.iter().position(|&id| id == clicked) else {
        return vec![clicked];
    };
    let Some(anchor_pos) = anchor.and_then(|a| visible_ids.iter().position(|&id| id == a)) else {
        return vec![clicked];
    };
    let (start, end) = if anchor_pos <= clicked_pos {
        (anchor_pos, clicked_pos)
    } else {
        (clicked_pos, anchor_pos)
    };
    visible_ids[start..=end].to_vec()
}

struct ExplorerDragGhost {
    label: String,
    engine: Option<EngineKind>,
}

impl Render for ExplorerDragGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .px_2p5()
            .py_1()
            .gap_1p5()
            .items_center()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().primary)
            .shadow_md()
            .child(match self.engine {
                Some(eng) => render_engine_icon(eng, 13.),
                None => render_object_icon(SchemaObjectIcon::Folder, 13., cx.theme().primary)
                    .into_any_element(),
            })
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().foreground)
                    .child(self.label.clone()),
            )
    }
}

/// Recursive folder tree built from slash-separated `ConnectionConfig::folder` paths.
#[derive(Clone)]
enum ExplorerNavAction {
    Folder(String),
    Connection(Uuid, String),
    Database(String, bool),
    Table(TableInfo),
    ToggleKey(String),
}

#[derive(Default)]
struct ConnFolderNode {
    subfolders: BTreeMap<String, ConnFolderNode>,
    connection_indices: Vec<usize>,
}

impl ConnFolderNode {
    fn total_connections(&self) -> usize {
        self.connection_indices.len()
            + self
                .subfolders
                .values()
                .map(ConnFolderNode::total_connections)
                .sum::<usize>()
    }
}

fn normalize_folder_path(raw: Option<&str>) -> Option<String> {
    let segments: Vec<&str> = raw?
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

/// Compute the new folder path for a connection currently in `current_folder` when moving
/// folder `src_folder` into `target_parent` (`None` = Root). Returns `None` if unaffected or invalid.
fn rewrite_folder_path_on_move(
    current_folder: Option<&str>,
    src_folder: &str,
    target_parent: Option<&str>,
) -> Option<String> {
    let src = normalize_folder_path(Some(src_folder))?;
    let dest = normalize_folder_path(target_parent);
    if let Some(ref d) = dest
        && (d == &src || d.starts_with(&format!("{src}/")))
    {
        return None; // Prevent dropping a folder into itself or its own descendant
    }
    let leaf = src.rsplit('/').next().unwrap_or(&src);
    let new_prefix = match dest {
        Some(d) => format!("{d}/{leaf}"),
        None => leaf.to_string(),
    };
    if new_prefix == src {
        return None;
    }
    let cur = normalize_folder_path(current_folder)?;
    if cur == src {
        Some(new_prefix)
    } else {
        cur.strip_prefix(&format!("{src}/"))
            .map(|suffix| format!("{new_prefix}/{suffix}"))
    }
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
            // Not yet verified against the real services.
            Self::Snowflake => "Snowflake (experimental)",
            Self::BigQuery => "Google BigQuery (experimental)",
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
    original_name: Option<String>,
    name: String,
    data_type: String,
    is_pk: bool,
    nullable: bool,
    default_val: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DesignerTab {
    #[default]
    Columns,
    ForeignKeys,
    Indexes,
    Constraints,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum HistoryStatusFilter {
    #[default]
    All,
    Succeeded,
    Failed,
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
    Snippets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SettingsCategory {
    #[default]
    Appearance,
    EditorData,
    Keymap,
    Security,
    AiAssistant,
    PluginsUpdates,
}

impl SettingsCategory {
    const ALL: &'static [SettingsCategory] = &[
        Self::Appearance,
        Self::EditorData,
        Self::Keymap,
        Self::Security,
        Self::AiAssistant,
        Self::PluginsUpdates,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance & Theme",
            Self::EditorData => "Editor & Data",
            Self::Keymap => "Keymap & Shortcuts",
            Self::Security => "Database & Security",
            Self::AiAssistant => "AI Assistant",
            Self::PluginsUpdates => "Plugins & Updates",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Appearance => "Color themes, custom JSON skins, font sizes, and workspace layout",
            Self::EditorData => "Query page size, default copy format, and Vim mode",
            Self::Keymap => "Customize keyboard shortcuts for every command, palette tab, and tool",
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
            Self::Keymap => UiIcon::Search,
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
    NewFolder,
    RenameFolder,
    ManageDatabases,
    ManageSchemas,
    PasswordPrompt,
    GitDiff,
    ExecuteRoutine,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PasswordPromptMode {
    /// Server rejected login because password expired (`ORA-28001`, MySQL `1820`/`1862`, MSSQL `18487`/`18488`).
    Expired {
        can_change_in_band: bool,
        reset_hint: Option<String>,
    },
    /// Stored password or access token failed authentication (`28P01`, `ORA-01017`, MySQL `1045`, MSSQL `18456`, etc.).
    OutOfDate,
    /// User-initiated "Change Password..." on an already-connected database.
    ChangeActive,
}

impl PasswordPromptMode {
    fn uses_change_password_fields(&self) -> bool {
        matches!(
            self,
            Self::Expired {
                can_change_in_band: true,
                ..
            } | Self::ChangeActive
        )
    }
}

#[derive(Debug, Clone)]
enum PasswordRetryAction {
    ConnectSaved { conn_id: Uuid },
    ConnectAndRefresh { conn_id: Uuid },
    SubmitConnectModal { persist: bool },
    TestConnectModal,
    ChangeActiveConnection { conn_id: Uuid },
}

#[derive(Debug, Clone)]
struct PasswordPromptState {
    mode: PasswordPromptMode,
    action: PasswordRetryAction,
    config: ConnectionConfig,
    server_message: String,
    save_in_keychain: bool,
    submitting: bool,
    error: Option<String>,
    /// Deferred initial "Current Password" value when opened from an async path without a `Window`.
    pending_input_init: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PasswordPromptValidation {
    Ok,
    EmptyPassword,
    EmptyNewPassword,
    MismatchConfirmation,
    SameAsOldPassword,
}

fn validate_password_prompt_inputs(
    mode: &PasswordPromptMode,
    old_pw: &str,
    new_pw: &str,
    confirm_pw: &str,
) -> PasswordPromptValidation {
    if mode.uses_change_password_fields() {
        if new_pw.is_empty() {
            PasswordPromptValidation::EmptyNewPassword
        } else if new_pw != confirm_pw {
            PasswordPromptValidation::MismatchConfirmation
        } else if !old_pw.is_empty() && new_pw == old_pw {
            PasswordPromptValidation::SameAsOldPassword
        } else {
            PasswordPromptValidation::Ok
        }
    } else if new_pw.is_empty() {
        PasswordPromptValidation::EmptyPassword
    } else {
        PasswordPromptValidation::Ok
    }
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

        let is_recording_shortcut = self.kind == NativeDialogKind::Settings
            && self.workspace.read(cx).recording_shortcut.is_some();

        div()
            .id("native-dialog-root")
            .size_full()
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus_handle)
            .when(is_recording_shortcut, |d| {
                d.capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                    let handled = this
                        .workspace
                        .update(cx, |ws, cx| ws.handle_shortcut_record_key_down(ev, cx));
                    if handled {
                        cx.stop_propagation();
                    }
                }))
            })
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SplitOrientation {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SplitPaneFocus {
    Primary,
    Secondary,
}

pub struct OpenGripWorkspace {
    focus_handle: FocusHandle,
    dialog_window_state: DialogWindowState,
    store: Arc<WorkspaceStore>,
    connections: Vec<ConnectionEntry>,
    active_connection_id: Uuid,
    schemas: Vec<SchemaInfo>,
    shared_schemas: SharedSchemas,
    shared_active_schema: SharedActiveSchema,
    shared_engine: SharedEngine,
    active_schema: Option<String>,
    databases: Vec<String>,
    active_database: Option<String>,
    active_popover: Option<ActivePopover>,
    is_switching_database: bool,
    switching_database_name: Option<String>,
    is_loading_schema: bool,
    connecting_connection_id: Option<Uuid>,
    hidden_schemas_by_conn: HashMap<Uuid, HashSet<String>>,
    schema_visibility_configured: HashSet<Uuid>,
    hidden_databases_by_conn: HashMap<Uuid, HashSet<String>>,
    show_manage_databases_modal: bool,
    show_manage_schemas_modal: bool,
    manage_target_conn_id: Option<Uuid>,
    manage_filter_input: Entity<InputState>,
    sql_lsp: Rc<SqlLspProvider>,
    expanded_tables: HashSet<String>,
    selected_table: Option<String>,
    selected_explorer_node: Option<String>,
    explorer_scroll_handle: ScrollHandle,
    schema_filter_input: Entity<InputState>,
    editor_change_debounce_gen: HashMap<Uuid, u64>,
    closed_tabs: Vec<(String, TabKind, Uuid, String, Option<PathBuf>)>,
    recent_palette_titles: Vec<String>,
    show_results_pane: bool,

    scripts_dir: PathBuf,
    saved_scripts: Vec<SavedScript>,
    scratches_dir: PathBuf,
    saved_scratches: Vec<SavedScript>,
    show_scratch_picker: bool,
    scratch_picker_input: Entity<InputState>,
    scratch_picker_selected_idx: usize,

    tabs: Vec<QueryTab>,
    active_tab_idx: usize,
    active_tab_by_conn: HashMap<Uuid, Uuid>,
    next_console_by_conn: HashMap<Uuid, usize>,

    status_notice: Option<String>,
    bottom_tab: BottomTab,
    history_entries: Vec<QueryHistoryEntry>,
    history_search_input: Entity<InputState>,
    history_status_filter: HistoryStatusFilter,
    show_find_bar: bool,
    find_show_replace: bool,
    find_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    find_opts: crate::find_replace::FindOptions,
    find_selection_scope: Option<std::ops::Range<usize>>,
    find_active_idx: Option<usize>,
    find_error: Option<String>,
    explain_analyze_mode: bool,
    show_quick_fix_menu: bool,
    show_grid_search_bar: bool,
    grid_search_input: Entity<InputState>,
    grid_search_filter_rows: bool,
    grid_search_active_idx: Option<usize>,
    grid_jump_page_open: bool,
    grid_jump_page_input: Entity<InputState>,
    show_column_picker: bool,
    single_record_view: bool,
    history_detail_entry: Option<QueryHistoryEntry>,
    history_detail_editor: Entity<EditorState>,
    renaming_tab_id: Option<Uuid>,
    tab_rename_input: Entity<InputState>,
    renaming_result_id: Option<Uuid>,
    result_rename_input: Entity<InputState>,

    // Cell Inspector & Inline Editor
    show_inspector: bool,
    inspector_mode: CellInspectorMode,
    inspector_editor: Entity<EditorState>,
    audit_log: Vec<SqlAuditEntry>,
    audit_log_scroll_handle: ScrollHandle,
    pending_scroll_audit_log_bottom: bool,
    live_output_scroll_handle: ScrollHandle,
    pending_scroll_live_output_bottom: bool,
    next_audit_id: u64,
    show_usages_modal: bool,
    usages_symbol: String,
    usages_results: Vec<ScriptUsage>,
    show_rename_symbol_modal: bool,
    rename_symbol_original: String,
    rename_symbol_scope_all: bool,
    rename_symbol_input: Entity<InputState>,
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
    show_git_diff_modal: bool,
    git_diff_target: Option<String>,
    git_diff_content: String,
    git_diff_error: Option<String>,
    git_diff_loading: bool,
    git_branches: Vec<String>,
    loaded_plugins: Vec<OpenGripPlugin>,
    shared_plugins: SharedPlugins,
    custom_live_templates: Vec<LiveTemplate>,
    shared_live_templates: SharedLiveTemplates,
    live_tpl_trigger_input: Entity<InputState>,
    live_tpl_desc_input: Entity<InputState>,
    live_tpl_body_input: Entity<EditorState>,
    live_tpl_error: Option<String>,
    multi_cursor_tab_id: Option<Uuid>,
    multi_cursor_needle: String,
    multi_cursor_ranges: Vec<std::ops::Range<usize>>,
    folded_lines_by_tab: HashMap<Uuid, HashSet<usize>>,
    update_check_status: Option<String>,
    update_release_url: Option<String>,
    inline_edit_active: bool,
    inline_edit_input: Entity<InputState>,
    cell_edit_error: Option<String>,
    date_picker_open: bool,
    date_picker_year: i32,
    date_picker_month: u32,
    date_picker_time: String,
    date_picker_time_input: Entity<InputState>,
    fk_lookup_open: bool,
    fk_lookup_loading: bool,
    fk_lookup_rows: Vec<(String, String)>,
    fk_lookup_error: Option<String>,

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
    schema_revision: usize,
    er_zoom: f32,
    er_pan: (f32, f32),
    er_page: usize,
    er_focus_table: Option<String>,
    er_focus_hops: usize,
    er_cached_diagram: Option<ErDiagram>,
    er_cached_layout: Option<ErLayeredLayout>,
    er_cache_key: Option<(Uuid, usize, Option<String>, usize)>,
    er_node_overrides: HashMap<String, (f32, f32)>,
    er_dragging_pan: Option<(Point<Pixels>, (f32, f32))>,
    er_dragging_node: Option<(String, Point<Pixels>, (f32, f32))>,
    er_drag_moved: bool,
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
    palette_tab: PaletteTab,
    palette_input: Entity<InputState>,
    palette_items: Vec<PaletteItem>,
    palette_selected: usize,
    palette_scroll_handle: ScrollHandle,

    // Connection Dialog (New & Edit)
    show_connect_modal: bool,
    editing_connection_id: Option<Uuid>,
    connect_engine: ConnectFormEngine,
    connect_read_only: bool,
    connect_save: bool,
    connect_env: EnvironmentTag,
    connect_ssl: SslMode,
    connect_ssl_root_cert_input: Entity<InputState>,
    connect_auth_type: AuthType,
    connect_url_only: bool,
    connect_oracle_conn_type: OracleConnectionType,
    connect_oracle_tns_admin_input: Entity<InputState>,
    connect_use_ssh: bool,
    connect_ssh_auth_mode: connections::ConnectSshAuthMode,
    connect_use_aws_iam: bool,
    connect_aws_region_input: Entity<InputState>,
    connect_aws_access_key_input: Entity<InputState>,
    connect_aws_secret_key_input: Entity<InputState>,
    connect_aws_session_token_input: Entity<InputState>,
    connect_name_input: Entity<InputState>,
    connect_folder_selected: Option<String>,
    connect_folder_dropdown_open: bool,
    connect_host_input: Entity<InputState>,
    connect_port_input: Entity<InputState>,
    connect_db_input: Entity<InputState>,
    connect_user_input: Entity<InputState>,
    connect_password_input: Entity<InputState>,
    connect_uri_input: Entity<InputState>,
    connect_url_show_secret: bool,
    connect_syncing_fields: bool,
    connect_last_synced_url: String,
    connect_last_synced_fields: StructuredConnectionFields,
    connect_last_auto_name: Option<String>,
    connect_ssh_host_input: Entity<InputState>,
    connect_ssh_user_input: Entity<InputState>,
    connect_ssh_key_input: Entity<InputState>,
    connect_ssh_passphrase_input: Entity<InputState>,
    connect_ssh_password_input: Entity<InputState>,
    connect_error: Option<String>,
    connect_test_result: Option<Result<String, String>>,
    // DataGrip-style Expired & Out-of-Date Password Prompt Modal
    password_prompt: Option<PasswordPromptState>,
    password_prompt_old_input: Entity<InputState>,
    password_prompt_new_input: Entity<InputState>,
    password_prompt_confirm_input: Entity<InputState>,
    is_testing_connection: bool,
    is_connecting: bool,
    conn_op_started_at: Option<std::time::Instant>,
    conn_op_abort: Option<tokio::task::AbortHandle>,
    conn_op_generation: u64,
    conn_op_label: Option<String>,
    test_conn_started_at: Option<std::time::Instant>,
    test_conn_abort: Option<tokio::task::AbortHandle>,
    test_conn_generation: u64,
    conn_timer_running: bool,

    // Connections Import / Export & DataGrip Importer Modal
    show_transfer_modal: bool,
    transfer_status: Option<Result<String, String>>,
    detected_datagrip_dirs: Vec<DetectedDataGripDir>,

    // Right-click Context Menu & Delete Confirmation for Sidebar Connections & Tables
    connection_folders: Vec<String>,
    copied_folder_path: Option<String>,
    show_new_folder_modal: bool,
    new_folder_parent: Option<String>,
    rename_folder_source: Option<String>,
    new_folder_name_input: Entity<InputState>,
    new_folder_error: Option<String>,
    selected_connection_ids: HashSet<Uuid>,
    selection_anchor_conn_id: Option<Uuid>,
    pending_open_export_tab: Option<Uuid>,
    confirm_delete_connections: Vec<Uuid>,

    // Results Copy Format Dropdown & DataGrip-style Export / Download Dialog
    copy_format: DataExtractorFormat,
    copy_include_headers: bool,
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
    split_orientation: SplitOrientation,
    split_pane_focus: SplitPaneFocus,
    split_resizable_state: Entity<ResizableState>,
    show_data_compare_modal: bool,
    data_compare_left_idx: usize,
    data_compare_right_idx: usize,
    data_compare_key_cols: Vec<String>,
    data_compare_selected: HashSet<usize>,
    data_compare_direction: CompareDirection,
    data_compare_loose: bool,
    data_compare_filter: u8,
    data_compare_show_sql: bool,
    data_compare_result: Option<DataDiff>,
    show_db_search_modal: bool,
    db_search_input: Entity<InputState>,
    keymap_preset: String,
    custom_keybindings: CustomKeybindings,
    settings_shortcut_filter_input: Entity<InputState>,
    recording_shortcut: Option<ShortcutId>,
    shortcut_conflict: Option<(ShortcutId, String, Vec<ShortcutId>)>,

    // P2: Visual Table Designer, Dump/Restore, Import Wizard, Production Guard
    show_table_designer_modal: bool,
    designer_tab: DesignerTab,
    designer_edit_col_idx: Option<usize>,
    designer_table_name: Entity<InputState>,
    designer_col_name: Entity<InputState>,
    designer_col_type: Entity<InputState>,
    designer_col_default: Entity<InputState>,
    designer_col_pk: bool,
    designer_col_nullable: bool,
    designer_columns: Vec<DesignerColumn>,
    designer_fk_col: Entity<InputState>,
    designer_fk_target_table: Entity<InputState>,
    designer_fk_target_col: Entity<InputState>,
    designer_idx_name: Entity<InputState>,
    designer_idx_cols: Entity<InputState>,
    designer_idx_unique: bool,
    designer_con_name: Entity<InputState>,
    designer_con_expr: Entity<InputState>,
    designer_con_is_unique: bool,
    show_dump_modal: bool,
    dump_tools: NativeDumpTools,
    dump_tools_loading: bool,
    dump_options: DumpOptions,
    dump_cli_log: String,
    dump_cancel_flag: Option<Arc<AtomicBool>>,
    dump_status: Option<Result<String, String>>,
    is_dumping: bool,
    show_import_wizard_modal: bool,
    import_wizard_path: Option<PathBuf>,
    import_wizard_opts: ImportParseOptions,
    import_wizard_mappings: Vec<ImportColumnMapping>,
    import_wizard_running: bool,
    import_wizard_progress: Option<(usize, usize)>,
    import_wizard_cancel: Option<Arc<AtomicBool>>,
    import_wizard_delimiter_input: Entity<InputState>,
    import_wizard_null_input: Entity<InputState>,
    import_wizard_data: Option<ParsedImportData>,
    import_wizard_table_input: Entity<InputState>,
    import_wizard_create_table: bool,
    import_wizard_status: Option<Result<String, String>>,
    // Track 4: Saved Snippets & Execute Routine Modal
    saved_snippets: Vec<SavedSnippet>,
    snippet_search_input: Entity<InputState>,
    snippet_title_input: Entity<InputState>,
    snippet_tags_input: Entity<InputState>,
    snippet_engine_filter: Option<String>,
    snippet_show_save_form: bool,
    show_exec_routine_modal: bool,
    exec_routine_schema: String,
    exec_routine_name: String,
    exec_routine_kind: String,
    exec_routine_params: Vec<RoutineParam>,
    exec_routine_inputs: Vec<Entity<InputState>>,
    show_prod_confirm_modal: bool,
    prod_confirm_statements: Vec<String>,
    prod_confirm_warnings: Vec<String>,
    prod_confirm_input: Entity<InputState>,

    // P3: GPU Charts, Live Session Monitor, Custom Themes, Custom Extractor Templates, Vim Mode & Opt-In AI
    show_chart_view: bool,
    chart_kind: ChartKind,
    chart_y_col: Option<usize>,
    custom_themes: Vec<CustomThemeDef>,
    active_custom_theme_id: Option<String>,
    show_sessions_modal: bool,
    sessions_list: Vec<SessionInfo>,
    sessions_loading: bool,
    sessions_error: Option<String>,
    export_use_custom_template: bool,
    export_active_plugin_tpl: Option<CustomExportTemplate>,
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
    ai_messages: Vec<AiChatMessage>,
    ai_show_diff_preview: bool,
    ai_prompt_input: Entity<EditorState>,
    ai_response: String,
    ai_loading: bool,
    ai_error: Option<String>,
    ai_abort: Option<tokio::task::AbortHandle>,
    ai_request_gen: u64,
    ai_attached_tables: Vec<String>,
    ai_mention_query: Option<String>,
    ai_show_table_picker: bool,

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
    show_demo_connection: bool,
    _subscriptions: Vec<Subscription>,
}

impl OpenGripWorkspace {
    pub fn new(startup_paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = Arc::new(WorkspaceStore::open_default().unwrap_or_else(|err| {
            tracing::warn!("Falling back to in-memory WorkspaceStore: {err}");
            WorkspaceStore::open_in_memory().expect("In-memory workspace store must open")
        }));
        let scripts_dir = store
            .get_setting(SCRIPTS_DIR_SETTING_KEY)
            .ok()
            .flatten()
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| {
                default_scripts_dir().unwrap_or_else(|_| PathBuf::from("/tmp/opengrip-scripts"))
            });
        Self::init_with_store(store, scripts_dir, startup_paths, true, true, window, cx)
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        store: Arc<WorkspaceStore>,
        scripts_dir: PathBuf,
        auto_connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::init_with_store(
            store,
            scripts_dir,
            Vec::new(),
            auto_connect,
            false,
            window,
            cx,
        )
    }

    fn init_with_store(
        store: Arc<WorkspaceStore>,
        scripts_dir: PathBuf,
        startup_paths: Vec<PathBuf>,
        auto_connect: bool,
        load_disk_extras: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let show_sidebar = store
            .get_setting(SHOW_SIDEBAR_KEY)
            .ok()
            .flatten()
            .map(|v| v != "false")
            .unwrap_or(true);
        let show_results_pane = store
            .get_setting(SHOW_RESULTS_PANE_KEY)
            .ok()
            .flatten()
            .map(|v| v != "false")
            .unwrap_or(true);
        let active_custom_theme_id = store
            .get_setting(ACTIVE_CUSTOM_THEME_KEY)
            .ok()
            .flatten()
            .filter(|s| !s.is_empty());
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
        let show_demo_connection = store
            .get_setting(SHOW_DEMO_CONNECTION_KEY)
            .ok()
            .flatten()
            .map(|v| v != "false")
            .unwrap_or(true);
        let last_active_connection_id = store
            .get_setting(LAST_ACTIVE_CONNECTION_KEY)
            .ok()
            .flatten()
            .and_then(|v| Uuid::parse_str(v.trim()).ok());
        let hidden_schemas_by_conn: HashMap<Uuid, HashSet<String>> = store
            .get_setting(HIDDEN_SCHEMAS_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<HashMap<String, Vec<String>>>(&raw).ok())
            .map(|map| {
                map.into_iter()
                    .filter_map(|(k, v)| {
                        Uuid::parse_str(&k).ok().map(|id| {
                            (
                                id,
                                v.into_iter()
                                    .map(|s| s.to_ascii_lowercase())
                                    .collect::<HashSet<_>>(),
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let schema_visibility_configured: HashSet<Uuid> = store
            .get_setting(SCHEMA_VIS_CONFIGURED_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .map(|ids| {
                ids.into_iter()
                    .filter_map(|s| Uuid::parse_str(&s).ok())
                    .collect()
            })
            .unwrap_or_default();
        let hidden_databases_by_conn: HashMap<Uuid, HashSet<String>> = store
            .get_setting(HIDDEN_DATABASES_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<HashMap<String, Vec<String>>>(&raw).ok())
            .map(|map| {
                map.into_iter()
                    .filter_map(|(k, v)| {
                        Uuid::parse_str(&k).ok().map(|id| {
                            (
                                id,
                                v.into_iter()
                                    .map(|s| s.to_ascii_lowercase())
                                    .collect::<HashSet<_>>(),
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let manage_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter by name..."));
        let manage_filter_sub =
            cx.subscribe(&manage_filter_input, |_ws, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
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
        let custom_keybindings: CustomKeybindings = store
            .get_setting(CUSTOM_KEYBINDINGS_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<CustomKeybindings>(&raw).ok())
            .unwrap_or_default();
        if cx.has_global::<crate::keymap::BaselineKeybindings>() {
            reapply_keybindings(
                KeymapPreset::from_id(&keymap_preset),
                &custom_keybindings,
                cx,
            );
        }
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
        let custom_themes = if load_disk_extras {
            load_custom_themes()
        } else {
            Vec::new()
        };
        if let Some(ref cid) = active_custom_theme_id
            && let Some(def) = custom_themes.iter().find(|t| t.id == *cid)
        {
            def.apply(Some(window), cx);
        }
        let saved_scripts = list_scripts(&scripts_dir).unwrap_or_default();
        let scratches_dir = if load_disk_extras {
            default_scratches_dir().unwrap_or_else(|_| scripts_dir.with_file_name("scratches"))
        } else {
            let dir = scripts_dir.with_file_name("scratches");
            let _ = std::fs::create_dir_all(&dir);
            dir
        };
        let saved_scratches = list_scratches(&scratches_dir).unwrap_or_default();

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
            cached_databases: Vec::new(),
            cached_active_database: None,
            schema_cache: OnceCell::new(),
            cached_active_schema: None,
        }];

        if let Ok(saved) = store.list_connections_lazy() {
            for cfg in saved {
                let cached = store
                    .load_connection_metadata_summary(cfg.id)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                connections.push(ConnectionEntry {
                    config: cfg,
                    driver: None,
                    is_demo: false,
                    auto_commit: true,
                    in_transaction: false,
                    uncommitted_changes: 0,
                    cached_databases: cached.databases,
                    cached_active_database: cached.active_database,
                    schema_cache: OnceCell::new(),
                    cached_active_schema: cached.active_schema,
                });
            }
        }

        let history_entries = store
            .list_history(Some(demo_id), None, 100)
            .unwrap_or_default();

        let loaded_plugins = if load_disk_extras {
            load_plugins(&default_plugins_dir())
        } else {
            Vec::new()
        };
        let custom_live_templates: Vec<LiveTemplate> = store
            .get_setting(CUSTOM_LIVE_TEMPLATES_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Vec<LiveTemplate>>(&raw).ok())
            .unwrap_or_default();
        let shared_schemas: SharedSchemas = Arc::new(RwLock::new(Vec::new()));
        let shared_active_schema: SharedActiveSchema = Arc::new(RwLock::new(None));
        let shared_engine: SharedEngine = Arc::new(RwLock::new(EngineKind::Sqlite));
        let shared_plugins: SharedPlugins = Arc::new(RwLock::new(loaded_plugins.clone()));
        let shared_live_templates: SharedLiveTemplates =
            Arc::new(RwLock::new(custom_live_templates.clone()));
        let sql_lsp = Rc::new(SqlLspProvider::with_plugins_and_templates(
            Arc::clone(&shared_schemas),
            Arc::clone(&shared_active_schema),
            Arc::clone(&shared_engine),
            Arc::clone(&shared_plugins),
            Arc::clone(&shared_live_templates),
        ));

        let saved_snippets = store.list_snippets(None).unwrap_or_default();
        let initial_left_tool_window = match store
            .get_setting(LEFT_TOOL_WINDOW_KEY)
            .ok()
            .flatten()
            .as_deref()
        {
            Some("files") => LeftToolWindow::Files,
            Some("snippets") => LeftToolWindow::Snippets,
            _ => LeftToolWindow::Database,
        };
        let initial_show_ai_sidebar = store
            .get_setting(SHOW_AI_SIDEBAR_KEY)
            .ok()
            .flatten()
            .is_some_and(|v| v == "true");
        let saved_open_scratches: Vec<PathBuf> = store
            .get_setting(OPEN_SCRATCHES_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();

        let valid_conn_ids: HashSet<Uuid> = connections.iter().map(|c| c.config.id).collect();
        let saved_consoles = store.list_consoles(None).unwrap_or_default();

        let mut tabs: Vec<QueryTab> = Vec::new();
        let mut active_tab_by_conn: HashMap<Uuid, Uuid> = HashMap::new();
        let mut next_console_by_conn: HashMap<Uuid, usize> = HashMap::new();

        for saved in saved_consoles {
            if !valid_conn_ids.contains(&saved.connection_id) {
                continue;
            }
            let engine = connections
                .iter()
                .find(|c| c.config.id == saved.connection_id)
                .map(|c| c.config.engine())
                .unwrap_or(EngineKind::Postgres);
            let is_table_tab = saved.tab_kind.eq_ignore_ascii_case("table")
                && saved.table_name.as_deref().is_some_and(|s| !s.is_empty());
            let (kind, table_info) = if is_table_tab {
                let sch = saved.table_schema.clone().unwrap_or_default();
                let tbl_name = saved.table_name.clone().unwrap_or_default();
                (
                    TabKind::TableViewer,
                    Some(TableInfo {
                        schema: sch,
                        name: tbl_name,
                        kind: TableKind::Table,
                        columns: Vec::new(),
                        foreign_keys: Vec::new(),
                        indexes: Vec::new(),
                        triggers: Vec::new(),
                        check_constraints: Vec::new(),
                        row_estimate: None,
                        comment: None,
                    }),
                )
            } else {
                (TabKind::Console, None)
            };
            let sql_text = saved.sql;
            let mut tab = QueryTab::new(
                saved.title.clone(),
                kind,
                saved.connection_id,
                engine,
                sql_text.clone(),
                saved.file_path,
                table_info,
                sql_lsp.clone(),
                window,
                cx,
            );
            tab.id = saved.id;
            tab.pinned = saved.pinned;
            tab.bound_schema = saved.bound_schema.clone();
            if let Ok(mut g) = tab.tab_active_schema.write() {
                *g = saved.bound_schema;
            }
            if is_table_tab {
                tab.page_size = saved.page_size.max(1);
                if let Some(fw) = saved.filter_where {
                    tab.filter_where_input
                        .update(cx, |inp, cx| inp.set_value(fw, window, cx));
                }
                if let Some(fo) = saved.filter_order {
                    tab.filter_order_input
                        .update(cx, |inp, cx| inp.set_value(fo, window, cx));
                }
            } else if saved.cursor_offset > 0 {
                let clamped = saved.cursor_offset.min(sql_text.len());
                tab.editor_state.update(cx, |ed, cx| {
                    ed.set_selected_range(clamped..clamped, cx);
                });
            }
            if saved.is_active || !active_tab_by_conn.contains_key(&saved.connection_id) {
                active_tab_by_conn.insert(saved.connection_id, tab.id);
            }
            if !is_table_tab && let Some(num) = parse_console_number(&saved.title) {
                let next_entry = next_console_by_conn.entry(saved.connection_id).or_insert(1);
                if num + 1 > *next_entry {
                    *next_entry = num + 1;
                }
            }
            tabs.push(tab);
        }

        for scratch_path in saved_open_scratches {
            if let Ok(contents) = read_script(&scratch_path) {
                let ext = scratch_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default();
                let (lang, auto_detect) = match ScratchLanguage::from_extension(ext) {
                    Some(l) if l != ScratchLanguage::PlainText => (l, false),
                    _ => {
                        let detected = detect_scratch_language(&contents);
                        (detected, detected == ScratchLanguage::PlainText)
                    }
                };
                let title = scratch_path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("scratch.{}", lang.extension()));
                let tab = QueryTab::new_scratch(
                    title,
                    demo_id,
                    EngineKind::Sqlite,
                    lang,
                    auto_detect,
                    contents,
                    Some(scratch_path),
                    sql_lsp.clone(),
                    window,
                    cx,
                );
                tabs.push(tab);
            }
        }

        let demo_has_console = tabs.iter().any(|t| t.connection_id == demo_id);
        if !demo_has_console {
            let first_tab = QueryTab::new(
                "console-1.sql",
                TabKind::Console,
                demo_id,
                EngineKind::Sqlite,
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
        let find_input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in editor..."));
        let replace_input = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with..."));
        let grid_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search loaded rows..."));
        let grid_jump_page_input = cx.new(|cx| InputState::new(window, cx).placeholder("Page #"));
        let date_picker_time_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM:SS.mmm")
                .default_value("00:00:00")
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
        let rename_symbol_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("New identifier name..."));
        let live_tpl_trigger_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Trigger (e.g. top10)"));
        let live_tpl_desc_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Description (optional)"));
        let live_tpl_body_input = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .placeholder("SELECT * FROM $TABLE$ WHERE $END$;")
        });
        let split_resizable_state = cx.new(|_| ResizableState::default());
        let result_rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Result name"));
        let git_commit_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Commit message..."));
        let git_repo_status = if load_disk_extras {
            git_status(&scripts_dir)
        } else {
            GitRepoStatus::default()
        };
        let git_branches = if load_disk_extras && git_repo_status.is_repo {
            git_list_branches(&scripts_dir).unwrap_or_default()
        } else {
            Vec::new()
        };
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
        let designer_fk_col = cx.new(|cx| InputState::new(window, cx).placeholder("FK column"));
        let designer_fk_target_table =
            cx.new(|cx| InputState::new(window, cx).placeholder("schema.target_table"));
        let designer_fk_target_col = cx.new(|cx| InputState::new(window, cx).placeholder("id"));
        let designer_idx_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("idx_table_col"));
        let designer_idx_cols = cx.new(|cx| InputState::new(window, cx).placeholder("col1, col2"));
        let designer_con_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("chk_or_uq_name"));
        let designer_con_expr =
            cx.new(|cx| InputState::new(window, cx).placeholder("amount > 0 (or col1, col2)"));
        let import_wizard_table_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Target table name")
                .default_value("imported_data")
        });
        let import_wizard_delimiter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("auto (or , ; \\t |)"));
        let import_wizard_null_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("NULL token")
                .default_value("NULL")
        });
        let snippet_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter snippets..."));
        let snippet_title_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Snippet title"));
        let snippet_tags_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Tags (comma-separated)"));
        let snippet_search_sub =
            cx.subscribe(&snippet_search_input, |_ws, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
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
        let connect_aws_region_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("us-east-1")
                .default_value("us-east-1")
        });
        let connect_aws_access_key_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Optional (uses env / ~/.aws/credentials)")
        });
        let connect_aws_secret_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional AWS Secret Access Key")
                .masked(true)
        });
        let connect_aws_session_token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional AWS Session Token (STS)")
                .masked(true)
        });
        let new_folder_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Production or Analytics"));
        let settings_shortcut_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter shortcuts by action, category, or key…")
        });
        let connection_folders: Vec<String> = store
            .get_setting("connection_folders")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .unwrap_or_default();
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
        let password_prompt_old_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Current password")
                .masked(true)
        });
        let password_prompt_new_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("New password")
                .masked(true)
        });
        let password_prompt_confirm_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Confirm new password")
                .masked(true)
        });
        let connect_uri_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("postgres://user:pass@localhost:5432/postgres?sslmode=prefer")
                .default_value("postgres://postgres@localhost:5432/postgres")
        });
        let connect_ssl_root_cert_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/path/to/global-bundle.pem (blank = OS trust store)")
        });
        let connect_oracle_tns_admin_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Path to tnsnames.ora or TNS_ADMIN dir (optional)")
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
        let connect_ssh_passphrase_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Key passphrase (optional)")
                .masked(true)
        });
        let connect_ssh_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("SSH password")
                .masked(true)
        });

        let scratch_picker_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Select scratch file type (Auto-detect, SQL, JSON, XML, YAML, ...)...")
        });
        let scratch_picker_sub = cx.subscribe_in(
            &scratch_picker_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    ws.scratch_picker_selected_idx = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    ws.confirm_scratch_picker_selection(window, cx);
                }
                _ => {}
            },
        );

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
                if let InputEvent::PressEnter { shift, .. } = ev
                    && !shift
                    && ws.show_inspector
                    && ws.is_active_tab_editable()
                {
                    ws.apply_inspector_cell_edit(false, window, cx);
                }
            },
        );

        let host_sub = cx.subscribe_in(
            &connect_host_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => ws.sync_url_from_structured_fields(window, cx),
                InputEvent::PressEnter { .. } if !ws.is_connecting => {
                    ws.submit_new_connection(window, cx);
                }
                _ => {}
            },
        );
        let port_sub = cx.subscribe_in(
            &connect_port_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => ws.sync_url_from_structured_fields(window, cx),
                InputEvent::PressEnter { .. } if !ws.is_connecting => {
                    ws.submit_new_connection(window, cx);
                }
                _ => {}
            },
        );
        let db_sub = cx.subscribe_in(
            &connect_db_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => ws.sync_url_from_structured_fields(window, cx),
                InputEvent::PressEnter { .. } if !ws.is_connecting => {
                    ws.submit_new_connection(window, cx);
                }
                _ => {}
            },
        );
        let user_sub = cx.subscribe_in(
            &connect_user_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => ws.sync_url_from_structured_fields(window, cx),
                InputEvent::PressEnter { .. } if !ws.is_connecting => {
                    ws.submit_new_connection(window, cx);
                }
                _ => {}
            },
        );
        let pass_sub = cx.subscribe_in(
            &connect_password_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => ws.sync_url_from_structured_fields(window, cx),
                InputEvent::PressEnter { .. } if !ws.is_connecting => {
                    ws.submit_new_connection(window, cx);
                }
                _ => {}
            },
        );
        let uri_sub = cx.subscribe_in(
            &connect_uri_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    ws.sync_structured_fields_from_url(false, window, cx);
                }
                InputEvent::Blur => {
                    ws.sync_structured_fields_from_url(true, window, cx);
                }
                InputEvent::PressEnter { .. } if !ws.is_connecting => {
                    ws.submit_new_connection(window, cx);
                }
                _ => {}
            },
        );
        let password_prompt_new_sub = cx.subscribe_in(
            &password_prompt_new_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && ws
                        .password_prompt
                        .as_ref()
                        .is_some_and(|p| !p.mode.uses_change_password_fields() && !p.submitting)
                {
                    ws.submit_password_prompt(window, cx);
                }
            },
        );
        let password_prompt_confirm_sub = cx.subscribe_in(
            &password_prompt_confirm_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && ws
                        .password_prompt
                        .as_ref()
                        .is_some_and(|p| p.mode.uses_change_password_fields() && !p.submitting)
                {
                    ws.submit_password_prompt(window, cx);
                }
            },
        );

        let find_input_sub = cx.subscribe_in(
            &find_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    ws.find_active_idx = Some(0);
                    ws.find_error = None;
                    ws.sync_editor_find_highlights(window, cx);
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    ws.step_editor_find(!shift, window, cx);
                }
                _ => {}
            },
        );
        let replace_input_sub = cx.subscribe_in(
            &replace_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    ws.replace_current_editor_match(window, cx);
                }
            },
        );
        let ai_mention_sub = cx.subscribe(&ai_prompt_input, |ws, ed, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let text = ed.read(cx).value().to_string();
                ws.ai_mention_query = crate::ai::active_at_mention_query(&text);
                cx.notify();
            }
        });
        let grid_search_sub = cx.subscribe_in(
            &grid_search_input,
            window,
            |ws, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    ws.grid_search_active_idx = Some(0);
                    ws.sync_grid_search_highlights(cx);
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    ws.step_grid_search(!shift, cx);
                }
                _ => {}
            },
        );
        let grid_jump_page_sub = cx.subscribe_in(
            &grid_jump_page_input,
            window,
            |ws, inp, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let raw = inp.read(cx).value().trim().to_string();
                    if let Ok(p1) = raw.parse::<usize>()
                        && p1 >= 1
                    {
                        ws.grid_jump_page_open = false;
                        ws.go_to_page(p1 - 1, window, cx);
                    }
                }
            },
        );
        let date_time_sub =
            cx.subscribe(&date_picker_time_input, |ws, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let raw = inp.read(cx).value().trim().to_string();
                    if let Some(norm) = parse_time_hms_ms(&raw) {
                        ws.date_picker_time = norm;
                    }
                }
            });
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
        let shortcut_filter_sub = cx.subscribe(
            &settings_shortcut_filter_input,
            |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        let folder_name_sub = cx.subscribe(&new_folder_name_input, |ws, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                if ws.rename_folder_source.is_some() {
                    ws.submit_rename_folder_modal(cx);
                } else if ws.show_new_folder_modal {
                    ws.submit_new_folder_modal(cx);
                }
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
            if let InputEvent::PressEnter { shift, .. } = ev
                && !shift
                && !ws.ai_loading
            {
                ws.run_ai_sql_request(cx);
            }
        });
        let tab_rename_sub = cx.subscribe(&tab_rename_input, |ws, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur)
                && ws.renaming_tab_id.is_some()
            {
                ws.commit_rename_tab(cx);
            }
        });
        let rename_symbol_sub = cx.subscribe_in(
            &rename_symbol_input,
            window,
            |ws, _, ev: &InputEvent, window, cx| {
                if !ws.show_rename_symbol_modal {
                    return;
                }
                match ev {
                    InputEvent::PressEnter { .. } => ws.confirm_rename_symbol(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            },
        );
        let result_rename_sub = cx.subscribe(&result_rename_input, |ws, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur)
                && ws.renaming_result_id.is_some()
            {
                ws.commit_rename_result_tab(cx);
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
        let init_palette_sc = effective_shortcut_label(
            ShortcutId::TogglePalette,
            KeymapPreset::from_id(&keymap_preset),
            Platform::current(),
            &custom_keybindings,
        );
        let init_notice = if saved_count > 0 {
            format!(
                "Ready — Demo SQLite · {saved_count} saved connection(s) · {init_palette_sc} Palette"
            )
        } else {
            "Ready — Demo SQLite active · Click ▶ on a table to filter & edit rows".to_string()
        };

        let (today_y, today_m, _today_d, today_time) = opengrip_core::current_local_date_time();
        let mut workspace = Self {
            focus_handle: cx.focus_handle(),
            store,
            connections,
            active_connection_id: demo_id,
            schemas: Vec::new(),
            shared_schemas,
            shared_active_schema,
            shared_engine,
            active_schema: None,
            databases: Vec::new(),
            active_database: None,
            active_popover: None,
            is_switching_database: false,
            switching_database_name: None,
            is_loading_schema: false,
            connecting_connection_id: None,
            hidden_schemas_by_conn,
            schema_visibility_configured,
            hidden_databases_by_conn,
            show_manage_databases_modal: false,
            show_manage_schemas_modal: false,
            manage_target_conn_id: None,
            manage_filter_input,
            sql_lsp,
            expanded_tables: HashSet::new(),
            selected_table: None,
            editor_change_debounce_gen: HashMap::new(),
            selected_explorer_node: None,
            explorer_scroll_handle: ScrollHandle::new(),
            schema_filter_input,
            closed_tabs: Vec::new(),
            recent_palette_titles: Vec::new(),
            show_results_pane,
            scripts_dir,
            saved_scripts,
            scratches_dir,
            saved_scratches,
            show_scratch_picker: false,
            scratch_picker_input,
            scratch_picker_selected_idx: 0,
            tabs,
            active_tab_idx,
            active_tab_by_conn,
            next_console_by_conn,
            status_notice: Some(init_notice),
            bottom_tab: BottomTab::Output,
            history_entries,
            history_search_input,
            history_status_filter: HistoryStatusFilter::All,
            show_find_bar: false,
            find_show_replace: false,
            find_input,
            replace_input,
            find_opts: crate::find_replace::FindOptions::default(),
            find_selection_scope: None,
            find_active_idx: None,
            find_error: None,
            explain_analyze_mode: false,
            show_quick_fix_menu: false,
            show_grid_search_bar: false,
            grid_search_input,
            grid_search_filter_rows: false,
            grid_search_active_idx: None,
            grid_jump_page_open: false,
            grid_jump_page_input,
            show_column_picker: false,
            single_record_view: false,
            history_detail_entry: None,
            history_detail_editor,
            renaming_tab_id: None,
            tab_rename_input,
            renaming_result_id: None,
            result_rename_input,
            show_inspector: false,
            inspector_mode: CellInspectorMode::Raw,
            inspector_editor,
            audit_log: Vec::new(),
            audit_log_scroll_handle: ScrollHandle::new(),
            pending_scroll_audit_log_bottom: false,
            live_output_scroll_handle: ScrollHandle::new(),
            pending_scroll_live_output_bottom: false,
            next_audit_id: 1,
            show_usages_modal: false,
            usages_symbol: String::new(),
            usages_results: Vec::new(),
            show_rename_symbol_modal: false,
            rename_symbol_original: String::new(),
            rename_symbol_scope_all: false,
            rename_symbol_input,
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
            show_git_diff_modal: false,
            git_diff_target: None,
            git_diff_content: String::new(),
            git_diff_error: None,
            git_diff_loading: false,
            git_branches,
            loaded_plugins,
            shared_plugins,
            custom_live_templates,
            shared_live_templates,
            live_tpl_trigger_input,
            live_tpl_desc_input,
            live_tpl_body_input,
            live_tpl_error: None,
            multi_cursor_tab_id: None,
            multi_cursor_needle: String::new(),
            multi_cursor_ranges: Vec::new(),
            folded_lines_by_tab: HashMap::new(),
            update_check_status: None,
            update_release_url: None,
            inline_edit_active: false,
            inline_edit_input,
            cell_edit_error: None,
            date_picker_open: false,
            date_picker_year: today_y,
            date_picker_month: today_m,
            date_picker_time: today_time,
            date_picker_time_input,
            fk_lookup_open: false,
            fk_lookup_loading: false,
            fk_lookup_rows: Vec::new(),
            fk_lookup_error: None,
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
            schema_revision: 0,
            er_zoom: 1.0,
            er_pan: (0.0, 0.0),
            er_page: 0,
            er_focus_table: None,
            er_focus_hops: 1,
            er_cached_diagram: None,
            er_cached_layout: None,
            er_cache_key: None,
            er_node_overrides: HashMap::new(),
            er_dragging_pan: None,
            er_dragging_node: None,
            er_drag_moved: false,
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
            palette_tab: PaletteTab::All,
            dialog_window_state: DialogWindowState::Closed,
            palette_input,
            palette_items: Vec::new(),
            palette_selected: 0,
            palette_scroll_handle: ScrollHandle::new(),
            show_connect_modal: false,
            editing_connection_id: None,
            connect_engine: ConnectFormEngine::Postgres,
            connect_read_only: false,
            connect_save: true,
            connect_env: EnvironmentTag::Development,
            connect_ssl: SslMode::Prefer,
            connect_ssl_root_cert_input,
            connect_auth_type: AuthType::UserAndPassword,
            connect_url_only: false,
            connect_oracle_conn_type: OracleConnectionType::ServiceName,
            connect_oracle_tns_admin_input,
            connect_use_ssh: false,
            connect_ssh_auth_mode: connections::ConnectSshAuthMode::KeyFile,
            connect_use_aws_iam: false,
            connect_aws_region_input,
            connect_aws_access_key_input,
            connect_aws_secret_key_input,
            connect_aws_session_token_input,
            connect_name_input,
            connect_folder_selected: None,
            connect_folder_dropdown_open: false,
            connect_host_input,
            connect_port_input,
            connect_db_input,
            connect_user_input,
            connect_password_input,
            connect_uri_input,
            connect_url_show_secret: false,
            connect_syncing_fields: false,
            connect_last_synced_url: "postgres://postgres@localhost:5432/postgres".to_string(),
            connect_last_synced_fields: StructuredConnectionFields::defaults_for(
                EngineKind::Postgres,
            ),
            connect_last_auto_name: None,
            connect_ssh_host_input,
            connect_ssh_user_input,
            connect_ssh_key_input,
            connect_ssh_passphrase_input,
            connect_ssh_password_input,
            connect_error: None,
            connect_test_result: None,
            password_prompt: None,
            password_prompt_old_input,
            password_prompt_new_input,
            password_prompt_confirm_input,
            is_testing_connection: false,
            is_connecting: false,
            conn_op_started_at: None,
            conn_op_abort: None,
            conn_op_generation: 0,
            conn_op_label: None,
            test_conn_started_at: None,
            test_conn_abort: None,
            test_conn_generation: 0,
            conn_timer_running: false,
            show_transfer_modal: false,
            transfer_status: None,
            detected_datagrip_dirs: Vec::new(),
            connection_folders,
            copied_folder_path: None,
            show_new_folder_modal: false,
            new_folder_parent: None,
            rename_folder_source: None,
            new_folder_name_input,
            new_folder_error: None,
            selected_connection_ids: HashSet::new(),
            selection_anchor_conn_id: None,
            pending_open_export_tab: None,
            confirm_delete_connections: Vec::new(),
            copy_format,
            copy_include_headers: true,
            show_export_modal: false,
            export_format: copy_format,
            export_include_headers: true,
            export_delimiter: CsvDelimiter::Comma,
            export_selected_only: false,
            export_all_no_limit: false,
            export_is_fetching_all: false,
            export_preview_editor,
            show_sidebar,
            left_tool_window: initial_left_tool_window,
            results_on_right,
            split_editor_tab_id: None,
            split_orientation: SplitOrientation::Horizontal,
            split_pane_focus: SplitPaneFocus::Primary,
            split_resizable_state,
            show_data_compare_modal: false,
            data_compare_left_idx: 0,
            data_compare_right_idx: 1,
            data_compare_key_cols: Vec::new(),
            data_compare_selected: HashSet::new(),
            data_compare_direction: CompareDirection::LeftToRight,
            data_compare_loose: false,
            data_compare_filter: 0,
            data_compare_show_sql: false,
            data_compare_result: None,
            show_db_search_modal: false,
            db_search_input,
            keymap_preset,
            custom_keybindings,
            settings_shortcut_filter_input,
            recording_shortcut: None,
            shortcut_conflict: None,
            show_table_designer_modal: false,
            designer_tab: DesignerTab::Columns,
            designer_edit_col_idx: None,
            designer_table_name,
            designer_col_name,
            designer_col_type,
            designer_col_default,
            designer_col_pk: false,
            designer_col_nullable: true,
            designer_columns: vec![
                DesignerColumn {
                    original_name: None,
                    name: "id".to_string(),
                    data_type: "INTEGER".to_string(),
                    is_pk: true,
                    nullable: false,
                    default_val: String::new(),
                },
                DesignerColumn {
                    original_name: None,
                    name: "created_at".to_string(),
                    data_type: "TIMESTAMP".to_string(),
                    is_pk: false,
                    nullable: false,
                    default_val: "CURRENT_TIMESTAMP".to_string(),
                },
            ],
            designer_fk_col,
            designer_fk_target_table,
            designer_fk_target_col,
            designer_idx_name,
            designer_idx_cols,
            designer_idx_unique: false,
            designer_con_name,
            designer_con_expr,
            designer_con_is_unique: false,
            show_dump_modal: false,
            dump_tools: NativeDumpTools {
                pg_dump: false,
                pg_restore: false,
                mysqldump: false,
                sqlite3: false,
            },
            dump_tools_loading: false,
            dump_options: DumpOptions::default(),
            dump_cli_log: String::new(),
            dump_cancel_flag: None,
            dump_status: None,
            is_dumping: false,
            show_import_wizard_modal: false,
            import_wizard_path: None,
            import_wizard_opts: ImportParseOptions::default(),
            import_wizard_mappings: Vec::new(),
            import_wizard_running: false,
            import_wizard_progress: None,
            import_wizard_cancel: None,
            import_wizard_delimiter_input,
            import_wizard_null_input,
            import_wizard_data: None,
            import_wizard_table_input,
            import_wizard_create_table: true,
            import_wizard_status: None,
            saved_snippets,
            snippet_search_input,
            snippet_title_input,
            snippet_tags_input,
            snippet_engine_filter: None,
            snippet_show_save_form: false,
            show_exec_routine_modal: false,
            exec_routine_schema: String::new(),
            exec_routine_name: String::new(),
            exec_routine_kind: String::new(),
            exec_routine_params: Vec::new(),
            exec_routine_inputs: Vec::new(),
            show_prod_confirm_modal: false,
            prod_confirm_statements: Vec::new(),
            prod_confirm_warnings: Vec::new(),
            prod_confirm_input,
            show_chart_view: false,
            chart_kind: ChartKind::Bar,
            chart_y_col: None,
            custom_themes,
            active_custom_theme_id,
            show_sessions_modal: false,
            sessions_list: Vec::new(),
            sessions_loading: false,
            sessions_error: None,
            export_use_custom_template: false,
            export_active_plugin_tpl: None,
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
            show_ai_sidebar: initial_show_ai_sidebar,
            ai_show_history: false,
            ai_history,
            ai_active_prompt: None,
            ai_messages: Vec::new(),
            ai_show_diff_preview: false,
            ai_prompt_input,
            ai_response: String::new(),
            ai_loading: false,
            ai_error: None,
            ai_abort: None,
            ai_request_gen: 0,
            ai_attached_tables: Vec::new(),
            ai_mention_query: None,
            ai_show_table_picker: false,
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
            show_demo_connection,
            _subscriptions: vec![
                hist_sub,
                scratch_picker_sub,
                pal_sub,
                insp_sub,
                ai_prompt_sub,
                ai_mention_sub,
                find_input_sub,
                replace_input_sub,
                grid_search_sub,
                grid_jump_page_sub,
                date_time_sub,
                tab_rename_sub,
                rename_symbol_sub,
                result_rename_sub,
                host_sub,
                port_sub,
                db_sub,
                user_sub,
                pass_sub,
                uri_sub,
                password_prompt_new_sub,
                password_prompt_confirm_sub,
                schema_filter_sub,
                db_search_sub,
                shortcut_filter_sub,
                folder_name_sub,
                inline_edit_sub,
                settings_max_rows_sub,
                manage_filter_sub,
                snippet_search_sub,
            ],
        };

        for idx in 0..workspace.tabs.len() {
            workspace.subscribe_tab_events(idx, window, cx);
        }
        if !demo_has_console {
            workspace.persist_consoles_for_connection(demo_id, cx);
        }

        if auto_connect {
            let initial_conn_id = last_active_connection_id
                .filter(|id| {
                    workspace
                        .connections
                        .iter()
                        .any(|c| c.config.id == *id && (!c.is_demo || show_demo_connection))
                })
                .or_else(|| {
                    if !show_demo_connection {
                        workspace
                            .connections
                            .iter()
                            .find(|c| !c.is_demo)
                            .map(|c| c.config.id)
                    } else {
                        None
                    }
                })
                .unwrap_or(demo_id);

            if initial_conn_id != demo_id {
                workspace.switch_connection(initial_conn_id, window, cx);
                for path in &startup_paths {
                    workspace.open_external_path(path, window, cx);
                }
            } else {
                workspace.refresh_schema(cx);
                if startup_paths.is_empty() {
                    workspace.run_active_tab_smart(cx);
                } else {
                    for path in &startup_paths {
                        workspace.open_external_path(path, window, cx);
                    }
                }
            }
        }
        workspace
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
        if self.pending_scroll_audit_log_bottom && self.bottom_tab == BottomTab::AuditLog {
            self.pending_scroll_audit_log_bottom = false;
            let handle = self.audit_log_scroll_handle.clone();
            handle.scroll_to_bottom();
            window.on_next_frame(move |_, _| {
                handle.scroll_to_bottom();
            });
        }
        if self.pending_scroll_live_output_bottom && self.bottom_tab == BottomTab::Output {
            self.pending_scroll_live_output_bottom = false;
            let handle = self.live_output_scroll_handle.clone();
            handle.scroll_to_bottom();
            window.on_next_frame(move |_, _| {
                handle.scroll_to_bottom();
            });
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
                let param_display = if name.starts_with('$') || name.starts_with('?') {
                    name.clone()
                } else {
                    format!(":{name}")
                };
                let inp = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(format!("Value for {param_display}"))
                        .default_value(default_val)
                });
                let sub = cx.subscribe(&inp, |ws, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        ws.submit_query_params_and_run(cx);
                    }
                });
                self._subscriptions.push(sub);
                if idx == 0 {
                    inp.update(cx, |i, cx| i.focus(window, cx));
                }
                self.param_inputs.push((name, inp));
            }
        }

        self.sync_native_dialog_window(window, cx);
        let viewport = window.viewport_size();

        v_flex()
            .relative()
            .size_full()
            .key_context(self.keymap_preset_enum().workspace_key_context())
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
            .on_action(cx.listener(|ws, _: &RenameSymbol, window, cx| {
                if ws.show_rename_symbol_modal {
                    ws.close_rename_symbol_modal(window, cx);
                } else if !ws.has_open_modal() {
                    ws.open_rename_symbol_modal(window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &SelectNextOccurrence, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.select_next_occurrence_in_editor(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &JumpToMatchingBracket, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.jump_to_matching_bracket_in_editor(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &FoldAll, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.fold_all_sql(cx);
            }))
            .on_action(cx.listener(|ws, _: &UnfoldAll, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.unfold_all_sql(cx);
            }))
            .on_action(cx.listener(|ws, _: &ToggleFold, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.toggle_fold_at_cursor(cx);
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
                ws.toggle_palette_tab(PaletteTab::All, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenPaletteActions, window, cx| {
                ws.toggle_palette_tab(PaletteTab::Actions, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenPaletteConnections, window, cx| {
                ws.toggle_palette_tab(PaletteTab::Connections, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenPaletteObjects, window, cx| {
                ws.toggle_palette_tab(PaletteTab::Objects, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &PaletteNextTab, _window, cx| {
                if ws.show_palette {
                    ws.set_palette_tab(ws.palette_tab.next(), cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &PalettePrevTab, _window, cx| {
                if ws.show_palette {
                    ws.set_palette_tab(ws.palette_tab.prev(), cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ToggleInspector, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::ToggleInspector, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ToggleTheme, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::ToggleTheme, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &InspectTableDdl, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::InspectTableDdl, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &OpenDiffPreview, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::OpenDiffPreview, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &OpenInsertRow, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::OpenInsertRow, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &OpenExportDialog, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::OpenExportDialog, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ExportCsv, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(
                        PaletteAction::ExportFile(ExportFormat::Csv),
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|ws, _: &ExportJsonl, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(
                        PaletteAction::ExportFile(ExportFormat::Jsonl),
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|ws, _: &ExportSql, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(
                        PaletteAction::ExportFile(ExportFormat::SqlInserts),
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|ws, _: &ExportMarkdown, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(
                        PaletteAction::ExportFile(ExportFormat::Markdown),
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|ws, _: &ImportCsv, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::ImportCsv, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ReconnectActive, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::ReconnectActive, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &ShowHistory, window, cx| {
                if !ws.has_open_modal() {
                    ws.execute_palette_action(PaletteAction::ShowHistory, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &RenameFolder, window, cx| {
                if !ws.has_open_modal()
                    && let Some(folder_path) = ws
                        .selected_explorer_node
                        .as_deref()
                        .and_then(|s| s.strip_prefix("conn-folder:"))
                        .map(str::to_string)
                {
                    ws.open_rename_folder_modal(folder_path, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &NewScratchFile, window, cx| {
                if ws.show_scratch_picker {
                    ws.close_scratch_picker(window, cx);
                } else if !ws.has_open_modal() {
                    ws.open_new_scratch_picker(window, cx);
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
                let _ = ws.store.set_setting(
                    SHOW_SIDEBAR_KEY,
                    if ws.show_sidebar { "true" } else { "false" },
                );
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &NextTab, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.cycle_active_tab(1, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &PrevTab, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.cycle_active_tab(-1, window, cx);
            }))
            .on_action(cx.listener(|ws, _: &ReopenClosedTab, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.reopen_last_closed_tab(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &TogglePinTab, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                let tab_id = ws.active_tab().id;
                ws.toggle_pin_editor_tab(tab_id, cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenFindReplace, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                let grid_focused = ws.results_focus_handle.contains_focused(window, cx)
                    || ws
                        .active_tab()
                        .table_state
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window);
                if grid_focused {
                    ws.show_grid_search_bar = true;
                    ws.grid_search_input
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                    cx.notify();
                    return;
                }
                let (sql, sel) = {
                    let ed = ws.active_tab().editor_state.read(cx);
                    (ed.value().to_string(), ed.selected_range())
                };
                let (seed_query, seed_scope) = crate::find_replace::initial_find_seed(&sql, sel);
                if let Some(q) = seed_query {
                    ws.find_input.update(cx, |i, cx| i.set_value(q, window, cx));
                    ws.find_opts.in_selection = false;
                    ws.find_selection_scope = None;
                } else if let Some(scope) = seed_scope {
                    ws.find_opts.in_selection = true;
                    ws.find_selection_scope = Some(scope);
                }
                ws.show_find_bar = true;
                ws.sync_editor_find_highlights(window, cx);
                ws.find_input.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &OpenReplace, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                let (sql, sel) = {
                    let ed = ws.active_tab().editor_state.read(cx);
                    (ed.value().to_string(), ed.selected_range())
                };
                let (seed_query, seed_scope) = crate::find_replace::initial_find_seed(&sql, sel);
                if let Some(q) = seed_query {
                    ws.find_input.update(cx, |i, cx| i.set_value(q, window, cx));
                    ws.find_opts.in_selection = false;
                    ws.find_selection_scope = None;
                } else if let Some(scope) = seed_scope {
                    ws.find_opts.in_selection = true;
                    ws.find_selection_scope = Some(scope);
                }
                ws.show_find_bar = true;
                ws.find_show_replace = true;
                ws.sync_editor_find_highlights(window, cx);
                ws.find_input.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &QuickFix, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.show_quick_fix_menu = !ws.show_quick_fix_menu;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &OpenColumnPicker, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.show_column_picker = !ws.show_column_picker;
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ToggleResultsPane, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.show_results_pane = !ws.show_results_pane;
                let _ = ws.store.set_setting(
                    SHOW_RESULTS_PANE_KEY,
                    if ws.show_results_pane {
                        "true"
                    } else {
                        "false"
                    },
                );
                cx.notify();
            }))
            .on_action(cx.listener(|ws, _: &ToggleSplitEditor, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.toggle_split_editor(window, cx);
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
            .on_action(cx.listener(|ws, _: &OpenTableDesigner, window, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.open_create_table_designer(window, cx);
            }))
            .on_action(cx.listener(|ws, _: &OpenDumpRestore, _, cx| {
                if ws.has_open_modal() {
                    return;
                }
                ws.open_dump_modal(cx);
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
                    ws.fk_lookup_open = false;
                    ws.fk_lookup_loading = false;
                    ws.fk_lookup_rows.clear();
                    ws.fk_lookup_error = None;
                    ws.results_focus_handle.focus(window, cx);
                    cx.notify();
                } else if ws.date_picker_open {
                    ws.date_picker_open = false;
                    cx.notify();
                } else if ws.active_popover.take().is_some() {
                    cx.notify();
                } else if ws.show_quick_fix_menu {
                    ws.show_quick_fix_menu = false;
                    cx.notify();
                } else if ws.show_column_picker {
                    ws.show_column_picker = false;
                    cx.notify();
                } else if ws.show_grid_search_bar {
                    ws.show_grid_search_bar = false;
                    cx.notify();
                } else if ws.show_find_bar {
                    ws.show_find_bar = false;
                    ws.find_selection_scope = None;
                    ws.clear_editor_find_highlights(cx);
                    cx.notify();
                } else if ws.ollama_dropdown_open_sidebar {
                    ws.ollama_dropdown_open_sidebar = false;
                    cx.notify();
                } else if ws.ollama_dropdown_open_settings {
                    ws.ollama_dropdown_open_settings = false;
                    cx.notify();
                } else if ws.connect_engine_dropdown_open {
                    ws.connect_engine_dropdown_open = false;
                    cx.notify();
                } else if ws.connect_folder_dropdown_open {
                    ws.connect_folder_dropdown_open = false;
                    cx.notify();
                } else if ws.show_params_modal {
                    ws.show_params_modal = false;
                    ws.pending_param_statements.clear();
                    ws.param_inputs.clear();
                    cx.notify();
                } else if ws.renaming_tab_id.is_some() {
                    ws.renaming_tab_id = None;
                    cx.notify();
                } else if ws.renaming_result_id.is_some() {
                    ws.renaming_result_id = None;
                    cx.notify();
                } else if ws.history_detail_entry.is_some() {
                    ws.history_detail_entry = None;
                    cx.notify();
                } else if ws.password_prompt.is_some() {
                    ws.password_prompt = None;
                    cx.notify();
                } else if ws.show_usages_modal {
                    ws.show_usages_modal = false;
                    cx.notify();
                } else if ws.show_copy_table_modal {
                    ws.show_copy_table_modal = false;
                    cx.notify();
                } else if ws.rename_folder_source.is_some() {
                    ws.rename_folder_source = None;
                    ws.new_folder_error = None;
                    cx.notify();
                } else if ws.show_new_folder_modal {
                    ws.show_new_folder_modal = false;
                    ws.new_folder_parent = None;
                    ws.new_folder_error = None;
                    cx.notify();
                } else if ws.show_manage_databases_modal {
                    ws.show_manage_databases_modal = false;
                    ws.manage_target_conn_id = None;
                    cx.notify();
                } else if ws.show_manage_schemas_modal {
                    ws.show_manage_schemas_modal = false;
                    ws.manage_target_conn_id = None;
                    cx.notify();
                } else if !ws.confirm_delete_connections.is_empty() {
                    ws.confirm_delete_connections.clear();
                    cx.notify();
                } else if ws.show_sessions_modal {
                    ws.show_sessions_modal = false;
                    cx.notify();
                } else if ws.show_prod_confirm_modal {
                    ws.show_prod_confirm_modal = false;
                    ws.prod_confirm_statements.clear();
                    cx.notify();
                } else if ws.show_exec_routine_modal {
                    ws.show_exec_routine_modal = false;
                    cx.notify();
                } else if ws.show_table_designer_modal {
                    ws.show_table_designer_modal = false;
                    ws.designer_alter_target = None;
                    ws.designer_alter_ops.clear();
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
                } else if ws.show_settings_modal {
                    ws.show_settings_modal = false;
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
                } else if ws.show_rename_symbol_modal {
                    ws.close_rename_symbol_modal(window, cx);
                } else if ws.show_scratch_picker {
                    ws.close_scratch_picker(window, cx);
                } else if ws.show_palette {
                    ws.close_palette(window, cx);
                } else if ws.selected_connection_ids.len() > 1 {
                    ws.selected_connection_ids.clear();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &PaletteUp, _, cx| {
                if ws.show_scratch_picker {
                    let count = ws.filtered_scratch_picker_choices(cx).len();
                    if count > 0 {
                        ws.scratch_picker_selected_idx = if ws.scratch_picker_selected_idx == 0 {
                            count - 1
                        } else {
                            ws.scratch_picker_selected_idx - 1
                        };
                        cx.notify();
                    }
                } else if ws.show_palette && !ws.palette_items.is_empty() {
                    ws.palette_selected = if ws.palette_selected == 0 {
                        ws.palette_items.len() - 1
                    } else {
                        ws.palette_selected - 1
                    };
                    ws.palette_scroll_handle.scroll_to_item(ws.palette_selected);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &PaletteDown, _, cx| {
                if ws.show_scratch_picker {
                    let count = ws.filtered_scratch_picker_choices(cx).len();
                    if count > 0 {
                        ws.scratch_picker_selected_idx =
                            (ws.scratch_picker_selected_idx + 1) % count;
                        cx.notify();
                    }
                } else if ws.show_palette && !ws.palette_items.is_empty() {
                    ws.palette_selected = (ws.palette_selected + 1) % ws.palette_items.len();
                    ws.palette_scroll_handle.scroll_to_item(ws.palette_selected);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|ws, _: &PaletteConfirm, window, cx| {
                if ws.show_scratch_picker {
                    ws.confirm_scratch_picker_selection(window, cx);
                } else if ws.show_palette {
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
            .on_action(cx.listener(|ws, _: &GridMoveUp, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::Up, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridMoveDown, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::Down, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridMoveLeft, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::Left, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridMoveRight, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::Right, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridMoveHome, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::Home, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridMoveEnd, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::End, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridMovePageUp, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::PageUp, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridMovePageDown, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::PageDown, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridTabNext, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::TabNext, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridTabPrev, window, cx| {
                if !ws.has_open_modal() {
                    ws.move_grid_selection(crate::grid_power::GridMoveDir::TabPrev, window, cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridSetNull, _, cx| {
                if !ws.has_open_modal() {
                    ws.set_selected_grid_cells_null(cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridPaste, _, cx| {
                if !ws.has_open_modal() {
                    ws.paste_clipboard_into_grid(cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridCloneRow, _, cx| {
                if !ws.has_open_modal() {
                    ws.clone_selected_grid_row(cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridUndo, _, cx| {
                if !ws.has_open_modal() {
                    ws.undo_grid_edit(cx);
                }
            }))
            .on_action(cx.listener(|ws, _: &GridRedo, _, cx| {
                if !ws.has_open_modal() {
                    ws.redo_grid_edit(cx);
                }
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
                        let is_non_sql_scratch = self.active_tab().kind == TabKind::Scratch
                            && self.active_tab().scratch_language != ScratchLanguage::Sql;
                        let editor_results: AnyElement =
                            if is_non_sql_scratch || !self.show_results_pane {
                                div()
                                    .size_full()
                                    .overflow_hidden()
                                    .child(self.render_editor_pane(cx))
                                    .into_any_element()
                            } else if self.results_on_right {
                                h_resizable("editor-results-split-h")
                                    .child(
                                        resizable_panel()
                                            .size(px(460.))
                                            .size_range(px(240.)..px(1800.))
                                            .child(self.render_editor_pane(cx)),
                                    )
                                    .child(resizable_panel().child(self.render_results_pane(cx)))
                                    .into_any_element()
                            } else {
                                v_resizable("editor-results-split")
                                    .child(
                                        resizable_panel()
                                            .size(px(260.))
                                            .size_range(px(110.)..px(1600.))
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
                                .when_some(self.active_popover.as_ref(), |d, popover| {
                                    let el: AnyElement = match popover {
                                        ActivePopover::EditorContext(pos) => self
                                            .render_editor_context_menu(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::TabContext(tab_id, pos) => self
                                            .render_tab_context_menu(*tab_id, *pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::ResultTabContext(res_id, ridx, pos) => self
                                            .render_result_tab_context_menu(
                                                *res_id, *ridx, *pos, viewport, cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::GridCellContext {
                                            data_row,
                                            data_col,
                                            visual_row,
                                            pos,
                                        } => self
                                            .render_grid_cell_context_menu(
                                                *data_row,
                                                *data_col,
                                                *visual_row,
                                                *pos,
                                                viewport,
                                                cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::HistoryContext(entry_id, pos) => self
                                            .render_history_context_menu(
                                                *entry_id, *pos, viewport, cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::ConnectionContext(conn_id, pos) => self
                                            .render_connection_context_menu(
                                                *conn_id, *pos, viewport, cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::FolderContext(folder_path, pos) => self
                                            .render_folder_context_menu(
                                                folder_path.clone(),
                                                *pos,
                                                viewport,
                                                cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::SidebarEmptyContext(pos) => self
                                            .render_sidebar_empty_context_menu(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::NewExplorerMenu(pos) => self
                                            .render_new_explorer_menu(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::TableContext(tbl, pos) => self
                                            .render_table_context_menu(tbl, *pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::SchemaNodeContext {
                                            kind,
                                            schema,
                                            name,
                                            table_name,
                                            pos,
                                        } => self
                                            .render_schema_node_context_menu(
                                                *kind,
                                                schema,
                                                name,
                                                table_name.as_deref(),
                                                *pos,
                                                viewport,
                                                cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::ScriptContext {
                                            path,
                                            is_scratch,
                                            pos,
                                        } => self
                                            .render_script_context_menu(
                                                path,
                                                *is_scratch,
                                                *pos,
                                                viewport,
                                                cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::CopyFormatMenu(pos) => self
                                            .render_copy_format_menu(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::DatabaseDropdown(pos) => self
                                            .render_database_dropdown(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::ConnectionDropdown(pos) => self
                                            .render_connection_dropdown(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::TabConnectionDropdown(tab_id, pos) => self
                                            .render_tab_connection_dropdown(
                                                *tab_id, *pos, viewport, cx,
                                            )
                                            .into_any_element(),
                                        ActivePopover::SchemaDropdown(pos) => self
                                            .render_schema_dropdown(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::TabSchemaDropdown(tab_id, pos) => self
                                            .render_tab_schema_dropdown(*tab_id, *pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::ScratchLangDropdown(pos) => self
                                            .render_scratch_lang_dropdown(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::TabOverflowMenu(pos) => self
                                            .render_tab_overflow_menu(*pos, viewport, cx)
                                            .into_any_element(),
                                        ActivePopover::ResultTabOverflowMenu(pos) => self
                                            .render_result_tab_overflow_menu(*pos, viewport, cx)
                                            .into_any_element(),
                                    };
                                    d.child(el)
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
                            })
                            .when(self.show_scratch_picker, |d| {
                                d.child(self.render_scratch_picker_overlay(cx))
                            })
                            .when(self.show_rename_symbol_modal, |d| {
                                d.child(self.render_rename_symbol_overlay(cx))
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

#[cfg(test)]
mod folder_drag_tests {
    use super::{normalize_folder_path, rewrite_folder_path_on_move};

    #[core::prelude::v1::test]
    fn normalizes_and_rewrites_nested_folder_paths_on_drag_and_drop() {
        assert_eq!(
            normalize_folder_path(Some(" Production / EU / ")),
            Some("Production/EU".to_string())
        );
        assert_eq!(normalize_folder_path(Some(" / ")), None);

        // Move folder "Staging" into "Cloud/AWS"
        assert_eq!(
            rewrite_folder_path_on_move(Some("Staging"), "Staging", Some("Cloud/AWS")),
            Some("Cloud/AWS/Staging".to_string())
        );
        assert_eq!(
            rewrite_folder_path_on_move(Some("Staging/EU"), "Staging", Some("Cloud/AWS")),
            Some("Cloud/AWS/Staging/EU".to_string())
        );
        // Move subfolder "Cloud/AWS/Staging" back to Root
        assert_eq!(
            rewrite_folder_path_on_move(Some("Cloud/AWS/Staging/EU"), "Cloud/AWS/Staging", None),
            Some("Staging/EU".to_string())
        );
        // Cycle prevention: cannot move "Cloud" into "Cloud/AWS"
        assert_eq!(
            rewrite_folder_path_on_move(Some("Cloud"), "Cloud", Some("Cloud/AWS")),
            None
        );
    }
}

#[cfg(test)]
mod schema_cache_tests {
    use super::ConnectionEntry;
    use opengrip_core::{ConnectionConfig, SchemaInfo};
    use opengrip_storage::{CachedConnectionMetadata, WorkspaceStore};
    use std::cell::OnceCell;
    use std::collections::HashMap;
    use std::prelude::v1::test;

    fn entry(config: ConnectionConfig) -> ConnectionEntry {
        ConnectionEntry {
            config,
            driver: None,
            is_demo: false,
            auto_commit: true,
            in_transaction: false,
            uncommitted_changes: 0,
            cached_databases: Vec::new(),
            cached_active_database: None,
            schema_cache: OnceCell::new(),
            cached_active_schema: None,
        }
    }

    #[test]
    fn cached_schemas_are_read_on_first_use_and_stay_cleared() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let config = ConnectionConfig::demo_sqlite();
        let schema = SchemaInfo {
            name: "public".into(),
            tables: vec![].into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        };
        let cache = CachedConnectionMetadata {
            schemas_by_db: HashMap::from([("db".to_string(), vec![schema])]),
            ..Default::default()
        };
        store
            .save_connection_metadata_cache(config.id, &cache)
            .unwrap();

        let mut entry = entry(config);
        assert!(entry.schema_cache.get().is_none(), "nothing read up front");
        // Writing to an unread cache must keep what is already on disk.
        entry
            .schema_cache_mut(&store)
            .insert("other".into(), Vec::new());
        assert_eq!(entry.schema_cache(&store).len(), 2);
        assert_eq!(entry.schema_cache(&store)["db"][0].name, "public");

        // Clearing must not fall back to the stale copy on disk.
        entry.clear_schema_cache();
        assert!(entry.schema_cache(&store).is_empty());
    }
}

#[cfg(test)]
mod workspace_unit_tests {
    use super::{
        ConnFolderNode, ConnectFormEngine, SettingsCategory, UiIcon, parse_console_number,
    };
    use std::collections::HashSet;
    use std::prelude::v1::test;

    #[test]
    fn conn_folder_node_counts_nested_connections_recursively() {
        let mut root = ConnFolderNode::default();
        assert_eq!(root.total_connections(), 0);
        root.connection_indices.push(0);

        let mut cloud = ConnFolderNode::default();
        cloud.connection_indices.extend([1, 2]);

        let mut aws = ConnFolderNode::default();
        aws.connection_indices.push(3);

        let mut prod = ConnFolderNode::default();
        prod.connection_indices.extend([4, 5]);

        aws.subfolders.insert("Prod".to_string(), prod);
        cloud.subfolders.insert("AWS".to_string(), aws);
        cloud
            .subfolders
            .insert("Empty".to_string(), ConnFolderNode::default());
        root.subfolders.insert("Cloud".to_string(), cloud);

        assert_eq!(
            root.subfolders["Cloud"].subfolders["Empty"].total_connections(),
            0
        );
        assert_eq!(
            root.subfolders["Cloud"].subfolders["AWS"].total_connections(),
            3
        );
        assert_eq!(root.subfolders["Cloud"].total_connections(), 5);
        assert_eq!(root.total_connections(), 6);
    }

    #[test]
    fn parse_console_number_validates_prefix_suffix_and_digits() {
        assert_eq!(parse_console_number("console-1.sql"), Some(1));
        assert_eq!(parse_console_number("console-42.sql"), Some(42));
        assert_eq!(parse_console_number("console-0.sql"), Some(0));
        assert_eq!(parse_console_number("console-.sql"), None);
        assert_eq!(parse_console_number("console-abc.sql"), None);
        assert_eq!(parse_console_number("console-1-copy.sql"), None);
        assert_eq!(parse_console_number("query-1.sql"), None);
        assert_eq!(parse_console_number("console-1.txt"), None);
        assert_eq!(parse_console_number(""), None);
    }

    #[test]
    fn connect_form_engine_round_trips_all_12_engines_with_unique_labels() {
        assert_eq!(ConnectFormEngine::ALL.len(), 12);
        let mut labels = HashSet::new();
        let mut kinds = Vec::new();
        for &eng in ConnectFormEngine::ALL {
            let label = eng.label();
            assert!(!label.is_empty());
            assert!(labels.insert(label), "duplicate label: {label}");
            let kind = eng.to_engine_kind();
            assert!(!kinds.contains(&kind), "duplicate EngineKind: {kind:?}");
            kinds.push(kind);
            assert_eq!(ConnectFormEngine::from_engine_kind(kind), eng);
        }
    }

    #[test]
    fn settings_category_metadata_is_complete_and_distinct() {
        assert_eq!(SettingsCategory::ALL.len(), 6);
        let mut labels = HashSet::new();
        let mut subtitles = HashSet::new();
        for &cat in SettingsCategory::ALL {
            assert!(!cat.label().is_empty());
            assert!(!cat.subtitle().is_empty());
            assert!(labels.insert(cat.label()));
            assert!(subtitles.insert(cat.subtitle()));
        }
        assert_eq!(SettingsCategory::Appearance.icon(), UiIcon::DockBottom);
        assert_eq!(SettingsCategory::EditorData.icon(), UiIcon::SqlFile);
        assert_eq!(SettingsCategory::Keymap.icon(), UiIcon::Search);
        assert_eq!(SettingsCategory::Security.icon(), UiIcon::DatabaseExplorer);
        assert_eq!(SettingsCategory::AiAssistant.icon(), UiIcon::AiSpark);
        assert_eq!(SettingsCategory::PluginsUpdates.icon(), UiIcon::Transfer);
    }
}

#[cfg(test)]
mod headless_workspace_tests {
    extern crate gpui_kit as gpui;

    use super::{
        COMPACT_ROWS_KEY, ConnectFormEngine, ConnectionEntry, EDITOR_FONT_SIZE_KEY,
        GRID_FONT_SIZE_KEY, NativeDialogKind, OpenGripWorkspace, THEME_SETTING_KEY,
        WINDOW_HEIGHT_KEY, WINDOW_WIDTH_KEY,
    };
    use crate::keymap::{KeymapPreset, ShortcutId, shortcut_label_current};
    use crate::themes::ThemePreset;
    use gpui_kit::component::Theme;
    use gpui_kit::{Entity, px, size};
    use opengrip_core::{CellValue, ConnectionConfig, EnvironmentTag};
    use opengrip_storage::{WorkspaceStore, install_sample_plugin};
    use std::cell::OnceCell;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use uuid::Uuid;

    fn setup_workspace(
        cx: &mut gpui::TestAppContext,
        auto_connect: bool,
    ) -> (
        Entity<OpenGripWorkspace>,
        &mut gpui::VisualTestContext,
        Arc<WorkspaceStore>,
        tempfile::TempDir,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
        });
        let store = Arc::new(WorkspaceStore::open_in_memory().expect("in-memory store"));
        let tmp = tempfile::tempdir().expect("temp scripts dir");
        let store_clone = Arc::clone(&store);
        let dir_path = tmp.path().to_path_buf();
        let (view, vcx) = cx.add_window_view(move |window, cx| {
            OpenGripWorkspace::new_for_test(store_clone, dir_path, auto_connect, window, cx)
        });
        (view, vcx, store, tmp)
    }

    fn wait_until(
        cx: &mut gpui::VisualTestContext,
        view: &Entity<OpenGripWorkspace>,
        step: &str,
        timeout: Duration,
        mut predicate: impl FnMut(&mut gpui::VisualTestContext) -> bool,
    ) {
        let deadline = Instant::now() + timeout;
        loop {
            cx.run_until_parked();
            if predicate(cx) {
                return;
            }
            if Instant::now() >= deadline {
                let diag = view.read_with(cx, |ws, _| {
                    let tab = ws.active_tab();
                    format!(
                        "step={step:?}, is_loading_schema={}, is_committing={}, schemas={}, \
                         tab={:?}, is_running={}, pending_edits={}, has_result={}, \
                         last_error={:?}, status_notice={:?}",
                        ws.is_loading_schema,
                        ws.is_committing,
                        ws.schemas.len(),
                        tab.title,
                        tab.is_running,
                        tab.pending_edits_count(),
                        tab.active_result().is_some(),
                        tab.last_error,
                        ws.status_notice,
                    )
                });
                panic!("timed out waiting for async workspace condition: {diag}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[gpui::test]
    fn tab_lifecycle_and_split_editor(cx: &mut gpui::TestAppContext) {
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);
        cx.run_until_parked();

        // Starts with 1 demo console tab ("console-1.sql")
        let initial_tab_id = view.read_with(cx, |ws, _| {
            assert_eq!(ws.tabs.len(), 1);
            assert_eq!(ws.tabs[0].title, "console-1.sql");
            ws.tabs[0].id
        });

        // new_console_tab -> console-2.sql
        let tab2_id = view.update_in(cx, |ws, window, cx| {
            ws.new_console_tab(window, cx);
            assert_eq!(ws.tabs.len(), 2);
            assert_eq!(ws.active_tab_idx, 1);
            assert_eq!(ws.active_tab().title, "console-2.sql");
            ws.active_tab().id
        });

        // open_sql_in_new_tab
        let custom_id = view.update_in(cx, |ws, window, cx| {
            ws.open_sql_in_new_tab("report.sql", "SELECT 42;", window, cx);
            assert_eq!(ws.tabs.len(), 3);
            assert_eq!(ws.active_tab().title, "report.sql");
            assert_eq!(
                ws.active_tab().editor_state.read(cx).value().as_ref(),
                "SELECT 42;"
            );
            ws.active_tab().id
        });

        // duplicate_tab
        let dup_id = view.update_in(cx, |ws, window, cx| {
            ws.duplicate_tab(custom_id, window, cx);
            assert_eq!(ws.tabs.len(), 4);
            assert_eq!(ws.active_tab().title, "report-copy.sql");
            assert_eq!(
                ws.active_tab().editor_state.read(cx).value().as_ref(),
                "SELECT 42;"
            );
            ws.active_tab().id
        });

        // select_tab back to tab 0
        view.update_in(cx, |ws, window, cx| {
            ws.select_tab(0, window, cx);
            assert_eq!(ws.active_tab().id, initial_tab_id);
        });

        // toggle_split_editor opens split with another tab, toggling again closes it
        view.update_in(cx, |ws, window, cx| {
            assert!(ws.split_editor_tab_id.is_none());
            ws.toggle_split_editor(window, cx);
            assert_eq!(ws.split_editor_tab_id, Some(tab2_id));
            ws.split_pane_focus = super::SplitPaneFocus::Secondary;
            assert_eq!(ws.focused_tab().id, tab2_id);
            ws.toggle_split_editor(window, cx);
            assert!(ws.split_editor_tab_id.is_none());
            assert_eq!(ws.split_pane_focus, super::SplitPaneFocus::Primary);
            assert_eq!(ws.focused_tab().id, initial_tab_id);
        });

        // close_tabs_to_right from custom_id closes dup_id
        view.update_in(cx, |ws, _window, cx| {
            ws.close_tabs_to_right(custom_id, cx);
            assert_eq!(ws.tabs.len(), 3);
            assert!(!ws.tabs.iter().any(|t| t.id == dup_id));
        });

        // close_tab closes tab2_id
        view.update_in(cx, |ws, _window, cx| {
            let idx = ws.tab_idx_by_id(tab2_id).unwrap();
            ws.close_tab(idx, cx);
            assert_eq!(ws.tabs.len(), 2);
            assert!(!ws.tabs.iter().any(|t| t.id == tab2_id));
        });

        // close_other_tabs keeps only custom_id
        view.update_in(cx, |ws, _window, cx| {
            ws.close_other_tabs(custom_id, cx);
            assert_eq!(ws.tabs.len(), 1);
            assert_eq!(ws.active_tab().id, custom_id);
        });

        // Closing the last remaining tab is prevented
        view.update_in(cx, |ws, _window, cx| {
            ws.close_tab(0, cx);
            assert_eq!(ws.tabs.len(), 1);
        });
    }

    #[gpui::test]
    fn chrome_modals_palette_fonts_compact_rows_and_themes(cx: &mut gpui::TestAppContext) {
        let (view, cx, store, _tmp) = setup_workspace(cx, false);
        cx.run_until_parked();

        // Palette open -> filter -> close
        view.update_in(cx, |ws, window, cx| {
            assert!(!ws.has_open_modal());
            ws.open_palette(window, cx);
            assert!(ws.show_palette);
            assert!(ws.has_open_modal());
            let all_count = ws.palette_items.len();
            assert!(all_count > 0);

            ws.palette_input.update(cx, |inp, cx| {
                inp.set_value("theme", window, cx);
            });
            ws.refresh_palette_items(cx);
            assert!(!ws.palette_items.is_empty());
            assert!(ws.palette_items.len() <= all_count);

            ws.close_palette(window, cx);
            assert!(!ws.show_palette);
            assert!(!ws.has_open_modal());
        });

        // active_dialog_kind priority ladder & close_all_modals
        view.update_in(cx, |ws, _window, _cx| {
            ws.show_manage_schemas_modal = true;
            assert_eq!(
                ws.active_dialog_kind(),
                Some(NativeDialogKind::ManageSchemas)
            );
            ws.show_about_modal = true;
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::About));
            ws.show_settings_modal = true;
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::Settings));
            ws.show_connect_modal = true;
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::Connect));
            ws.show_params_modal = true;
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::Params));
            ws.show_prod_confirm_modal = true;
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::ProdConfirm));
            ws.confirm_delete_connections = vec![Uuid::new_v4()];
            assert_eq!(
                ws.active_dialog_kind(),
                Some(NativeDialogKind::DeleteConnectionConfirm)
            );
            assert!(ws.has_open_modal());

            ws.close_all_modals();
            assert_eq!(ws.active_dialog_kind(), None);
            assert!(!ws.has_open_modal());
        });

        // Font sizes (clamped + persisted + propagated across multiple tabs) and compact_rows
        view.update_in(cx, |ws, window, cx| {
            ws.new_console_tab(window, cx);
            assert_eq!(ws.tabs.len(), 2);

            ws.set_editor_font_size(4.0, cx);
            assert_eq!(ws.editor_font_size, 10.0);
            assert_eq!(Theme::global(cx).mono_font_size, px(10.0));
            ws.set_editor_font_size(40.0, cx);
            assert_eq!(ws.editor_font_size, 22.0);
            assert_eq!(
                store.get_setting(EDITOR_FONT_SIZE_KEY).unwrap().as_deref(),
                Some("22")
            );

            ws.set_grid_font_size(6.0, cx);
            assert_eq!(ws.grid_font_size, 10.0);
            ws.set_grid_font_size(30.0, cx);
            assert_eq!(ws.grid_font_size, 20.0);
            assert_eq!(
                store.get_setting(GRID_FONT_SIZE_KEY).unwrap().as_deref(),
                Some("20")
            );

            let initial_compact = ws.compact_rows;
            ws.toggle_compact_rows(cx);
            assert_eq!(ws.compact_rows, !initial_compact);
            assert_eq!(
                store.get_setting(COMPACT_ROWS_KEY).unwrap().as_deref(),
                Some(if ws.compact_rows { "true" } else { "false" })
            );

            // persist_window_size clamping
            ws.persist_window_size(size(px(300.), px(9999.)));
            assert_eq!(
                store.get_setting(WINDOW_WIDTH_KEY).unwrap().as_deref(),
                Some("960")
            );
            assert_eq!(
                store.get_setting(WINDOW_HEIGHT_KEY).unwrap().as_deref(),
                Some("1600")
            );
        });

        // apply_theme_preset & toggle_theme
        view.update_in(cx, |ws, window, cx| {
            ws.apply_theme_preset(ThemePreset::OpenGripLight, window, cx);
            assert_eq!(ws.theme_preset, ThemePreset::OpenGripLight);
            assert_eq!(
                store.get_setting(THEME_SETTING_KEY).unwrap().as_deref(),
                Some(ThemePreset::OpenGripLight.id())
            );

            let expected_next = ws.theme_preset.next();
            ws.toggle_theme(window, cx);
            assert_eq!(ws.theme_preset, expected_next);
        });
    }

    #[gpui::test]
    fn safety_guards_trigger_prod_confirm_and_param_modals(cx: &mut gpui::TestAppContext) {
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);
        cx.run_until_parked();

        // Mark active Demo SQLite connection as Production to test PROD write guard
        view.update_in(cx, |ws, _window, cx| {
            ws.connections[0].config.environment = EnvironmentTag::Production;
            ws.execute_statements_in_active_tab(vec!["DELETE FROM users".to_string()], cx);
            assert!(ws.show_prod_confirm_modal);
            assert_eq!(ws.prod_confirm_statements, vec!["DELETE FROM users"]);
            assert!(!ws.prod_confirm_warnings.is_empty());
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::ProdConfirm));
        });

        // Switch back to Development and run a parameterized query -> triggers :param modal
        view.update_in(cx, |ws, _window, cx| {
            ws.close_all_modals();
            ws.connections[0].config.environment = EnvironmentTag::Development;
            ws.execute_statements_in_active_tab(
                vec!["SELECT * FROM users WHERE role = :role AND id > :min_id".to_string()],
                cx,
            );
            assert!(ws.show_params_modal);
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::Params));
            assert_eq!(ws.pending_param_statements.len(), 1);
            assert!(
                ws.status_notice
                    .as_deref()
                    .is_some_and(|s| s.contains("role") && s.contains("min_id"))
            );
        });
    }

    #[gpui::test]
    fn connections_folders_and_bidirectional_url_sync(cx: &mut gpui::TestAppContext) {
        let (view, cx, store, _tmp) = setup_workspace(cx, false);
        cx.run_until_parked();

        let demo_id = view.read_with(cx, |ws, _| ws.connections[0].config.id);

        // Add two saved connections in nested folders + an empty folder
        let mut c1 = ConnectionConfig::sqlite_file("Orders DB", "/tmp/orders.sqlite");
        c1.folder = Some("Cloud/AWS".to_string());
        let c1_id = c1.id;
        let mut c2 = ConnectionConfig::sqlite_file("Billing DB", "/tmp/billing.sqlite");
        c2.folder = Some("Cloud/AWS/Prod".to_string());
        let c2_id = c2.id;

        store.save_connection(&c1).unwrap();
        store.save_connection(&c2).unwrap();

        view.update_in(cx, |ws, window, cx| {
            ws.connection_folders.push("Analytics/Empty".to_string());
            for cfg in [c1.clone(), c2.clone()] {
                ws.connections.push(ConnectionEntry {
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

            // all_connection_folders expands ancestor prefixes
            let folders = ws.all_connection_folders();
            assert_eq!(
                folders,
                vec![
                    "Analytics",
                    "Analytics/Empty",
                    "Cloud",
                    "Cloud/AWS",
                    "Cloud/AWS/Prod",
                ]
            );

            // duplicate_connection_folder copies subtree and connections
            let count_before = ws.connections.len();
            ws.duplicate_connection_folder("Cloud/AWS", Some("Cloud"), cx);
            assert_eq!(ws.connections.len(), count_before + 2);
            let folders_after_dup = ws.all_connection_folders();
            assert!(folders_after_dup.contains(&"Cloud/AWS (Copy)".to_string()));
            assert!(folders_after_dup.contains(&"Cloud/AWS (Copy)/Prod".to_string()));

            // delete_connection_folder removes folder and reparents contained connections to parent ("Cloud")
            ws.delete_connection_folder("Cloud/AWS", cx);
            assert_eq!(
                ws.connection_by_id(c1_id).unwrap().config.folder.as_deref(),
                Some("Cloud")
            );
            assert_eq!(
                ws.connection_by_id(c2_id).unwrap().config.folder.as_deref(),
                Some("Cloud")
            );

            // delete_saved_connection protects Demo SQLite but removes regular saved connections
            let len_before_del = ws.connections.len();
            ws.delete_saved_connection(demo_id, window, cx);
            assert_eq!(ws.connections.len(), len_before_del);
            assert!(ws.connection_by_id(demo_id).is_some());

            ws.delete_saved_connection(c1_id, window, cx);
            assert_eq!(ws.connections.len(), len_before_del - 1);
            assert!(ws.connection_by_id(c1_id).is_none());
        });

        // Bidirectional URL <-> structured fields sync
        view.update_in(cx, |ws, window, cx| {
            ws.connect_engine = ConnectFormEngine::Postgres;
            ws.connect_url_show_secret = false;

            // Structured fields -> redacted URL
            ws.connect_host_input
                .update(cx, |i, cx| i.set_value("db.internal", window, cx));
            ws.connect_port_input
                .update(cx, |i, cx| i.set_value("5433", window, cx));
            ws.connect_db_input
                .update(cx, |i, cx| i.set_value("warehouse", window, cx));
            ws.connect_user_input
                .update(cx, |i, cx| i.set_value("analyst", window, cx));
            ws.connect_password_input
                .update(cx, |i, cx| i.set_value("topsecret", window, cx));
            ws.sync_url_from_structured_fields(window, cx);
            assert_eq!(
                ws.connect_uri_input.read(cx).value().as_ref(),
                "postgres://analyst@db.internal:5433/warehouse"
            );

            // URL with embedded secret -> parses into structured fields & redacts URL on blur
            ws.connect_uri_input.update(cx, |i, cx| {
                i.set_value("postgres://admin:newpass@prod.db:5439/app", window, cx);
            });
            ws.sync_structured_fields_from_url(true, window, cx);
            assert_eq!(ws.connect_host_input.read(cx).value().as_ref(), "prod.db");
            assert_eq!(ws.connect_port_input.read(cx).value().as_ref(), "5439");
            assert_eq!(ws.connect_db_input.read(cx).value().as_ref(), "app");
            assert_eq!(ws.connect_user_input.read(cx).value().as_ref(), "admin");
            assert_eq!(
                ws.connect_password_input.read(cx).value().as_ref(),
                "newpass"
            );
            assert_eq!(
                ws.connect_uri_input.read(cx).value().as_ref(),
                "postgres://admin@prod.db:5439/app"
            );
        });
    }

    #[gpui::test]
    fn demo_sqlite_end_to_end_query_edit_commit_and_discard(cx: &mut gpui::TestAppContext) {
        // Real SQLite queries execute on the shared Tokio runtime (`runtime::spawn_db`) and wake
        // GPUI tasks from worker threads, so explicitly allow parking in GPUI's TestScheduler.
        cx.executor().allow_parking();
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);
        cx.run_until_parked();

        // 1. Load schema from built-in Demo SQLite
        view.update_in(cx, |ws, _window, cx| {
            ws.refresh_schema(cx);
        });
        wait_until(cx, &view, "refresh_schema", Duration::from_secs(20), |cx| {
            view.read_with(cx, |ws, _| !ws.is_loading_schema && !ws.schemas.is_empty())
        });

        let users_table = view.read_with(cx, |ws, _| {
            ws.schemas
                .iter()
                .flat_map(|s| s.tables.iter())
                .find(|t| t.name == "users")
                .cloned()
                .expect("Demo SQLite must contain users table")
        });

        // 2. Preview `users` table (creates editable TableViewer tab with ChangeSet)
        view.update_in(cx, |ws, window, cx| {
            ws.preview_table(&users_table, window, cx);
        });
        wait_until(cx, &view, "preview_table", Duration::from_secs(20), |cx| {
            view.read_with(cx, |ws, _| {
                !ws.active_tab().is_running && ws.active_tab().active_result().is_some()
            })
        });

        // Inspect loaded result rows and locate `role` column
        let (role_col_idx, original_row_count) = view.read_with(cx, |ws, _| {
            let tab = ws.active_tab();
            let res = tab.active_result().expect("users result loaded");
            assert!(!res.rows.is_empty(), "users table must have demo rows");
            assert!(
                tab.changeset.is_some(),
                "TableViewer must have editable ChangeSet"
            );
            let col_idx = res
                .columns
                .iter()
                .position(|c| c.name == "role")
                .expect("users table has role column");
            (col_idx, res.rows.len())
        });

        // 3. Stage a cell edit in ChangeSet for row 0, column `role`
        view.update_in(cx, |ws, window, cx| {
            ws.active_tab_mut().selected_cell = Some((0, role_col_idx));
            ws.stage_direct_typed_cell_value(
                CellValue::Text(Arc::from("principal-architect")),
                window,
                cx,
            );
            assert_eq!(ws.active_tab().pending_edits_count(), 1);
        });

        // 4. Commit pending edits to live Demo SQLite
        view.update_in(cx, |ws, window, cx| {
            ws.commit_pending_edits(window, cx);
        });
        wait_until(
            cx,
            &view,
            "commit_pending_edits",
            Duration::from_secs(20),
            |cx| {
                view.read_with(cx, |ws, _| {
                    !ws.is_committing
                        && !ws.active_tab().is_running
                        && ws.active_tab().pending_edits_count() == 0
                        && ws.active_tab().active_result().is_some_and(|r| {
                            r.rows[0][role_col_idx].display_text() == "principal-architect"
                        })
                })
            },
        );

        // 5. Re-query in a fresh SQL console tab to verify persistence in SQLite
        view.update_in(cx, |ws, window, cx| {
            ws.open_sql_in_new_tab(
                "verify.sql",
                "SELECT role FROM users WHERE role = 'principal-architect';",
                window,
                cx,
            );
            ws.run_active_tab_smart(cx);
        });
        wait_until(
            cx,
            &view,
            "verify_persisted_query",
            Duration::from_secs(20),
            |cx| {
                view.read_with(cx, |ws, _| {
                    !ws.active_tab().is_running && ws.active_tab().active_result().is_some()
                })
            },
        );
        view.read_with(cx, |ws, _| {
            let res = ws.active_tab().active_result().unwrap();
            assert_eq!(res.rows.len(), 1);
            assert_eq!(res.rows[0][0].display_text(), "principal-architect");
        });

        // 6. Switch back to TableViewer tab, stage a row delete, then discard/revert
        view.update_in(cx, |ws, window, cx| {
            let tv_idx = ws
                .tabs
                .iter()
                .position(|t| t.table_info.as_ref().is_some_and(|ti| ti.name == "users"))
                .expect("users TableViewer tab");
            ws.select_tab(tv_idx, window, cx);
            ws.active_tab_mut().selected_cell = Some((0, 0));
            ws.toggle_delete_selected_row(cx);
            assert_eq!(ws.active_tab().pending_edits_count(), 1);

            ws.discard_pending_edits(window, cx);
            assert_eq!(ws.active_tab().pending_edits_count(), 0);
            assert_eq!(
                ws.active_tab().active_result().unwrap().rows.len(),
                original_row_count
            );
        });
    }

    #[gpui::test]
    fn rename_symbol_keymap_preset_and_plugin_reload_work_end_to_end(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);

        // 1. Keymap preset switching updates workspace key context and active shortcut labels
        view.update_in(cx, |ws, _window, cx| {
            assert_eq!(
                ws.keymap_preset_enum().workspace_key_context(),
                "OpenGrip KeymapNative"
            );
            ws.set_keymap_preset("datagrip", cx);
            assert_eq!(
                ws.keymap_preset_enum().workspace_key_context(),
                "OpenGrip KeymapDataGrip"
            );
            assert_eq!(
                ws.shortcut(ShortcutId::RenameSymbol),
                shortcut_label_current(ShortcutId::RenameSymbol, KeymapPreset::DataGrip)
            );
        });

        // 2. Interactive Rename Symbol opens on caret identifier, rewrites active statement, and closes
        view.update_in(cx, |ws, window, cx| {
            ws.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(
                    "SELECT u.id, 'u' FROM users u;\nSELECT u.email FROM users u;",
                    window,
                    cx,
                );
                ed.set_cursor_position(gpui_kit::component::input::Position::new(0, 7), window, cx);
            });
            ws.open_rename_symbol_modal(window, cx);
            assert!(ws.show_rename_symbol_modal);
            assert_eq!(ws.rename_symbol_original, "u");

            ws.rename_symbol_input.update(cx, |inp, cx| {
                inp.set_value("usr", window, cx);
            });
            ws.confirm_rename_symbol(window, cx);
            assert!(!ws.show_rename_symbol_modal);
            let sql = ws.active_tab().editor_state.read(cx).value().to_string();
            assert_eq!(
                sql,
                "SELECT usr.id, 'u' FROM users usr;\nSELECT u.email FROM users u;"
            );
        });

        // 3. Reloading plugins syncs shared_plugins used by SqlLspProvider
        let plugin_dir = tempfile::tempdir().expect("plugin tempdir");
        install_sample_plugin(plugin_dir.path()).expect("install sample plugin");
        view.update_in(cx, |ws, _window, _cx| {
            ws.reload_plugins_from(plugin_dir.path());
            assert_eq!(ws.loaded_plugins.len(), 1);
            assert_eq!(ws.shared_plugins.read().unwrap().len(), 1);
        });
    }

    #[gpui::test]
    fn code_folding_multi_cursor_bracket_jump_and_live_templates_work_end_to_end(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx, store, _tmp) = setup_workspace(cx, false);

        // 1. Folding: fold_all, toggle_fold_at_cursor, unfold_all
        view.update_in(cx, |ws, window, cx| {
            ws.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(
                    "WITH cte AS (\n  SELECT id, id\n  FROM users\n)\nSELECT (id) FROM cte;",
                    window,
                    cx,
                );
            });
            ws.fold_all_sql(cx);
            let tab_id = ws.active_tab().id;
            assert!(
                ws.folded_lines_by_tab
                    .get(&tab_id)
                    .is_some_and(|s| !s.is_empty()),
                "fold_all_sql should fold detected CTE/statement blocks"
            );

            ws.unfold_all_sql(cx);
            assert!(!ws.folded_lines_by_tab.contains_key(&tab_id));

            // Toggle fold on line 0 (WITH cte AS ()
            ws.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_cursor_position(gpui_kit::component::input::Position::new(0, 0), window, cx);
            });
            ws.toggle_fold_at_cursor(cx);
            assert!(
                ws.folded_lines_by_tab
                    .get(&tab_id)
                    .is_some_and(|s| s.contains(&0))
            );
            ws.toggle_fold_at_cursor(cx);
            assert!(
                !ws.folded_lines_by_tab
                    .get(&tab_id)
                    .is_some_and(|s| s.contains(&0))
            );
        });

        // 2. Multi-cursor next occurrence selection
        view.update_in(cx, |ws, window, cx| {
            ws.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_cursor_position(
                    gpui_kit::component::input::Position::new(1, 10),
                    window,
                    cx,
                );
            });
            ws.select_next_occurrence_in_editor(window, cx);
            assert_eq!(ws.multi_cursor_needle, "id");
            assert_eq!(ws.multi_cursor_ranges.len(), 1);

            ws.select_next_occurrence_in_editor(window, cx);
            assert_eq!(ws.multi_cursor_ranges.len(), 2);

            ws.select_next_occurrence_in_editor(window, cx);
            assert_eq!(ws.multi_cursor_ranges.len(), 3);
        });

        // 3. Matching bracket jump (line 4: `SELECT (id) FROM cte;`)
        view.update_in(cx, |ws, window, cx| {
            ws.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_cursor_position(gpui_kit::component::input::Position::new(4, 7), window, cx);
            });
            ws.jump_to_matching_bracket_in_editor(window, cx);
            let jumped = ws.active_tab().editor_state.read(cx).cursor_position();
            assert_eq!(jumped.line, 4);
            assert_eq!(jumped.character, 10);
        });

        // 4. Custom Live Templates persist to store and sync into shared_live_templates
        view.update_in(cx, |ws, window, cx| {
            ws.live_tpl_trigger_input
                .update(cx, |i, cx| i.set_value("top5", window, cx));
            ws.live_tpl_desc_input
                .update(cx, |i, cx| i.set_value("Top 5 rows", window, cx));
            ws.live_tpl_body_input.update(cx, |i, cx| {
                i.set_value("SELECT * FROM  LIMIT 5;", window, cx)
            });
            ws.add_custom_live_template(window, cx);

            assert_eq!(ws.custom_live_templates.len(), 1);
            assert_eq!(ws.shared_live_templates.read().unwrap().len(), 1);
            let persisted = store
                .get_setting(super::CUSTOM_LIVE_TEMPLATES_KEY)
                .unwrap()
                .unwrap();
            assert!(persisted.contains("top5"));

            ws.remove_custom_live_template("top5", cx);
            assert!(ws.custom_live_templates.is_empty());
            assert!(ws.shared_live_templates.read().unwrap().is_empty());
        });
    }

    #[gpui::test]
    fn ai_claude_provider_inline_apply_and_contextual_actions_work(cx: &mut gpui::TestAppContext) {
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);

        // 1. Switch provider to Anthropic Claude and verify default endpoint & model
        view.update_in(cx, |ws, window, cx| {
            ws.set_ai_provider(super::AiProvider::Anthropic, window, cx);
            assert_eq!(ws.ai_provider, super::AiProvider::Anthropic);
            assert_eq!(
                ws.ai_endpoint_input.read(cx).value().as_ref(),
                super::AiProvider::Anthropic.default_endpoint()
            );
            assert_eq!(
                ws.ai_model_input.read(cx).value().as_ref(),
                super::AiProvider::Anthropic.default_model()
            );
        });

        // 2. Apply AI SQL directly to active console (preserving undo & clearing diff preview)
        view.update_in(cx, |ws, window, cx| {
            ws.ai_show_diff_preview = true;
            ws.apply_ai_sql_to_active_console(
                "SELECT id, email FROM users WHERE active = 1;".into(),
                window,
                cx,
            );
            assert!(!ws.ai_show_diff_preview);
            assert_eq!(
                ws.active_tab().editor_state.read(cx).value().as_ref(),
                "SELECT id, email FROM users WHERE active = 1;"
            );
        });

        // 3. Contextual Fix SQL Error & Explain Plan respect opt-in disabled guard
        view.update_in(cx, |ws, _window, cx| {
            ws.ai_enabled = false;
            ws.active_tab_mut().last_error = Some("syntax error near SELCT".into());
            ws.ai_fix_last_error(cx);
            assert!(ws.show_ai_sidebar);
            assert!(
                ws.ai_error
                    .as_deref()
                    .is_some_and(|e| e.contains("Enable AI Assistant"))
            );

            ws.ai_error = None;
            ws.ai_explain_active_plan_or_query(cx);
            assert!(
                ws.ai_error
                    .as_deref()
                    .is_some_and(|e| e.contains("Enable AI Assistant"))
            );
        });
    }

    #[test]
    fn password_prompt_validation_covers_all_modes() {
        use super::{
            PasswordPromptMode, PasswordPromptValidation, validate_password_prompt_inputs,
        };

        let in_band_expired = PasswordPromptMode::Expired {
            can_change_in_band: true,
            reset_hint: None,
        };
        assert_eq!(
            validate_password_prompt_inputs(&in_band_expired, "old", "", ""),
            PasswordPromptValidation::EmptyNewPassword
        );
        assert_eq!(
            validate_password_prompt_inputs(&in_band_expired, "old", "new1", "new2"),
            PasswordPromptValidation::MismatchConfirmation
        );
        assert_eq!(
            validate_password_prompt_inputs(&in_band_expired, "same", "same", "same"),
            PasswordPromptValidation::SameAsOldPassword
        );
        assert_eq!(
            validate_password_prompt_inputs(&in_band_expired, "old", "fresh_pw", "fresh_pw"),
            PasswordPromptValidation::Ok
        );

        assert_eq!(
            validate_password_prompt_inputs(&PasswordPromptMode::ChangeActive, "old", "n1", "n2"),
            PasswordPromptValidation::MismatchConfirmation
        );
        assert_eq!(
            validate_password_prompt_inputs(&PasswordPromptMode::ChangeActive, "old", "n1", "n1"),
            PasswordPromptValidation::Ok
        );

        let strict_expired = PasswordPromptMode::Expired {
            can_change_in_band: false,
            reset_hint: Some("mysql --connect-expired-password ...".into()),
        };
        assert_eq!(
            validate_password_prompt_inputs(&strict_expired, "", "", ""),
            PasswordPromptValidation::EmptyPassword
        );
        assert_eq!(
            validate_password_prompt_inputs(&strict_expired, "", "updated_pw", ""),
            PasswordPromptValidation::Ok
        );

        assert_eq!(
            validate_password_prompt_inputs(&PasswordPromptMode::OutOfDate, "", "", ""),
            PasswordPromptValidation::EmptyPassword
        );
        assert_eq!(
            validate_password_prompt_inputs(&PasswordPromptMode::OutOfDate, "", "rotated_pw", ""),
            PasswordPromptValidation::Ok
        );
    }

    #[gpui::test]
    fn password_prompt_modal_handles_expired_out_of_date_and_connect_modal_priority(
        cx: &mut gpui::TestAppContext,
    ) {
        use opengrip_core::{ConnectionTarget, DbError, OracleConnectionType, SslMode};

        let (view, cx, _store, _tmp) = setup_workspace(cx, false);
        cx.run_until_parked();

        // 1. Oracle ORA-28001 (in-band expired password) opens PasswordPrompt with old password prefilled
        let oracle_cfg = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "Oracle Prod".into(),
            folder: None,
            target: ConnectionTarget::Oracle {
                host: "ora.internal".into(),
                port: 1521,
                service: "FREEPDB1".into(),
                user: "scott".into(),
                password: "tiger_old".into(),
                tls: false,
                connection_type: OracleConnectionType::ServiceName,
                tns_admin: None,
            },
            ssh_tunnel: None,
            enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Production,
        };
        view.update_in(cx, |ws, window, cx| {
            let err = DbError::PasswordExpired {
                message: "ORA-28001: the password has expired".into(),
                can_change_in_band: true,
            };
            assert!(ws.maybe_handle_password_error(
                &err,
                oracle_cfg.clone(),
                super::PasswordRetryAction::ConnectSaved {
                    conn_id: oracle_cfg.id
                },
                Some(window),
                cx,
            ));
            assert_eq!(
                ws.active_dialog_kind(),
                Some(NativeDialogKind::PasswordPrompt)
            );
            assert_eq!(
                ws.password_prompt_old_input.read(cx).value().as_ref(),
                "tiger_old"
            );
            let (title, _, _) = ws.native_dialog_spec(NativeDialogKind::PasswordPrompt);
            assert!(title.contains("Password Expired"));

            // Submitting empty new password keeps modal open with inline validation error
            ws.submit_password_prompt(window, cx);
            assert!(ws.password_prompt.is_some());
            assert!(
                ws.password_prompt
                    .as_ref()
                    .and_then(|p| p.error.as_deref())
                    .is_some_and(|e| e.contains("New password"))
            );

            // Submitting mismatched confirmation keeps modal open with mismatch error
            ws.password_prompt_new_input
                .update(cx, |inp, cx| inp.set_value("NewPass1!", window, cx));
            ws.password_prompt_confirm_input
                .update(cx, |inp, cx| inp.set_value("Different1!", window, cx));
            ws.submit_password_prompt(window, cx);
            assert!(
                ws.password_prompt
                    .as_ref()
                    .and_then(|p| p.error.as_deref())
                    .is_some_and(|e| e.contains("do not match"))
            );

            // Closing clears state and inputs
            ws.close_native_dialog(NativeDialogKind::PasswordPrompt, Some(window), cx);
            assert!(ws.password_prompt.is_none());
            assert!(ws.password_prompt_old_input.read(cx).value().is_empty());
            assert!(ws.password_prompt_new_input.read(cx).value().is_empty());
        });

        // 2. MySQL 1862 (strict disconnect expired password) populates pure-Rust reset hint
        let mysql_cfg = ConnectionConfig {
            id: Uuid::new_v4(),
            name: "MySQL Prod".into(),
            folder: None,
            target: ConnectionTarget::MySql {
                host: "mysql.internal".into(),
                port: 3306,
                database: "app".into(),
                user: "deploy".into(),
                password: "old".into(),
                ssl_mode: SslMode::Prefer,
            },
            ssh_tunnel: None,
            enterprise_auth: opengrip_core::EnterpriseAuthConfig::default(),
            read_only: false,
            environment: EnvironmentTag::Production,
        };
        view.update_in(cx, |ws, window, cx| {
            let err = DbError::PasswordExpired {
                message: "Your password has expired".into(),
                can_change_in_band: false,
            };
            assert!(ws.maybe_handle_password_error(
                &err,
                mysql_cfg.clone(),
                super::PasswordRetryAction::ConnectAndRefresh {
                    conn_id: mysql_cfg.id
                },
                None,
                cx,
            ));
            let prompt = ws.password_prompt.as_ref().expect("prompt open");
            assert!(matches!(
                &prompt.mode,
                super::PasswordPromptMode::Expired {
                    can_change_in_band: false,
                    reset_hint: Some(h),
                } if h.contains("mysql --connect-expired-password")
            ));
            ws.apply_pending_password_prompt_init(window, cx);
            assert!(
                ws.password_prompt
                    .as_ref()
                    .unwrap()
                    .pending_input_init
                    .is_none()
            );
            ws.close_native_dialog(NativeDialogKind::PasswordPrompt, Some(window), cx);
        });

        // 3. Postgres 28P01 (AuthenticationFailed) triggered over Connect modal takes precedence,
        // and cancelling returns cleanly to Connect modal.
        let pg_cfg = ConnectionConfig::postgres("PG Dev", "localhost", 5432, "app", "alice", "bad");
        view.update_in(cx, |ws, window, cx| {
            ws.show_connect_modal = true;
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::Connect));

            let err = DbError::AuthenticationFailed(
                "password authentication failed for user \"alice\"".into(),
            );
            assert!(ws.maybe_handle_password_error(
                &err,
                pg_cfg.clone(),
                super::PasswordRetryAction::TestConnectModal,
                Some(window),
                cx,
            ));
            assert_eq!(
                ws.active_dialog_kind(),
                Some(NativeDialogKind::PasswordPrompt)
            );
            assert_eq!(
                ws.password_prompt.as_ref().map(|p| &p.mode),
                Some(&super::PasswordPromptMode::OutOfDate)
            );

            // Cancel returns to the open Connect modal
            ws.close_native_dialog(NativeDialogKind::PasswordPrompt, Some(window), cx);
            assert_eq!(ws.active_dialog_kind(), Some(NativeDialogKind::Connect));
            ws.close_all_modals();
            assert_eq!(ws.active_dialog_kind(), None);

            // Non-auth errors (ConnectionFailed) do NOT trigger the password prompt
            assert!(!ws.maybe_handle_password_error(
                &DbError::ConnectionFailed("connection refused".into()),
                pg_cfg.clone(),
                super::PasswordRetryAction::ConnectSaved { conn_id: pg_cfg.id },
                Some(window),
                cx,
            ));
            assert!(ws.password_prompt.is_none());
        });
    }

    #[gpui::test]
    fn folder_rename_multi_select_palette_tabs_and_custom_shortcuts_work(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::{
            PaletteTab, ShortcutId, compute_connection_range_selection,
            connections::{rename_folder_path, rewrite_folder_path_on_rename},
        };

        // 1. Pure folder rename validation & descendant rewriting
        let existing = vec![
            "Prod".to_string(),
            "Prod/EU".to_string(),
            "Staging".to_string(),
        ];
        assert_eq!(
            rename_folder_path("Prod", "Production", &existing).unwrap(),
            "Production"
        );
        assert_eq!(
            rename_folder_path("Prod/EU", "EMEA", &existing).unwrap(),
            "Prod/EMEA"
        );
        assert!(rename_folder_path("Prod", "Staging", &existing).is_err());
        assert!(rename_folder_path("Prod", "Bad/Name", &existing).is_err());
        assert_eq!(
            rewrite_folder_path_on_rename("Prod/EU/Primary", "Prod", "Production"),
            Some("Production/EU/Primary".to_string())
        );

        // 2. Finder-style range selection helper (forward, backward, missing anchor)
        let id1 = Uuid::new_v4();
        let id2 = Uuid::new_v4();
        let id3 = Uuid::new_v4();
        let id4 = Uuid::new_v4();
        let visible = vec![id1, id2, id3, id4];
        assert_eq!(
            compute_connection_range_selection(&visible, Some(id1), id3),
            vec![id1, id2, id3]
        );
        assert_eq!(
            compute_connection_range_selection(&visible, Some(id4), id2),
            vec![id2, id3, id4]
        );
        assert_eq!(
            compute_connection_range_selection(&visible, None, id2),
            vec![id2]
        );

        // 3. End-to-end headless GPUI workspace verification
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);
        cx.run_until_parked();

        // Add 3 saved connections (2 in Prod/EU, 1 in Root)
        let mut c1 = ConnectionConfig::postgres(
            "Extremely Long Production Database Name That Wraps Across Multiple Lines In The Delete Confirmation Dialog Without Clipping Buttons",
            "db1.internal",
            5432,
            "app",
            "alice",
            "pw",
        );
        c1.folder = Some("Prod/EU".into());
        let c1_id = c1.id;
        let mut c2 =
            ConnectionConfig::postgres("Prod Replica", "db2.internal", 5432, "app", "alice", "pw");
        c2.folder = Some("Prod/EU".into());
        let c2_id = c2.id;
        let c3 = ConnectionConfig::postgres("Analytics", "db3.internal", 5432, "bi", "bob", "pw");
        let c3_id = c3.id;

        view.update_in(cx, |ws, window, cx| {
            ws.connection_folders.push("Prod".into());
            ws.connection_folders.push("Prod/EU".into());
            ws.connection_folders.push("Archive".into());
            for cfg in [c1, c2, c3] {
                let _ = ws.store.save_connection(&cfg);
                ws.connections.push(super::ConnectionEntry {
                    config: cfg,
                    driver: None,
                    is_demo: false,
                    auto_commit: true,
                    in_transaction: false,
                    uncommitted_changes: 0,
                    cached_databases: Vec::new(),
                    cached_active_database: None,
                    schema_cache: std::cell::OnceCell::new(),
                    cached_active_schema: None,
                });
            }

            // Rename folder "Prod" -> "Production" and verify nested folder + connections migrate
            ws.open_rename_folder_modal("Prod".into(), window, cx);
            assert_eq!(
                ws.active_dialog_kind(),
                Some(NativeDialogKind::RenameFolder)
            );
            ws.new_folder_name_input
                .update(cx, |inp, cx| inp.set_value("Production", window, cx));
            ws.submit_rename_folder_modal(cx);
            assert_eq!(ws.active_dialog_kind(), None);
            assert!(ws.connection_folders.contains(&"Production".to_string()));
            assert!(ws.connection_folders.contains(&"Production/EU".to_string()));
            assert_eq!(
                ws.connection_by_id(c1_id).unwrap().config.folder.as_deref(),
                Some("Production/EU")
            );
            assert_eq!(
                ws.connection_by_id(c2_id).unwrap().config.folder.as_deref(),
                Some("Production/EU")
            );

            // Multi-select move of c1 + c3 into "Archive"
            ws.move_connections_to_folder(&[c1_id, c3_id], Some("Archive".into()), cx);
            assert_eq!(
                ws.connection_by_id(c1_id).unwrap().config.folder.as_deref(),
                Some("Archive")
            );
            assert_eq!(
                ws.connection_by_id(c3_id).unwrap().config.folder.as_deref(),
                Some("Archive")
            );

            // Delete connection confirm dialog spec supports single long name AND bulk selection
            ws.confirm_delete_connections = vec![c1_id];
            let (title1, size1, resizable1) =
                ws.native_dialog_spec(NativeDialogKind::DeleteConnectionConfirm);
            assert_eq!(title1, "Delete Connection?");
            assert!(resizable1);
            assert!(f32::from(size1.height) >= 265.0);

            ws.confirm_delete_connections = vec![c1_id, c3_id];
            let (title2, size2, resizable2) =
                ws.native_dialog_spec(NativeDialogKind::DeleteConnectionConfirm);
            assert_eq!(title2, "Delete 2 Connections?");
            assert!(resizable2);
            assert!(f32::from(size2.height) >= 320.0);
            ws.confirm_delete_connections.clear();

            // Bulk delete removes c1 and c3 while keeping c2 and demo
            ws.delete_saved_connections(&[c1_id, c3_id], window, cx);
            assert!(ws.connection_by_id(c1_id).is_none());
            assert!(ws.connection_by_id(c3_id).is_none());
            assert!(ws.connection_by_id(c2_id).is_some());

            // Command Palette direct tab shortcuts & tab switching
            ws.toggle_palette_tab(PaletteTab::Connections, window, cx);
            assert!(ws.show_palette);
            assert_eq!(ws.palette_tab, PaletteTab::Connections);
            assert!(ws.palette_items.iter().all(|i| i.category == "CONN"));

            ws.toggle_palette_tab(PaletteTab::Actions, window, cx);
            assert!(ws.show_palette);
            assert_eq!(ws.palette_tab, PaletteTab::Actions);
            assert!(ws.palette_items.len() > 35);

            // Pressing the same tab shortcut closes the palette
            ws.toggle_palette_tab(PaletteTab::Actions, window, cx);
            assert!(!ws.show_palette);

            // Custom shortcut override persists, updates labels & palette, and resets cleanly
            ws.set_custom_shortcut(ShortcutId::OpenErDiagram, "cmd-shift-e".into(), cx);
            assert_eq!(
                ws.custom_keybindings
                    .get(ShortcutId::OpenErDiagram.id())
                    .map(String::as_str),
                Some("shift-cmd-e")
            );
            let stored = ws
                .store
                .get_setting(super::CUSTOM_KEYBINDINGS_KEY)
                .unwrap()
                .unwrap();
            assert!(stored.contains("open_er_diagram"));

            ws.reset_custom_shortcut(ShortcutId::OpenErDiagram, cx);
            assert!(
                !ws.custom_keybindings
                    .contains_key(ShortcutId::OpenErDiagram.id())
            );
        });
    }

    #[gpui::test]
    fn url_autocomplete_switches_engine_populates_name_and_avoids_echo(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);
        view.update_in(cx, |ws, window, cx| {
            ws.open_new_connection_modal(window, cx);
            assert_eq!(ws.connect_engine, ConnectFormEngine::Postgres);
            assert_eq!(
                ws.connect_name_input.read(cx).value().as_ref(),
                "Local Postgres"
            );

            // Paste a JDBC MySQL URL while on Postgres -> auto-switches engine & populates fields + default name
            ws.connect_uri_input.update(cx, |i, cx| {
                i.set_value(
                    "jdbc:mysql://app:s3cret@mysql.corp:3307/orders?sslmode=require",
                    window,
                    cx,
                );
            });
            ws.sync_structured_fields_from_url(false, window, cx);
            assert_eq!(ws.connect_engine, ConnectFormEngine::MySql);
            assert_eq!(
                ws.connect_host_input.read(cx).value().as_ref(),
                "mysql.corp"
            );
            assert_eq!(ws.connect_port_input.read(cx).value().as_ref(), "3307");
            assert_eq!(ws.connect_db_input.read(cx).value().as_ref(), "orders");
            assert_eq!(ws.connect_user_input.read(cx).value().as_ref(), "app");
            assert_eq!(
                ws.connect_password_input.read(cx).value().as_ref(),
                "s3cret"
            );
            assert_eq!(ws.connect_ssl, super::SslMode::Require);
            assert_eq!(
                ws.connect_name_input.read(cx).value().as_ref(),
                "mysql.corp / orders"
            );
            // Mid-typing (redact_url = false) must NOT yank/rewrite the URL text
            assert_eq!(
                ws.connect_uri_input.read(cx).value().as_ref(),
                "jdbc:mysql://app:s3cret@mysql.corp:3307/orders?sslmode=require"
            );

            // Simulated async echo from structured field Change events must be ignored
            ws.sync_url_from_structured_fields(window, cx);
            assert_eq!(
                ws.connect_uri_input.read(cx).value().as_ref(),
                "jdbc:mysql://app:s3cret@mysql.corp:3307/orders?sslmode=require"
            );

            // Blur redacts the secret in the URL input
            ws.sync_structured_fields_from_url(true, window, cx);
            assert_eq!(
                ws.connect_uri_input.read(cx).value().as_ref(),
                "mysql://app@mysql.corp:3307/orders"
            );
        });
    }

    #[gpui::test]
    fn save_connection_without_connecting_creates_and_edits_without_driver(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx, store, _tmp) = setup_workspace(cx, false);
        view.update_in(cx, |ws, window, cx| {
            // Create new connection without connecting
            ws.open_new_connection_modal(window, cx);
            ws.connect_name_input
                .update(cx, |i, cx| i.set_value("Saved Only PG", window, cx));
            ws.connect_uri_input.update(cx, |i, cx| {
                i.set_value("postgres://alice:pw@127.0.0.1:5499/devdb", window, cx);
            });
            ws.save_connection_without_connecting(cx);
            assert!(!ws.show_connect_modal);

            let created = ws
                .connections
                .iter()
                .find(|c| c.config.name == "Saved Only PG")
                .expect("created connection present");
            let created_id = created.config.id;
            assert!(created.driver.is_none());

            // Edit saved connection without connecting
            ws.open_edit_connection_modal(created_id, window, cx);
            ws.connect_name_input
                .update(cx, |i, cx| i.set_value("Renamed PG", window, cx));
            ws.save_connection_without_connecting(cx);
            assert!(!ws.show_connect_modal);

            let updated = ws
                .connection_by_id(created_id)
                .expect("edited connection present");
            assert_eq!(updated.config.name, "Renamed PG");
            assert!(updated.driver.is_none());
        });

        let persisted = store.list_connections().unwrap();
        assert!(persisted.iter().any(|c| c.name == "Renamed PG"));
    }

    #[gpui::test]
    fn scratch_tabs_auto_detect_switch_format_and_persist(cx: &mut gpui::TestAppContext) {
        let (view, cx, _store, _tmp) = setup_workspace(cx, false);
        view.update_in(cx, |ws, window, cx| {
            ws.open_new_scratch_picker(window, cx);
            assert!(ws.show_scratch_picker);
            assert!(ws.has_open_modal());

            // Pick Auto-detect
            ws.create_scratch_tab(super::ScratchLanguageChoice::AutoDetect, window, cx);
            assert!(!ws.show_scratch_picker);
            let tab_id = ws.active_tab().id;
            assert_eq!(ws.active_tab().kind, super::TabKind::Scratch);
            assert!(ws.active_tab().scratch_auto_detect);
            assert_eq!(
                ws.active_tab().scratch_language,
                super::ScratchLanguage::PlainText
            );

            // Paste JSON -> auto-detects JSON & renames file extension to .json
            ws.active_tab().editor_state.update(cx, |ed, cx| {
                ed.set_value(r#"{"a":1,"b":2}"#, window, cx);
            });
            ws.handle_tab_editor_change(tab_id, cx);
            ws.flush_tab_editor_change(tab_id, cx);
            assert_eq!(
                ws.active_tab().scratch_language,
                super::ScratchLanguage::Json
            );
            assert!(ws.active_tab().title.ends_with(".json"));
            assert!(ws.active_tab().file_path.as_ref().unwrap().exists());

            // Format JSON via format_active_sql
            ws.format_active_sql(window, cx);
            let formatted = ws.active_tab().editor_state.read(cx).value().to_string();
            assert!(formatted.contains("\n  \"a\": 1"));

            // Switch explicitly to SQL -> disables auto_detect & attaches SQL LSP
            ws.set_active_scratch_language(
                super::ScratchLanguageChoice::Fixed(super::ScratchLanguage::Sql),
                cx,
            );
            assert!(!ws.active_tab().scratch_auto_detect);
            assert_eq!(
                ws.active_tab().scratch_language,
                super::ScratchLanguage::Sql
            );
            assert!(ws.active_tab().title.ends_with(".sql"));
            assert!(
                ws.active_tab()
                    .editor_state
                    .read(cx)
                    .lsp()
                    .completion_provider
                    .is_some()
            );

            // Close scratch tab cleanly even with 1 console tab remaining
            let scratch_idx = ws.tab_idx_by_id(tab_id).unwrap();
            ws.close_tab(scratch_idx, cx);
            assert!(ws.tab_idx_by_id(tab_id).is_none());
        });
    }
}
