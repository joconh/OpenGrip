use crate::workspace::{
    CancelQuery, CloseTab, CopyConnection, CopyGridSelection, DismissOverlay, DuplicateConnection,
    EditSelectedCell, ExpandSelectStar, ExplainQuery, ExplorerDown, ExplorerEnter, ExplorerLeft,
    ExplorerRight, ExplorerUp, ExportCsv, ExportJsonl, ExportMarkdown, ExportSql, ExtractCte,
    FoldAll, FormatSql, GoToDefinition, GridCloneRow, GridMoveDown, GridMoveEnd, GridMoveHome,
    GridMoveLeft, GridMovePageDown, GridMovePageUp, GridMoveRight, GridMoveUp, GridPaste, GridRedo,
    GridSetNull, GridTabNext, GridTabPrev, GridUndo, HideApp, HideOtherApps, ImportCsv,
    InspectTableDdl, JumpToForeignKey, JumpToMatchingBracket, MinimizeWindow, NewScratchFile,
    NewTab, NextTab, OpenAiAssistant, OpenColumnPicker, OpenDataCompare, OpenDbSearch,
    OpenDiffPreview, OpenDumpRestore, OpenErDiagram, OpenExportDialog, OpenFindReplace,
    OpenImportWizard, OpenInsertRow, OpenPaletteActions, OpenPaletteConnections,
    OpenPaletteObjects, OpenReplace, OpenSchemaDiff, OpenSessionMonitor, OpenSettings,
    OpenTableDesigner, OpenTransfer, PaletteConfirm, PaletteDown, PaletteNextTab, PalettePrevTab,
    PaletteUp, PasteConnection, PrevTab, QualifyColumns, QuickFix, Quit, ReconnectActive,
    RefreshSchema, RenameFolder, RenameSymbol, ReopenClosedTab, RunQuery, RunScript, SaveScript,
    SelectAllGrid, SelectNextOccurrence, ShowHistory, ToggleChartView, ToggleConnect, ToggleFold,
    ToggleFullScreen, ToggleInspector, TogglePalette, TogglePinTab, ToggleResultsLayout,
    ToggleResultsPane, ToggleSidebar, ToggleSplitEditor, ToggleTheme, ToggleTranspose, UnfoldAll,
};
use gpui_kit::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, KeyDownEvent};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Snapshot of `gpui_kit::init(cx)` baseline keybindings, stored globally so custom
/// user keybindings can be cleanly re-applied at runtime without losing input/editor bindings.
pub struct BaselineKeybindings(pub Vec<KeyBinding>);

impl Global for BaselineKeybindings {}

/// User-customized keybindings persisted as `ShortcutId::id() -> GPUI keystroke string`
/// (an empty string `""` means explicitly unbound).
pub type CustomKeybindings = BTreeMap<String, String>;

/// Target desktop platform used to select native modifier keys (`cmd` vs `ctrl`)
/// and human-readable shortcut glyphs (`⌘` vs `Ctrl+`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Other,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }
}

/// User-selectable keymap preset persisted in workspace settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeymapPreset {
    #[default]
    Native,
    DataGrip,
}

impl KeymapPreset {
    pub fn from_id(id: &str) -> Self {
        if id.eq_ignore_ascii_case("datagrip") {
            Self::DataGrip
        } else {
            Self::Native
        }
    }

    #[cfg(test)]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Native => "macos",
            Self::DataGrip => "datagrip",
        }
    }

    pub const fn label(self, platform: Platform) -> &'static str {
        match (self, platform) {
            (Self::Native, Platform::MacOs) => "macOS Native",
            (Self::Native, Platform::Other) => "System Native",
            (Self::DataGrip, _) => "DataGrip",
        }
    }

    /// Root GPUI key-context string applied on `OpenGripWorkspace`.
    pub const fn workspace_key_context(self) -> &'static str {
        match self {
            Self::Native => "OpenGrip KeymapNative",
            Self::DataGrip => "OpenGrip KeymapDataGrip",
        }
    }
}

/// Logical shortcut identifiers rendered in tooltips, menus, Command Palette, and Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutId {
    // Query & Execution
    RunQuery,
    RunScript,
    ExplainQuery,
    CancelQuery,
    ShowHistory,
    // Command Palette (All & Direct Tabs)
    TogglePalette,
    OpenPaletteActions,
    OpenPaletteConnections,
    OpenPaletteObjects,
    // Navigation & Workspace
    ToggleSidebar,
    OpenDbSearch,
    OpenSettings,
    ToggleConnect,
    ReconnectActive,
    NewScratchFile,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    ReopenClosedTab,
    TogglePinTab,
    ToggleResultsPane,
    ToggleSplitEditor,
    SaveScript,
    RefreshSchema,
    // Editor & Refactoring
    FormatSql,
    ExpandSelectStar,
    QualifyColumns,
    ExtractCte,
    RenameSymbol,
    SelectNextOccurrence,
    JumpToMatchingBracket,
    FoldAll,
    UnfoldAll,
    ToggleFold,
    GoToDefinition,
    OpenFindReplace,
    OpenReplace,
    QuickFix,
    // Results & Data Editing
    JumpToForeignKey,
    OpenColumnPicker,
    ToggleResultsLayout,
    ToggleTranspose,
    ToggleChartView,
    ToggleInspector,
    OpenDiffPreview,
    OpenInsertRow,
    // Tools & Schema
    OpenErDiagram,
    OpenSchemaDiff,
    OpenDataCompare,
    OpenTableDesigner,
    InspectTableDdl,
    OpenDumpRestore,
    OpenImportWizard,
    OpenSessionMonitor,
    OpenAiAssistant,
    // Export, Import & Transfer
    OpenExportDialog,
    ExportCsv,
    ExportJsonl,
    ExportSql,
    ExportMarkdown,
    ImportCsv,
    OpenTransferConnections,
    // Explorer
    RenameFolder,
    Duplicate,
    // Appearance & Window
    ToggleTheme,
    ToggleFullScreen,
    // Standard OS Edit shortcuts (display/reference)
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl ShortcutId {
    /// Every customizable shortcut exposed in Settings → Keymap & Shortcuts.
    pub const EDITABLE_ALL: &'static [ShortcutId] = &[
        // Query
        Self::RunQuery,
        Self::RunScript,
        Self::ExplainQuery,
        Self::CancelQuery,
        Self::ShowHistory,
        // Palette
        Self::TogglePalette,
        Self::OpenPaletteActions,
        Self::OpenPaletteConnections,
        Self::OpenPaletteObjects,
        // Navigation & Workspace
        Self::ToggleSidebar,
        Self::OpenDbSearch,
        Self::OpenSettings,
        Self::ToggleConnect,
        Self::ReconnectActive,
        Self::RefreshSchema,
        Self::NewScratchFile,
        Self::NewTab,
        Self::CloseTab,
        Self::NextTab,
        Self::PrevTab,
        Self::ReopenClosedTab,
        Self::TogglePinTab,
        Self::ToggleResultsPane,
        Self::ToggleSplitEditor,
        Self::SaveScript,
        // Editor & Refactor
        Self::FormatSql,
        Self::RenameSymbol,
        Self::ExpandSelectStar,
        Self::QualifyColumns,
        Self::ExtractCte,
        Self::SelectNextOccurrence,
        Self::JumpToMatchingBracket,
        Self::FoldAll,
        Self::UnfoldAll,
        Self::ToggleFold,
        Self::GoToDefinition,
        Self::OpenFindReplace,
        Self::OpenReplace,
        Self::QuickFix,
        // Results & Data
        Self::JumpToForeignKey,
        Self::OpenColumnPicker,
        Self::ToggleResultsLayout,
        Self::ToggleTranspose,
        Self::ToggleChartView,
        Self::ToggleInspector,
        Self::OpenDiffPreview,
        Self::OpenInsertRow,
        // Tools & Schema
        Self::OpenErDiagram,
        Self::OpenSchemaDiff,
        Self::OpenDataCompare,
        Self::OpenTableDesigner,
        Self::InspectTableDdl,
        Self::OpenDumpRestore,
        Self::OpenImportWizard,
        Self::OpenSessionMonitor,
        Self::OpenAiAssistant,
        // Export & Import
        Self::OpenExportDialog,
        Self::ExportCsv,
        Self::ExportJsonl,
        Self::ExportSql,
        Self::ExportMarkdown,
        Self::ImportCsv,
        Self::OpenTransferConnections,
        // Explorer
        Self::RenameFolder,
        Self::Duplicate,
        // Appearance & Window
        Self::ToggleTheme,
        Self::ToggleFullScreen,
    ];

    /// Stable persistence identifier used as key in `"custom_keybindings"`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::RunQuery => "run_query",
            Self::RunScript => "run_script",
            Self::ExplainQuery => "explain_query",
            Self::CancelQuery => "cancel_query",
            Self::ShowHistory => "show_history",
            Self::TogglePalette => "toggle_palette",
            Self::OpenPaletteActions => "open_palette_actions",
            Self::OpenPaletteConnections => "open_palette_connections",
            Self::OpenPaletteObjects => "open_palette_objects",
            Self::ToggleSidebar => "toggle_sidebar",
            Self::OpenDbSearch => "open_db_search",
            Self::OpenSettings => "open_settings",
            Self::ToggleConnect => "toggle_connect",
            Self::ReconnectActive => "reconnect_active",
            Self::NewScratchFile => "new_scratch_file",
            Self::NewTab => "new_tab",
            Self::CloseTab => "close_tab",
            Self::NextTab => "next_tab",
            Self::PrevTab => "prev_tab",
            Self::ReopenClosedTab => "reopen_closed_tab",
            Self::TogglePinTab => "toggle_pin_tab",
            Self::ToggleResultsPane => "toggle_results_pane",
            Self::ToggleSplitEditor => "toggle_split_editor",
            Self::SaveScript => "save_script",
            Self::RefreshSchema => "refresh_schema",
            Self::FormatSql => "format_sql",
            Self::ExpandSelectStar => "expand_select_star",
            Self::QualifyColumns => "qualify_columns",
            Self::ExtractCte => "extract_cte",
            Self::RenameSymbol => "rename_symbol",
            Self::SelectNextOccurrence => "select_next_occurrence",
            Self::JumpToMatchingBracket => "jump_to_matching_bracket",
            Self::FoldAll => "fold_all",
            Self::UnfoldAll => "unfold_all",
            Self::ToggleFold => "toggle_fold",
            Self::GoToDefinition => "go_to_definition",
            Self::OpenFindReplace => "open_find_replace",
            Self::OpenReplace => "open_replace",
            Self::QuickFix => "quick_fix",
            Self::JumpToForeignKey => "jump_to_foreign_key",
            Self::OpenColumnPicker => "open_column_picker",
            Self::ToggleResultsLayout => "toggle_results_layout",
            Self::ToggleTranspose => "toggle_transpose",
            Self::ToggleChartView => "toggle_chart_view",
            Self::ToggleInspector => "toggle_inspector",
            Self::OpenDiffPreview => "open_diff_preview",
            Self::OpenInsertRow => "open_insert_row",
            Self::OpenErDiagram => "open_er_diagram",
            Self::OpenSchemaDiff => "open_schema_diff",
            Self::OpenDataCompare => "open_data_compare",
            Self::OpenTableDesigner => "open_table_designer",
            Self::InspectTableDdl => "inspect_table_ddl",
            Self::OpenDumpRestore => "open_dump_restore",
            Self::OpenImportWizard => "open_import_wizard",
            Self::OpenSessionMonitor => "open_session_monitor",
            Self::OpenAiAssistant => "open_ai_assistant",
            Self::OpenExportDialog => "open_export_dialog",
            Self::ExportCsv => "export_csv",
            Self::ExportJsonl => "export_jsonl",
            Self::ExportSql => "export_sql",
            Self::ExportMarkdown => "export_markdown",
            Self::ImportCsv => "import_csv",
            Self::OpenTransferConnections => "open_transfer_connections",
            Self::RenameFolder => "rename_folder",
            Self::Duplicate => "duplicate_connection",
            Self::ToggleTheme => "toggle_theme",
            Self::ToggleFullScreen => "toggle_full_screen",
            Self::Cut => "cut",
            Self::Copy => "copy",
            Self::Paste => "paste",
            Self::SelectAll => "select_all",
        }
    }

    pub const fn category(self) -> &'static str {
        match self {
            Self::RunQuery
            | Self::RunScript
            | Self::ExplainQuery
            | Self::CancelQuery
            | Self::ShowHistory => "Query",
            Self::TogglePalette
            | Self::OpenPaletteActions
            | Self::OpenPaletteConnections
            | Self::OpenPaletteObjects => "Palette",
            Self::ToggleSidebar
            | Self::OpenDbSearch
            | Self::OpenSettings
            | Self::ToggleConnect
            | Self::ReconnectActive
            | Self::NewScratchFile
            | Self::NewTab
            | Self::CloseTab
            | Self::NextTab
            | Self::PrevTab
            | Self::ReopenClosedTab
            | Self::TogglePinTab
            | Self::ToggleResultsPane
            | Self::ToggleSplitEditor
            | Self::SaveScript
            | Self::RefreshSchema => "Workspace",
            Self::FormatSql
            | Self::ExpandSelectStar
            | Self::QualifyColumns
            | Self::ExtractCte
            | Self::RenameSymbol => "Refactor",
            Self::SelectNextOccurrence
            | Self::JumpToMatchingBracket
            | Self::FoldAll
            | Self::UnfoldAll
            | Self::ToggleFold
            | Self::GoToDefinition
            | Self::OpenFindReplace
            | Self::OpenReplace
            | Self::QuickFix => "Editor",
            Self::JumpToForeignKey
            | Self::OpenColumnPicker
            | Self::ToggleResultsLayout
            | Self::ToggleTranspose
            | Self::ToggleChartView
            | Self::ToggleInspector
            | Self::OpenDiffPreview
            | Self::OpenInsertRow => "Results",
            Self::OpenErDiagram
            | Self::OpenSchemaDiff
            | Self::OpenDataCompare
            | Self::OpenTableDesigner
            | Self::InspectTableDdl
            | Self::OpenDumpRestore
            | Self::OpenImportWizard
            | Self::OpenSessionMonitor
            | Self::OpenAiAssistant => "Tools",
            Self::OpenExportDialog
            | Self::ExportCsv
            | Self::ExportJsonl
            | Self::ExportSql
            | Self::ExportMarkdown
            | Self::ImportCsv
            | Self::OpenTransferConnections => "Export",
            Self::RenameFolder | Self::Duplicate => "Explorer",
            Self::ToggleTheme | Self::ToggleFullScreen => "Window",
            Self::Cut | Self::Copy | Self::Paste | Self::SelectAll => "Edit",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::RunQuery => "Run statement at caret / selection",
            Self::RunScript => "Run full SQL script",
            Self::ExplainQuery => "Explain active query plan",
            Self::CancelQuery => "Cancel running query",
            Self::ShowHistory => "Open Query History",
            Self::TogglePalette => "Command Palette (All)",
            Self::OpenPaletteActions => "Command Palette — Actions tab",
            Self::OpenPaletteConnections => "Command Palette — Connections tab",
            Self::OpenPaletteObjects => "Command Palette — Objects tab",
            Self::ToggleSidebar => "Toggle Database Explorer sidebar",
            Self::OpenDbSearch => "Find in Database objects",
            Self::OpenSettings => "Open Settings",
            Self::ToggleConnect => "New Database Connection",
            Self::ReconnectActive => "Reconnect active database",
            Self::NewScratchFile => "New Scratch File",
            Self::NewTab => "New SQL console tab",
            Self::CloseTab => "Close active tab",
            Self::NextTab => "Switch to next tab",
            Self::PrevTab => "Switch to previous tab",
            Self::ReopenClosedTab => "Reopen last closed tab",
            Self::TogglePinTab => "Pin / unpin active tab",
            Self::ToggleResultsPane => "Toggle Results pane visibility",
            Self::ToggleSplitEditor => "Toggle split editor pane",
            Self::SaveScript => "Save SQL script",
            Self::RefreshSchema => "Refresh database schema",
            Self::FormatSql => "Format SQL statement",
            Self::ExpandSelectStar => "Expand SELECT * to explicit columns",
            Self::QualifyColumns => "Qualify columns with table alias",
            Self::ExtractCte => "Extract subquery into CTE",
            Self::RenameSymbol => "Rename SQL symbol / alias at caret",
            Self::SelectNextOccurrence => "Add next occurrence cursor (multi-cursor)",
            Self::JumpToMatchingBracket => "Jump to matching bracket or quote",
            Self::FoldAll => "Fold all SQL regions",
            Self::UnfoldAll => "Unfold all SQL regions",
            Self::ToggleFold => "Toggle fold at caret",
            Self::GoToDefinition => "Go to Definition at caret",
            Self::OpenFindReplace => "Find in Editor / Results",
            Self::OpenReplace => "Find and Replace in Editor",
            Self::QuickFix => "Quick Fixes / Intentions at caret",
            Self::JumpToForeignKey => "Jump to Foreign Key row in Results grid",
            Self::OpenColumnPicker => "Show / Hide Results Columns picker",
            Self::ToggleResultsLayout => "Toggle Results pane position (Bottom / Right)",
            Self::ToggleTranspose => "Toggle Transpose Results grid",
            Self::ToggleChartView => "Toggle GPU Charts view",
            Self::ToggleInspector => "Toggle Cell Inspector drawer",
            Self::OpenDiffPreview => "Review SQL Diff & Commit Edits",
            Self::OpenInsertRow => "Insert new row into active table",
            Self::OpenErDiagram => "Open Interactive ER Diagram",
            Self::OpenSchemaDiff => "Compare Schemas & Migration SQL",
            Self::OpenDataCompare => "Data Compare (Row-Level Diff)",
            Self::OpenTableDesigner => "Visual Table Designer",
            Self::InspectTableDdl => "Inspect active table DDL",
            Self::OpenDumpRestore => "Database Dump & SQL Restore",
            Self::OpenImportWizard => "Multi-Format Data Import Wizard",
            Self::OpenSessionMonitor => "Live Server Session & Lock Monitor",
            Self::OpenAiAssistant => "AI SQL Assistant",
            Self::OpenExportDialog => "Download / Export Results dialog",
            Self::ExportCsv => "Export results to CSV file",
            Self::ExportJsonl => "Export results to JSONL file",
            Self::ExportSql => "Export results to SQL INSERT file",
            Self::ExportMarkdown => "Export results to Markdown file",
            Self::ImportCsv => "Import CSV into active table",
            Self::OpenTransferConnections => "Import / Export Connections",
            Self::RenameFolder => "Rename selected Explorer folder",
            Self::Duplicate => "Duplicate selected Explorer connection",
            Self::ToggleTheme => "Cycle UI theme preset",
            Self::ToggleFullScreen => "Toggle Full Screen",
            Self::Cut => "Cut",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::SelectAll => "Select All",
        }
    }

    /// GPUI key context scope for this binding (`None` = global workspace).
    pub const fn key_context(self) -> Option<&'static str> {
        match self {
            Self::JumpToForeignKey => Some("ResultsGrid"),
            Self::RenameFolder | Self::Duplicate => Some("DatabaseExplorer"),
            _ => None,
        }
    }
}

/// Default GPUI keystroke string for a given shortcut, preset, and platform.
pub const fn default_keystroke(
    id: ShortcutId,
    preset: KeymapPreset,
    platform: Platform,
) -> &'static str {
    use KeymapPreset::*;
    use Platform::*;
    use ShortcutId::*;

    match (id, preset, platform) {
        (RunQuery, _, MacOs) => "cmd-enter",
        (RunQuery, _, Other) => "ctrl-enter",

        (RunScript, _, MacOs) => "cmd-shift-enter",
        (RunScript, _, Other) => "ctrl-shift-enter",

        (ExplainQuery, _, MacOs) => "cmd-e",
        (ExplainQuery, _, Other) => "ctrl-e",

        (CancelQuery, Native, MacOs) => "cmd-.",
        (CancelQuery, Native, Other) => "ctrl-.",
        (CancelQuery, DataGrip, MacOs) => "cmd-f2",
        (CancelQuery, DataGrip, Other) => "ctrl-f2",

        (ShowHistory, _, MacOs) => "ctrl-alt-h",
        (ShowHistory, _, Other) => "alt-shift-h",

        (TogglePalette, Native, MacOs) => "cmd-k",
        (TogglePalette, Native, Other) => "ctrl-k",
        (TogglePalette, DataGrip, MacOs) => "cmd-shift-a",
        (TogglePalette, DataGrip, Other) => "ctrl-shift-a",

        (OpenPaletteActions, _, MacOs) => "cmd-shift-p",
        (OpenPaletteActions, _, Other) => "ctrl-shift-p",

        (OpenPaletteConnections, _, MacOs) => "cmd-shift-o",
        (OpenPaletteConnections, _, Other) => "ctrl-shift-o",

        (OpenPaletteObjects, _, MacOs) => "cmd-p",
        (OpenPaletteObjects, _, Other) => "ctrl-p",

        (ToggleSidebar, Native, MacOs) => "cmd-b",
        (ToggleSidebar, Native, Other) => "ctrl-b",
        (ToggleSidebar, DataGrip, MacOs) => "cmd-1",
        (ToggleSidebar, DataGrip, Other) => "alt-1",

        (OpenDbSearch, Native, MacOs) => "cmd-shift-f",
        (OpenDbSearch, Native, Other) => "ctrl-shift-f",
        (OpenDbSearch, DataGrip, MacOs) => "cmd-o",
        (OpenDbSearch, DataGrip, Other) => "ctrl-n",

        (OpenSettings, _, MacOs) => "cmd-,",
        (OpenSettings, Native, Other) => "ctrl-,",
        (OpenSettings, DataGrip, Other) => "ctrl-alt-s",

        (ToggleConnect, _, MacOs) => "cmd-alt-n",
        (ToggleConnect, _, Other) => "ctrl-alt-n",

        (NewScratchFile, _, MacOs) => "cmd-shift-n",
        (NewScratchFile, _, Other) => "ctrl-shift-n",

        (ReconnectActive, _, MacOs) => "ctrl-alt-k",
        (ReconnectActive, _, Other) => "alt-shift-k",

        (NewTab, _, MacOs) => "cmd-t",
        (NewTab, _, Other) => "ctrl-t",

        (CloseTab, Native, MacOs) => "cmd-w",
        (CloseTab, Native, Other) => "ctrl-w",
        (CloseTab, DataGrip, MacOs) => "cmd-w",
        (CloseTab, DataGrip, Other) => "ctrl-f4",

        (NextTab, _, MacOs) => "cmd-shift-]",
        (NextTab, _, Other) => "ctrl-pagedown",

        (PrevTab, _, MacOs) => "cmd-shift-[",
        (PrevTab, _, Other) => "ctrl-pageup",

        (ReopenClosedTab, _, MacOs) => "cmd-shift-t",
        (ReopenClosedTab, _, Other) => "ctrl-shift-t",

        (TogglePinTab, _, MacOs) => "cmd-shift-i",
        (TogglePinTab, _, Other) => "ctrl-shift-i",

        (ToggleResultsPane, _, MacOs) => "cmd-shift-f12",
        (ToggleResultsPane, _, Other) => "ctrl-shift-f12",

        (ToggleSplitEditor, _, MacOs) => "cmd-alt-\\",
        (ToggleSplitEditor, _, Other) => "ctrl-alt-\\",

        (SaveScript, _, MacOs) => "cmd-s",
        (SaveScript, _, Other) => "ctrl-s",

        (FormatSql, _, MacOs) => "cmd-alt-l",
        (FormatSql, _, Other) => "ctrl-alt-l",

        (ExpandSelectStar, _, MacOs) => "cmd-alt-e",
        (ExpandSelectStar, _, Other) => "ctrl-alt-e",

        (QualifyColumns, _, MacOs) => "cmd-alt-q",
        (QualifyColumns, _, Other) => "ctrl-alt-q",

        (ExtractCte, _, MacOs) => "cmd-alt-c",
        (ExtractCte, _, Other) => "ctrl-alt-c",

        (RenameSymbol, Native, _) => "f2",
        (RenameSymbol, DataGrip, _) => "shift-f6",

        (SelectNextOccurrence, _, MacOs) => "cmd-d",
        (SelectNextOccurrence, _, Other) => "ctrl-d",

        (JumpToMatchingBracket, _, MacOs) => "ctrl-m",
        (JumpToMatchingBracket, _, Other) => "ctrl-shift-\\",

        (FoldAll, _, MacOs) => "cmd-alt-[",
        (FoldAll, _, Other) => "ctrl-shift-[",

        (UnfoldAll, _, MacOs) => "cmd-alt-]",
        (UnfoldAll, _, Other) => "ctrl-shift-]",

        (ToggleFold, _, MacOs) => "cmd-alt--",
        (ToggleFold, _, Other) => "ctrl-shift--",

        (GoToDefinition, Native, _) => "f12",
        (GoToDefinition, DataGrip, _) => "f4",

        (OpenFindReplace, _, MacOs) => "cmd-f",
        (OpenFindReplace, _, Other) => "ctrl-f",

        (OpenReplace, _, MacOs) => "cmd-alt-f",
        (OpenReplace, _, Other) => "ctrl-h",

        (QuickFix, _, _) => "alt-enter",

        (OpenColumnPicker, _, MacOs) => "cmd-f12",
        (OpenColumnPicker, _, Other) => "ctrl-f12",

        (JumpToForeignKey, _, MacOs) => "cmd-down",
        (JumpToForeignKey, _, Other) => "ctrl-down",

        (ToggleResultsLayout, _, MacOs) => "ctrl-alt-r",
        (ToggleResultsLayout, _, Other) => "alt-shift-r",

        (ToggleTranspose, _, MacOs) => "ctrl-alt-p",
        (ToggleTranspose, _, Other) => "alt-shift-p",

        (ToggleChartView, _, MacOs) => "ctrl-alt-g",
        (ToggleChartView, _, Other) => "alt-shift-g",

        (ToggleInspector, _, MacOs) => "ctrl-alt-y",
        (ToggleInspector, _, Other) => "alt-shift-y",

        (OpenDiffPreview, _, MacOs) => "ctrl-alt-c",
        (OpenDiffPreview, _, Other) => "alt-shift-c",

        (OpenInsertRow, _, MacOs) => "ctrl-alt-n",
        (OpenInsertRow, _, Other) => "alt-shift-n",

        (OpenErDiagram, _, MacOs) => "ctrl-alt-e",
        (OpenErDiagram, _, Other) => "alt-shift-e",

        (OpenSchemaDiff, _, MacOs) => "ctrl-alt-s",
        (OpenSchemaDiff, _, Other) => "alt-shift-s",

        (OpenDataCompare, _, MacOs) => "ctrl-alt-d",
        (OpenDataCompare, _, Other) => "alt-shift-d",

        (OpenTableDesigner, _, MacOs) => "ctrl-alt-t",
        (OpenTableDesigner, _, Other) => "alt-shift-t",

        (InspectTableDdl, _, MacOs) => "ctrl-alt-l",
        (InspectTableDdl, _, Other) => "alt-shift-l",

        (OpenDumpRestore, _, MacOs) => "ctrl-alt-b",
        (OpenDumpRestore, _, Other) => "alt-shift-b",

        (OpenImportWizard, _, MacOs) => "ctrl-alt-i",
        (OpenImportWizard, _, Other) => "alt-shift-i",

        (OpenSessionMonitor, _, MacOs) => "ctrl-alt-m",
        (OpenSessionMonitor, _, Other) => "alt-shift-m",

        (OpenAiAssistant, _, MacOs) => "ctrl-alt-a",
        (OpenAiAssistant, _, Other) => "alt-shift-a",

        (OpenExportDialog, _, MacOs) => "ctrl-alt-x",
        (OpenExportDialog, _, Other) => "alt-shift-x",

        (ExportCsv, _, MacOs) => "ctrl-alt-1",
        (ExportCsv, _, Other) => "alt-shift-1",

        (ExportJsonl, _, MacOs) => "ctrl-alt-2",
        (ExportJsonl, _, Other) => "alt-shift-2",

        (ExportSql, _, MacOs) => "ctrl-alt-3",
        (ExportSql, _, Other) => "alt-shift-3",

        (ExportMarkdown, _, MacOs) => "ctrl-alt-4",
        (ExportMarkdown, _, Other) => "alt-shift-4",

        (ImportCsv, _, MacOs) => "ctrl-alt-w",
        (ImportCsv, _, Other) => "alt-shift-w",

        (OpenTransferConnections, _, MacOs) => "ctrl-alt-j",
        (OpenTransferConnections, _, Other) => "alt-shift-j",

        (RenameFolder, _, _) => "f2",

        (RefreshSchema, Native, MacOs) => "cmd-r",
        (RefreshSchema, Native, Other) => "ctrl-r",
        (RefreshSchema, DataGrip, MacOs) => "cmd-alt-y",
        (RefreshSchema, DataGrip, Other) => "ctrl-alt-y",

        (Cut, _, MacOs) => "cmd-x",
        (Cut, _, Other) => "ctrl-x",

        (Copy, _, MacOs) => "cmd-c",
        (Copy, _, Other) => "ctrl-c",

        (Paste, _, MacOs) => "cmd-v",
        (Paste, _, Other) => "ctrl-v",

        (Duplicate, _, MacOs) => "cmd-d",
        (Duplicate, _, Other) => "ctrl-d",

        (SelectAll, _, MacOs) => "cmd-a",
        (SelectAll, _, Other) => "ctrl-a",

        (ToggleFullScreen, _, MacOs) => "ctrl-cmd-f",
        (ToggleFullScreen, _, Other) => "f11",

        (ToggleTheme, _, MacOs) => "ctrl-alt-u",
        (ToggleTheme, _, Other) => "alt-shift-u",
    }
}

/// Format a GPUI keystroke string (e.g. `"cmd-shift-p"`, `"ctrl-alt-e"`, `"f2"`)
/// into a human-readable platform label (`"⌘⇧P"` on macOS, `"Ctrl+Shift+P"` elsewhere).
pub fn format_keystroke_label(keystroke: &str, platform: Platform) -> String {
    let trimmed = keystroke.trim();
    if trimmed.is_empty() {
        return "Unbound".to_string();
    }

    // Handle trailing `-` key (e.g. "cmd-alt--" or "ctrl-shift--")
    let (mods_part, raw_key) = if let Some(prefix) = trimmed.strip_suffix("--") {
        (prefix, "-")
    } else if trimmed == "-" {
        ("", "-")
    } else if let Some((prefix, last)) = trimmed.rsplit_once('-') {
        (prefix, last)
    } else {
        ("", trimmed)
    };

    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut has_cmd = false;
    if !mods_part.is_empty() {
        for part in mods_part.split('-') {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => has_ctrl = true,
                "alt" | "option" => has_alt = true,
                "shift" => has_shift = true,
                "cmd" | "platform" | "super" | "meta" => has_cmd = true,
                _ => {}
            }
        }
    }

    let key_display = match (raw_key.to_ascii_lowercase().as_str(), platform) {
        ("enter" | "return", Platform::MacOs) => "↵".to_string(),
        ("enter" | "return", Platform::Other) => "Enter".to_string(),
        ("escape" | "esc", _) => "Esc".to_string(),
        ("tab", Platform::MacOs) => "⇥".to_string(),
        ("tab", Platform::Other) => "Tab".to_string(),
        ("space", _) => "Space".to_string(),
        ("backspace", Platform::MacOs) => "⌫".to_string(),
        ("backspace", Platform::Other) => "Backspace".to_string(),
        ("delete", Platform::MacOs) => "⌦".to_string(),
        ("delete", Platform::Other) => "Del".to_string(),
        ("up", Platform::MacOs) => "↑".to_string(),
        ("up", Platform::Other) => "Up".to_string(),
        ("down", Platform::MacOs) => "↓".to_string(),
        ("down", Platform::Other) => "Down".to_string(),
        ("left", Platform::MacOs) => "←".to_string(),
        ("left", Platform::Other) => "Left".to_string(),
        ("right", Platform::MacOs) => "→".to_string(),
        ("right", Platform::Other) => "Right".to_string(),
        (k, _) if k.len() == 1 => k.to_ascii_uppercase(),
        (k, _) if k.starts_with('f') && k[1..].chars().all(|c| c.is_ascii_digit()) => {
            k.to_ascii_uppercase()
        }
        (_, _) => raw_key.to_string(),
    };

    match platform {
        Platform::MacOs => {
            let mut out = String::new();
            if has_ctrl {
                out.push('⌃');
            }
            if has_alt {
                out.push('⌥');
            }
            if has_shift {
                out.push('⇧');
            }
            if has_cmd {
                out.push('⌘');
            }
            out.push_str(&key_display);
            out
        }
        Platform::Other => {
            let mut parts: Vec<String> = Vec::new();
            if has_ctrl {
                parts.push("Ctrl".to_string());
            }
            if has_alt {
                parts.push("Alt".to_string());
            }
            if has_shift {
                parts.push("Shift".to_string());
            }
            if has_cmd {
                parts.push("Super".to_string());
            }
            parts.push(key_display);
            parts.join("+")
        }
    }
}

/// Convert a recorded GPUI `KeyDownEvent` into a canonical GPUI keystroke string.
/// Returns `None` for bare modifier presses.
pub fn keystroke_from_key_down(ev: &KeyDownEvent) -> Option<String> {
    let key = ev.keystroke.key.trim().to_ascii_lowercase();
    if key.is_empty()
        || matches!(
            key.as_str(),
            "shift"
                | "control"
                | "ctrl"
                | "alt"
                | "option"
                | "platform"
                | "cmd"
                | "command"
                | "super"
                | "meta"
                | "capslock"
        )
    {
        return None;
    }
    let mods = ev.keystroke.modifiers;
    let mut parts: Vec<String> = Vec::new();
    if mods.control {
        parts.push("ctrl".to_string());
    }
    if mods.alt {
        parts.push("alt".to_string());
    }
    if mods.shift {
        parts.push("shift".to_string());
    }
    if mods.platform {
        parts.push("cmd".to_string());
    }
    parts.push(key);
    Some(parts.join("-"))
}

/// Canonicalize a GPUI keystroke string for reliable conflict comparison.
pub fn normalize_keystroke(keystroke: &str) -> String {
    let trimmed = keystroke.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    let (mods_part, raw_key) = if let Some(prefix) = trimmed.strip_suffix("--") {
        (prefix, "-")
    } else if trimmed == "-" {
        ("", "-")
    } else if let Some((prefix, last)) = trimmed.rsplit_once('-') {
        (prefix, last)
    } else {
        ("", trimmed.as_str())
    };
    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut has_cmd = false;
    if !mods_part.is_empty() {
        for part in mods_part.split('-') {
            match part {
                "ctrl" | "control" => has_ctrl = true,
                "alt" | "option" => has_alt = true,
                "shift" => has_shift = true,
                "cmd" | "platform" | "super" | "meta" => has_cmd = true,
                _ => {}
            }
        }
    }
    let mut parts: Vec<&str> = Vec::new();
    if has_ctrl {
        parts.push("ctrl");
    }
    if has_alt {
        parts.push("alt");
    }
    if has_shift {
        parts.push("shift");
    }
    if has_cmd {
        parts.push("cmd");
    }
    parts.push(raw_key);
    parts.join("-")
}

/// Effective GPUI keystroke string for `id` taking user overrides into account.
pub fn effective_keystroke(
    id: ShortcutId,
    preset: KeymapPreset,
    platform: Platform,
    overrides: &CustomKeybindings,
) -> String {
    if let Some(custom) = overrides.get(id.id()) {
        normalize_keystroke(custom)
    } else {
        normalize_keystroke(default_keystroke(id, preset, platform))
    }
}

/// Effective human-readable label for `id` taking user overrides into account.
pub fn effective_shortcut_label(
    id: ShortcutId,
    preset: KeymapPreset,
    platform: Platform,
    overrides: &CustomKeybindings,
) -> String {
    let ks = effective_keystroke(id, preset, platform, overrides);
    format_keystroke_label(&ks, platform)
}

/// Effective optional label (`None` if explicitly unbound) for Command Palette / menus.
pub fn effective_shortcut_label_opt(
    id: ShortcutId,
    preset: KeymapPreset,
    platform: Platform,
    overrides: &CustomKeybindings,
) -> Option<String> {
    let ks = effective_keystroke(id, preset, platform, overrides);
    if ks.is_empty() {
        None
    } else {
        Some(format_keystroke_label(&ks, platform))
    }
}

/// Find any other editable shortcuts sharing the same keystroke and overlapping key context.
pub fn find_keybinding_conflicts(
    target: ShortcutId,
    keystroke: &str,
    preset: KeymapPreset,
    platform: Platform,
    overrides: &CustomKeybindings,
) -> Vec<ShortcutId> {
    let norm = normalize_keystroke(keystroke);
    if norm.is_empty() {
        return Vec::new();
    }
    let target_ctx = target.key_context();
    ShortcutId::EDITABLE_ALL
        .iter()
        .copied()
        .filter(|&other| {
            other != target
                && other.key_context() == target_ctx
                && effective_keystroke(other, preset, platform, overrides) == norm
        })
        .collect()
}

/// Human-readable default shortcut label for the given preset and platform.
#[cfg(test)]
pub fn shortcut_label(id: ShortcutId, preset: KeymapPreset, platform: Platform) -> String {
    format_keystroke_label(default_keystroke(id, preset, platform), platform)
}

/// Convenience wrapper for the compiled host platform (default preset, no overrides).
#[cfg(test)]
pub fn shortcut_label_current(id: ShortcutId, preset: KeymapPreset) -> String {
    shortcut_label(id, preset, Platform::current())
}

/// Keymap reference rows shown in Settings → Keymap & Shortcuts.
#[cfg(test)]
pub fn settings_shortcut_rows(
    preset: KeymapPreset,
    platform: Platform,
) -> Vec<(String, &'static str)> {
    ShortcutId::EDITABLE_ALL
        .iter()
        .map(|&id| (shortcut_label(id, preset, platform), id.description()))
        .collect()
}

fn boxed_action_for_shortcut(id: ShortcutId) -> Option<Box<dyn Action>> {
    let a: Box<dyn Action> = match id {
        ShortcutId::RunQuery => Box::new(RunQuery),
        ShortcutId::RunScript => Box::new(RunScript),
        ShortcutId::ExplainQuery => Box::new(ExplainQuery),
        ShortcutId::CancelQuery => Box::new(CancelQuery),
        ShortcutId::ShowHistory => Box::new(ShowHistory),
        ShortcutId::TogglePalette => Box::new(TogglePalette),
        ShortcutId::OpenPaletteActions => Box::new(OpenPaletteActions),
        ShortcutId::OpenPaletteConnections => Box::new(OpenPaletteConnections),
        ShortcutId::OpenPaletteObjects => Box::new(OpenPaletteObjects),
        ShortcutId::ToggleSidebar => Box::new(ToggleSidebar),
        ShortcutId::OpenDbSearch => Box::new(OpenDbSearch),
        ShortcutId::OpenSettings => Box::new(OpenSettings),
        ShortcutId::ToggleConnect => Box::new(ToggleConnect),
        ShortcutId::ReconnectActive => Box::new(ReconnectActive),
        ShortcutId::NewScratchFile => Box::new(NewScratchFile),
        ShortcutId::NewTab => Box::new(NewTab),
        ShortcutId::CloseTab => Box::new(CloseTab),
        ShortcutId::NextTab => Box::new(NextTab),
        ShortcutId::PrevTab => Box::new(PrevTab),
        ShortcutId::ReopenClosedTab => Box::new(ReopenClosedTab),
        ShortcutId::TogglePinTab => Box::new(TogglePinTab),
        ShortcutId::ToggleResultsPane => Box::new(ToggleResultsPane),
        ShortcutId::ToggleSplitEditor => Box::new(ToggleSplitEditor),
        ShortcutId::SaveScript => Box::new(SaveScript),
        ShortcutId::RefreshSchema => Box::new(RefreshSchema),
        ShortcutId::FormatSql => Box::new(FormatSql),
        ShortcutId::ExpandSelectStar => Box::new(ExpandSelectStar),
        ShortcutId::QualifyColumns => Box::new(QualifyColumns),
        ShortcutId::ExtractCte => Box::new(ExtractCte),
        ShortcutId::RenameSymbol => Box::new(RenameSymbol),
        ShortcutId::SelectNextOccurrence => Box::new(SelectNextOccurrence),
        ShortcutId::JumpToMatchingBracket => Box::new(JumpToMatchingBracket),
        ShortcutId::FoldAll => Box::new(FoldAll),
        ShortcutId::UnfoldAll => Box::new(UnfoldAll),
        ShortcutId::ToggleFold => Box::new(ToggleFold),
        ShortcutId::GoToDefinition => Box::new(GoToDefinition),
        ShortcutId::OpenFindReplace => Box::new(OpenFindReplace),
        ShortcutId::OpenReplace => Box::new(OpenReplace),
        ShortcutId::QuickFix => Box::new(QuickFix),
        ShortcutId::JumpToForeignKey => Box::new(JumpToForeignKey),
        ShortcutId::OpenColumnPicker => Box::new(OpenColumnPicker),
        ShortcutId::ToggleResultsLayout => Box::new(ToggleResultsLayout),
        ShortcutId::ToggleTranspose => Box::new(ToggleTranspose),
        ShortcutId::ToggleChartView => Box::new(ToggleChartView),
        ShortcutId::ToggleInspector => Box::new(ToggleInspector),
        ShortcutId::OpenDiffPreview => Box::new(OpenDiffPreview),
        ShortcutId::OpenInsertRow => Box::new(OpenInsertRow),
        ShortcutId::OpenErDiagram => Box::new(OpenErDiagram),
        ShortcutId::OpenSchemaDiff => Box::new(OpenSchemaDiff),
        ShortcutId::OpenDataCompare => Box::new(OpenDataCompare),
        ShortcutId::OpenTableDesigner => Box::new(OpenTableDesigner),
        ShortcutId::InspectTableDdl => Box::new(InspectTableDdl),
        ShortcutId::OpenDumpRestore => Box::new(OpenDumpRestore),
        ShortcutId::OpenImportWizard => Box::new(OpenImportWizard),
        ShortcutId::OpenSessionMonitor => Box::new(OpenSessionMonitor),
        ShortcutId::OpenAiAssistant => Box::new(OpenAiAssistant),
        ShortcutId::OpenExportDialog => Box::new(OpenExportDialog),
        ShortcutId::ExportCsv => Box::new(ExportCsv),
        ShortcutId::ExportJsonl => Box::new(ExportJsonl),
        ShortcutId::ExportSql => Box::new(ExportSql),
        ShortcutId::ExportMarkdown => Box::new(ExportMarkdown),
        ShortcutId::ImportCsv => Box::new(ImportCsv),
        ShortcutId::OpenTransferConnections => Box::new(OpenTransfer),
        ShortcutId::RenameFolder => Box::new(RenameFolder),
        ShortcutId::Duplicate => Box::new(DuplicateConnection),
        ShortcutId::ToggleTheme => Box::new(ToggleTheme),
        ShortcutId::ToggleFullScreen => Box::new(ToggleFullScreen),
        ShortcutId::Cut | ShortcutId::Copy | ShortcutId::Paste | ShortcutId::SelectAll => {
            return None;
        }
    };
    Some(a)
}

fn static_binding_for_shortcut(id: ShortcutId, keystroke: &'static str) -> Option<KeyBinding> {
    let ks = keystroke.trim();
    if ks.is_empty() {
        return None;
    }
    let ctx = id.key_context();
    let b = match id {
        ShortcutId::RunQuery => KeyBinding::new(ks, RunQuery, ctx),
        ShortcutId::RunScript => KeyBinding::new(ks, RunScript, ctx),
        ShortcutId::ExplainQuery => KeyBinding::new(ks, ExplainQuery, ctx),
        ShortcutId::CancelQuery => KeyBinding::new(ks, CancelQuery, ctx),
        ShortcutId::ShowHistory => KeyBinding::new(ks, ShowHistory, ctx),
        ShortcutId::TogglePalette => KeyBinding::new(ks, TogglePalette, ctx),
        ShortcutId::OpenPaletteActions => KeyBinding::new(ks, OpenPaletteActions, ctx),
        ShortcutId::OpenPaletteConnections => KeyBinding::new(ks, OpenPaletteConnections, ctx),
        ShortcutId::OpenPaletteObjects => KeyBinding::new(ks, OpenPaletteObjects, ctx),
        ShortcutId::ToggleSidebar => KeyBinding::new(ks, ToggleSidebar, ctx),
        ShortcutId::OpenDbSearch => KeyBinding::new(ks, OpenDbSearch, ctx),
        ShortcutId::OpenSettings => KeyBinding::new(ks, OpenSettings, ctx),
        ShortcutId::ToggleConnect => KeyBinding::new(ks, ToggleConnect, ctx),
        ShortcutId::ReconnectActive => KeyBinding::new(ks, ReconnectActive, ctx),
        ShortcutId::NewScratchFile => KeyBinding::new(ks, NewScratchFile, ctx),
        ShortcutId::NewTab => KeyBinding::new(ks, NewTab, ctx),
        ShortcutId::CloseTab => KeyBinding::new(ks, CloseTab, ctx),
        ShortcutId::NextTab => KeyBinding::new(ks, NextTab, ctx),
        ShortcutId::PrevTab => KeyBinding::new(ks, PrevTab, ctx),
        ShortcutId::ReopenClosedTab => KeyBinding::new(ks, ReopenClosedTab, ctx),
        ShortcutId::TogglePinTab => KeyBinding::new(ks, TogglePinTab, ctx),
        ShortcutId::ToggleResultsPane => KeyBinding::new(ks, ToggleResultsPane, ctx),
        ShortcutId::ToggleSplitEditor => KeyBinding::new(ks, ToggleSplitEditor, ctx),
        ShortcutId::SaveScript => KeyBinding::new(ks, SaveScript, ctx),
        ShortcutId::RefreshSchema => KeyBinding::new(ks, RefreshSchema, ctx),
        ShortcutId::FormatSql => KeyBinding::new(ks, FormatSql, ctx),
        ShortcutId::ExpandSelectStar => KeyBinding::new(ks, ExpandSelectStar, ctx),
        ShortcutId::QualifyColumns => KeyBinding::new(ks, QualifyColumns, ctx),
        ShortcutId::ExtractCte => KeyBinding::new(ks, ExtractCte, ctx),
        ShortcutId::RenameSymbol => KeyBinding::new(ks, RenameSymbol, ctx),
        ShortcutId::SelectNextOccurrence => KeyBinding::new(ks, SelectNextOccurrence, ctx),
        ShortcutId::JumpToMatchingBracket => KeyBinding::new(ks, JumpToMatchingBracket, ctx),
        ShortcutId::FoldAll => KeyBinding::new(ks, FoldAll, ctx),
        ShortcutId::UnfoldAll => KeyBinding::new(ks, UnfoldAll, ctx),
        ShortcutId::ToggleFold => KeyBinding::new(ks, ToggleFold, ctx),
        ShortcutId::GoToDefinition => KeyBinding::new(ks, GoToDefinition, ctx),
        ShortcutId::OpenFindReplace => KeyBinding::new(ks, OpenFindReplace, ctx),
        ShortcutId::OpenReplace => KeyBinding::new(ks, OpenReplace, ctx),
        ShortcutId::QuickFix => KeyBinding::new(ks, QuickFix, ctx),
        ShortcutId::JumpToForeignKey => KeyBinding::new(ks, JumpToForeignKey, ctx),
        ShortcutId::OpenColumnPicker => KeyBinding::new(ks, OpenColumnPicker, ctx),
        ShortcutId::ToggleResultsLayout => KeyBinding::new(ks, ToggleResultsLayout, ctx),
        ShortcutId::ToggleTranspose => KeyBinding::new(ks, ToggleTranspose, ctx),
        ShortcutId::ToggleChartView => KeyBinding::new(ks, ToggleChartView, ctx),
        ShortcutId::ToggleInspector => KeyBinding::new(ks, ToggleInspector, ctx),
        ShortcutId::OpenDiffPreview => KeyBinding::new(ks, OpenDiffPreview, ctx),
        ShortcutId::OpenInsertRow => KeyBinding::new(ks, OpenInsertRow, ctx),
        ShortcutId::OpenErDiagram => KeyBinding::new(ks, OpenErDiagram, ctx),
        ShortcutId::OpenSchemaDiff => KeyBinding::new(ks, OpenSchemaDiff, ctx),
        ShortcutId::OpenDataCompare => KeyBinding::new(ks, OpenDataCompare, ctx),
        ShortcutId::OpenTableDesigner => KeyBinding::new(ks, OpenTableDesigner, ctx),
        ShortcutId::InspectTableDdl => KeyBinding::new(ks, InspectTableDdl, ctx),
        ShortcutId::OpenDumpRestore => KeyBinding::new(ks, OpenDumpRestore, ctx),
        ShortcutId::OpenImportWizard => KeyBinding::new(ks, OpenImportWizard, ctx),
        ShortcutId::OpenSessionMonitor => KeyBinding::new(ks, OpenSessionMonitor, ctx),
        ShortcutId::OpenAiAssistant => KeyBinding::new(ks, OpenAiAssistant, ctx),
        ShortcutId::OpenExportDialog => KeyBinding::new(ks, OpenExportDialog, ctx),
        ShortcutId::ExportCsv => KeyBinding::new(ks, ExportCsv, ctx),
        ShortcutId::ExportJsonl => KeyBinding::new(ks, ExportJsonl, ctx),
        ShortcutId::ExportSql => KeyBinding::new(ks, ExportSql, ctx),
        ShortcutId::ExportMarkdown => KeyBinding::new(ks, ExportMarkdown, ctx),
        ShortcutId::ImportCsv => KeyBinding::new(ks, ImportCsv, ctx),
        ShortcutId::OpenTransferConnections => KeyBinding::new(ks, OpenTransfer, ctx),
        ShortcutId::RenameFolder => KeyBinding::new(ks, RenameFolder, ctx),
        ShortcutId::Duplicate => KeyBinding::new(ks, DuplicateConnection, ctx),
        ShortcutId::ToggleTheme => KeyBinding::new(ks, ToggleTheme, ctx),
        ShortcutId::ToggleFullScreen => KeyBinding::new(ks, ToggleFullScreen, ctx),
        ShortcutId::Cut | ShortcutId::Copy | ShortcutId::Paste | ShortcutId::SelectAll => {
            return None;
        }
    };
    Some(b)
}

fn load_binding_for_shortcut(id: ShortcutId, keystroke: &str, cx: &App) -> Option<KeyBinding> {
    let ks = keystroke.trim();
    if ks.is_empty() {
        return None;
    }
    let action = boxed_action_for_shortcut(id)?;
    let ctx_pred = id
        .key_context()
        .and_then(|c| KeyBindingContextPredicate::parse(c).ok())
        .map(Rc::new);
    KeyBinding::load(ks, action, ctx_pred, false, None, cx).ok()
}

fn structural_keybindings(platform: Platform) -> Vec<KeyBinding> {
    let mut bindings = vec![
        KeyBinding::new("escape", DismissOverlay, None),
        KeyBinding::new(
            "ctrl-space",
            gpui_kit::component::input::ShowCompletions,
            Some("Input"),
        ),
        // Command Palette navigation & tab cycling
        KeyBinding::new("up", PaletteUp, Some("CommandPalette")),
        KeyBinding::new("down", PaletteDown, Some("CommandPalette")),
        KeyBinding::new("enter", PaletteConfirm, Some("CommandPalette")),
        KeyBinding::new("tab", PaletteNextTab, Some("CommandPalette")),
        KeyBinding::new("shift-tab", PalettePrevTab, Some("CommandPalette")),
        // Results Grid standard copy/select/edit
        KeyBinding::new(
            pk(platform, "cmd-c", "ctrl-c"),
            CopyGridSelection,
            Some("ResultsGrid"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-a", "ctrl-a"),
            SelectAllGrid,
            Some("ResultsGrid"),
        ),
        KeyBinding::new("enter", EditSelectedCell, Some("ResultsGrid")),
        KeyBinding::new("f2", EditSelectedCell, Some("ResultsGrid")),
        KeyBinding::new("up", GridMoveUp, Some("ResultsGrid")),
        KeyBinding::new("down", GridMoveDown, Some("ResultsGrid")),
        KeyBinding::new("left", GridMoveLeft, Some("ResultsGrid")),
        KeyBinding::new("right", GridMoveRight, Some("ResultsGrid")),
        KeyBinding::new("home", GridMoveHome, Some("ResultsGrid")),
        KeyBinding::new("end", GridMoveEnd, Some("ResultsGrid")),
        KeyBinding::new("pageup", GridMovePageUp, Some("ResultsGrid")),
        KeyBinding::new("pagedown", GridMovePageDown, Some("ResultsGrid")),
        KeyBinding::new("tab", GridTabNext, Some("ResultsGrid")),
        KeyBinding::new("shift-tab", GridTabPrev, Some("ResultsGrid")),
        KeyBinding::new("delete", GridSetNull, Some("ResultsGrid")),
        KeyBinding::new("backspace", GridSetNull, Some("ResultsGrid")),
        KeyBinding::new(
            pk(platform, "cmd-v", "ctrl-v"),
            GridPaste,
            Some("ResultsGrid"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-d", "ctrl-d"),
            GridCloneRow,
            Some("ResultsGrid"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-z", "ctrl-z"),
            GridUndo,
            Some("ResultsGrid"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-shift-z", "ctrl-y"),
            GridRedo,
            Some("ResultsGrid"),
        ),
        // Database Explorer standard clipboard & arrow navigation
        KeyBinding::new(
            pk(platform, "cmd-c", "ctrl-c"),
            CopyConnection,
            Some("DatabaseExplorer"),
        ),
        KeyBinding::new(
            pk(platform, "cmd-v", "ctrl-v"),
            PasteConnection,
            Some("DatabaseExplorer"),
        ),
        KeyBinding::new("up", ExplorerUp, Some("DatabaseExplorer")),
        KeyBinding::new("down", ExplorerDown, Some("DatabaseExplorer")),
        KeyBinding::new("right", ExplorerRight, Some("DatabaseExplorer")),
        KeyBinding::new("left", ExplorerLeft, Some("DatabaseExplorer")),
        KeyBinding::new("enter", ExplorerEnter, Some("DatabaseExplorer")),
        // Quit
        KeyBinding::new(pk(platform, "cmd-q", "ctrl-q"), Quit, None),
    ];

    if platform == Platform::MacOs {
        bindings.push(KeyBinding::new("cmd-h", HideApp, None));
        bindings.push(KeyBinding::new("cmd-alt-h", HideOtherApps, None));
        bindings.push(KeyBinding::new("cmd-m", MinimizeWindow, None));
    }

    bindings
}

const fn pk(platform: Platform, mac: &'static str, other: &'static str) -> &'static str {
    match platform {
        Platform::MacOs => mac,
        Platform::Other => other,
    }
}

/// Build the full platform-aware GPUI keybinding table for `preset` with dynamic user `overrides`.
pub fn build_keybindings_with_overrides(
    preset: KeymapPreset,
    platform: Platform,
    overrides: &CustomKeybindings,
    cx: &App,
) -> Vec<KeyBinding> {
    let mut bindings = Vec::new();
    for &id in ShortcutId::EDITABLE_ALL {
        let ks = effective_keystroke(id, preset, platform, overrides);
        if let Some(binding) = load_binding_for_shortcut(id, &ks, cx) {
            bindings.push(binding);
        }
    }
    bindings.extend(structural_keybindings(platform));
    bindings
}

/// Build the default keybinding table (used at initial boot before workspace settings load).
pub fn build_keybindings(platform: Platform) -> Vec<KeyBinding> {
    let mut bindings = Vec::new();
    for &id in ShortcutId::EDITABLE_ALL {
        let ks = default_keystroke(id, KeymapPreset::Native, platform);
        if let Some(binding) = static_binding_for_shortcut(id, ks) {
            bindings.push(binding);
        }
    }
    bindings.extend(structural_keybindings(platform));
    bindings
}

/// Live-reload OpenGrip's effective keybindings (preserving `gpui_kit::init` baseline bindings).
pub fn reapply_keybindings(preset: KeymapPreset, overrides: &CustomKeybindings, cx: &mut App) {
    let baseline = cx
        .try_global::<BaselineKeybindings>()
        .map(|b| b.0.clone())
        .unwrap_or_default();
    let effective = build_keybindings_with_overrides(preset, Platform::current(), overrides, cx);
    cx.clear_key_bindings();
    if !baseline.is_empty() {
        cx.bind_keys(baseline);
    }
    cx.bind_keys(effective);
}

#[cfg(test)]
mod tests {
    use super::{
        CustomKeybindings, KeymapPreset, Platform, ShortcutId, build_keybindings,
        effective_keystroke, effective_shortcut_label, find_keybinding_conflicts,
        format_keystroke_label, normalize_keystroke, settings_shortcut_rows, shortcut_label,
        shortcut_label_current,
    };
    use std::collections::HashMap;
    use std::prelude::v1::test;

    #[test]
    fn keymap_preset_parsing_labels_and_contexts() {
        assert_eq!(KeymapPreset::from_id("macos"), KeymapPreset::Native);
        assert_eq!(KeymapPreset::from_id("datagrip"), KeymapPreset::DataGrip);
        assert_eq!(KeymapPreset::from_id("DATAGRIP"), KeymapPreset::DataGrip);
        assert_eq!(KeymapPreset::from_id("unknown"), KeymapPreset::Native);

        assert_eq!(KeymapPreset::Native.id(), "macos");
        assert_eq!(KeymapPreset::DataGrip.id(), "datagrip");

        assert_eq!(KeymapPreset::Native.label(Platform::MacOs), "macOS Native");
        assert_eq!(KeymapPreset::Native.label(Platform::Other), "System Native");
        assert_eq!(KeymapPreset::DataGrip.label(Platform::MacOs), "DataGrip");
        assert_eq!(KeymapPreset::DataGrip.label(Platform::Other), "DataGrip");

        assert_eq!(
            KeymapPreset::Native.workspace_key_context(),
            "OpenGrip KeymapNative"
        );
        assert_eq!(
            KeymapPreset::DataGrip.workspace_key_context(),
            "OpenGrip KeymapDataGrip"
        );
    }

    #[test]
    fn shortcut_labels_adapt_to_platform_and_preset() {
        assert_eq!(
            shortcut_label(ShortcutId::RunQuery, KeymapPreset::Native, Platform::MacOs),
            "⌘↵"
        );
        assert_eq!(
            shortcut_label(ShortcutId::RunQuery, KeymapPreset::Native, Platform::Other),
            "Ctrl+Enter"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::TogglePalette,
                KeymapPreset::Native,
                Platform::MacOs
            ),
            "⌘K"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::TogglePalette,
                KeymapPreset::DataGrip,
                Platform::MacOs
            ),
            "⇧⌘A"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::TogglePalette,
                KeymapPreset::DataGrip,
                Platform::Other
            ),
            "Ctrl+Shift+A"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::OpenPaletteConnections,
                KeymapPreset::Native,
                Platform::MacOs
            ),
            "⇧⌘O"
        );
        assert_eq!(
            shortcut_label(
                ShortcutId::OpenSettings,
                KeymapPreset::DataGrip,
                Platform::Other
            ),
            "Ctrl+Alt+S"
        );
        assert!(!shortcut_label_current(ShortcutId::RunQuery, KeymapPreset::Native).is_empty());
    }

    #[test]
    fn default_keybindings_have_zero_conflicts_per_preset_platform_and_context() {
        for preset in [KeymapPreset::Native, KeymapPreset::DataGrip] {
            for platform in [Platform::MacOs, Platform::Other] {
                let overrides = CustomKeybindings::new();
                let mut seen: HashMap<(Option<&'static str>, String), ShortcutId> = HashMap::new();
                for &id in ShortcutId::EDITABLE_ALL {
                    let ks = effective_keystroke(id, preset, platform, &overrides);
                    assert!(
                        !ks.is_empty(),
                        "shortcut {id:?} must have a default keystroke for {preset:?}/{platform:?}"
                    );
                    let key = (id.key_context(), ks.clone());
                    if let Some(prev) = seen.insert(key, id) {
                        panic!(
                            "Default shortcut conflict on {preset:?}/{platform:?} ctx={:?}: {ks:?} bound to both {prev:?} and {id:?}",
                            id.key_context()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn custom_overrides_formatting_and_conflict_detection_work() {
        assert_eq!(normalize_keystroke("  SHIFT-CMD-P "), "shift-cmd-p");
        assert_eq!(format_keystroke_label("cmd-alt--", Platform::MacOs), "⌥⌘-");
        assert_eq!(format_keystroke_label("", Platform::MacOs), "Unbound");

        let mut overrides = CustomKeybindings::new();
        overrides.insert(
            ShortcutId::OpenErDiagram.id().to_string(),
            "cmd-shift-e".to_string(),
        );
        assert_eq!(
            effective_shortcut_label(
                ShortcutId::OpenErDiagram,
                KeymapPreset::Native,
                Platform::MacOs,
                &overrides
            ),
            "⇧⌘E"
        );

        // Conflict with TogglePalette (cmd-k on macOS Native)
        let conflicts = find_keybinding_conflicts(
            ShortcutId::OpenErDiagram,
            "cmd-k",
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert_eq!(conflicts, vec![ShortcutId::TogglePalette]);

        // Unbinding clears conflicts
        overrides.insert(ShortcutId::TogglePalette.id().to_string(), String::new());
        let conflicts_after = find_keybinding_conflicts(
            ShortcutId::OpenErDiagram,
            "cmd-k",
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert!(conflicts_after.is_empty());
    }

    #[test]
    fn build_keybindings_and_settings_rows_cover_all_shortcuts() {
        let mac_bindings = build_keybindings(Platform::MacOs);
        let other_bindings = build_keybindings(Platform::Other);
        assert!(mac_bindings.len() >= ShortcutId::EDITABLE_ALL.len());
        assert!(other_bindings.len() >= ShortcutId::EDITABLE_ALL.len());

        let rows = settings_shortcut_rows(KeymapPreset::Native, Platform::MacOs);
        assert_eq!(rows.len(), ShortcutId::EDITABLE_ALL.len());

        assert_eq!(
            super::default_keystroke(
                ShortcutId::NewScratchFile,
                KeymapPreset::Native,
                Platform::MacOs
            ),
            "cmd-shift-n"
        );
        assert_eq!(
            super::default_keystroke(
                ShortcutId::NewScratchFile,
                KeymapPreset::Native,
                Platform::Other
            ),
            "ctrl-shift-n"
        );
        assert_eq!(
            super::default_keystroke(
                ShortcutId::ToggleConnect,
                KeymapPreset::Native,
                Platform::MacOs
            ),
            "cmd-alt-n"
        );
        assert_eq!(
            super::default_keystroke(
                ShortcutId::ToggleConnect,
                KeymapPreset::Native,
                Platform::Other
            ),
            "ctrl-alt-n"
        );
    }
}
