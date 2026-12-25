use crate::fuzzy::fuzzy_score;
use crate::keymap::{
    CustomKeybindings, KeymapPreset, Platform, ShortcutId, effective_shortcut_label_opt,
};
use crate::themes::ThemePreset;
use opengrip_core::{ConnectionConfig, SchemaInfo, TableInfo};
use opengrip_storage::{SavedScript, SavedSnippet};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteTab {
    #[default]
    All,
    Actions,
    Connections,
    Objects,
}

impl PaletteTab {
    pub const ALL: &'static [PaletteTab] =
        &[Self::All, Self::Actions, Self::Connections, Self::Objects];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Actions => "Actions",
            Self::Connections => "Connections",
            Self::Objects => "Objects",
        }
    }

    pub const fn shortcut_id(self) -> ShortcutId {
        match self {
            Self::All => ShortcutId::TogglePalette,
            Self::Actions => ShortcutId::OpenPaletteActions,
            Self::Connections => ShortcutId::OpenPaletteConnections,
            Self::Objects => ShortcutId::OpenPaletteObjects,
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::All => Self::Actions,
            Self::Actions => Self::Connections,
            Self::Connections => Self::Objects,
            Self::Objects => Self::All,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::All => Self::Objects,
            Self::Actions => Self::All,
            Self::Connections => Self::Actions,
            Self::Objects => Self::Connections,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Jsonl,
    SqlInserts,
    Markdown,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Jsonl => "jsonl",
            Self::SqlInserts => "sql",
            Self::Markdown => "md",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Jsonl => "JSONL",
            Self::SqlInserts => "SQL INSERTs",
            Self::Markdown => "Markdown",
        }
    }
}

#[derive(Debug, Clone)]
pub enum PaletteAction {
    PreviewTable(TableInfo),
    SwitchConnection(Uuid),
    OpenScript(PathBuf),
    NewScratchFile,
    NewTab,
    NextTab,
    PrevTab,
    ReopenClosedTab,
    TogglePinTab,
    ToggleResultsPane,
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
    OpenErDiagram,
    OpenSchemaDiff,
    OpenDataCompare,
    OpenDbSearch,
    ToggleSidebar,
    ToggleResultsLayout,
    ToggleTranspose,
    ToggleChartView,
    OpenSessionMonitor,
    OpenAiAssistant,
    InspectTableDdl,
    OpenTableDesigner,
    OpenDumpRestore,
    OpenImportWizard,
    SaveScript,
    ToggleConnect,
    RefreshSchema,
    ReconnectActive,
    ShowHistory,
    ToggleInspector,
    OpenDiffPreview,
    OpenInsertRow,
    OpenExportDialog,
    OpenTransferConnections,
    CopySelection,
    ExportFile(ExportFormat),
    ImportCsv,
    OpenSettings,
    SetTheme(ThemePreset),
    ApplyCustomTheme(String),
    ToggleTheme,
    OpenRoutineDdl {
        schema: String,
        name: String,
        kind: String,
    },
    OpenSequenceDdl {
        schema: String,
        name: String,
    },
    OpenScratch(PathBuf),
    InsertSnippet(String),
    SwitchTab(Uuid),
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub category: &'static str,
    pub title: String,
    pub subtitle: String,
    pub shortcut: Option<String>,
    pub action: PaletteAction,
}

#[cfg(test)]
pub fn build_palette_items(
    query: &str,
    connections: &[ConnectionConfig],
    schemas: &[SchemaInfo],
    scripts: &[SavedScript],
) -> Vec<PaletteItem> {
    let empty = CustomKeybindings::new();
    build_palette_items_for_tab(
        query,
        PaletteTab::All,
        connections,
        schemas,
        scripts,
        KeymapPreset::Native,
        Platform::current(),
        &empty,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn build_palette_items_for_tab(
    query: &str,
    tab: PaletteTab,
    connections: &[ConnectionConfig],
    schemas: &[SchemaInfo],
    scripts: &[SavedScript],
    preset: KeymapPreset,
    platform: Platform,
    overrides: &CustomKeybindings,
) -> Vec<PaletteItem> {
    build_palette_items_for_tab_ext(
        query,
        tab,
        connections,
        schemas,
        scripts,
        &[],
        &[],
        &[],
        &[],
        &[],
        preset,
        platform,
        overrides,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_palette_items_for_tab_ext(
    query: &str,
    tab: PaletteTab,
    connections: &[ConnectionConfig],
    schemas: &[SchemaInfo],
    scripts: &[SavedScript],
    scratches: &[SavedScript],
    snippets: &[SavedSnippet],
    open_tabs: &[(Uuid, String, String)],
    custom_themes: &[(String, String)],
    recent_titles: &[String],
    preset: KeymapPreset,
    platform: Platform,
    overrides: &CustomKeybindings,
) -> Vec<PaletteItem> {
    let sc = |id: ShortcutId| effective_shortcut_label_opt(id, preset, platform, overrides);
    let mut candidates = Vec::new();

    if matches!(tab, PaletteTab::All | PaletteTab::Actions) {
        // Built-in commands — every command has a customizable shortcut
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "New SQL Console Tab".to_string(),
            subtitle: "Open a new query editor tab".to_string(),
            shortcut: sc(ShortcutId::NewTab),
            action: PaletteAction::NewTab,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Next Tab".to_string(),
            subtitle: "Switch to the next editor tab".to_string(),
            shortcut: sc(ShortcutId::NextTab),
            action: PaletteAction::NextTab,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Previous Tab".to_string(),
            subtitle: "Switch to the previous editor tab".to_string(),
            shortcut: sc(ShortcutId::PrevTab),
            action: PaletteAction::PrevTab,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Reopen Closed Tab".to_string(),
            subtitle: "Restore the most recently closed console or scratch tab".to_string(),
            shortcut: sc(ShortcutId::ReopenClosedTab),
            action: PaletteAction::ReopenClosedTab,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Pin / Unpin Active Tab".to_string(),
            subtitle: "Keep active tab pinned left and protected from bulk close".to_string(),
            shortcut: sc(ShortcutId::TogglePinTab),
            action: PaletteAction::TogglePinTab,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Toggle Results Pane Visibility".to_string(),
            subtitle: "Maximize SQL editor by hiding or restoring the results pane".to_string(),
            shortcut: sc(ShortcutId::ToggleResultsPane),
            action: PaletteAction::ToggleResultsPane,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Run Full SQL Script".to_string(),
            subtitle: "Execute every statement in the active tab".to_string(),
            shortcut: sc(ShortcutId::RunScript),
            action: PaletteAction::RunScript,
        });
        candidates.push(PaletteItem {
            category: "VISUAL",
            title: "Explain Query Plan (EXPLAIN ANALYZE)".to_string(),
            subtitle: "Profile query plan with flamebars & bottleneck detection".to_string(),
            shortcut: sc(ShortcutId::ExplainQuery),
            action: PaletteAction::ExplainQuery,
        });
        candidates.push(PaletteItem {
            category: "VISUAL",
            title: "Open Interactive ER Diagram".to_string(),
            subtitle: "Visualize schema relationships & export Mermaid / SVG".to_string(),
            shortcut: sc(ShortcutId::OpenErDiagram),
            action: PaletteAction::OpenErDiagram,
        });
        candidates.push(PaletteItem {
            category: "SCHEMA",
            title: "Compare Schemas & Generate Migration SQL".to_string(),
            subtitle: "Diff two databases and preview ALTER/CREATE migration script".to_string(),
            shortcut: sc(ShortcutId::OpenSchemaDiff),
            action: PaletteAction::OpenSchemaDiff,
        });
        candidates.push(PaletteItem {
            category: "SCHEMA",
            title: "Visual Table Designer (CREATE TABLE)".to_string(),
            subtitle: "Design a new table with columns, PK, NOT NULL & live DDL preview"
                .to_string(),
            shortcut: sc(ShortcutId::OpenTableDesigner),
            action: PaletteAction::OpenTableDesigner,
        });
        candidates.push(PaletteItem {
            category: "BACKUP",
            title: "Database Dump & SQL Restore".to_string(),
            subtitle: "Export full schema + data SQL dump or restore from a .sql file".to_string(),
            shortcut: sc(ShortcutId::OpenDumpRestore),
            action: PaletteAction::OpenDumpRestore,
        });
        candidates.push(PaletteItem {
            category: "IMPORT",
            title: "Multi-Format Data Import Wizard (CSV / TSV / JSON / JSONL)".to_string(),
            subtitle: "Preview columns, infer CREATE TABLE, and bulk-insert transactionally"
                .to_string(),
            shortcut: sc(ShortcutId::OpenImportWizard),
            action: PaletteAction::OpenImportWizard,
        });
        candidates.push(PaletteItem {
            category: "SCHEMA",
            title: "Inspect Active Table DDL".to_string(),
            subtitle: "View CREATE TABLE DDL and generate ADD COLUMN statements".to_string(),
            shortcut: sc(ShortcutId::InspectTableDdl),
            action: PaletteAction::InspectTableDdl,
        });
        candidates.push(PaletteItem {
            category: "REFACTOR",
            title: "Rename SQL Symbol / Alias".to_string(),
            subtitle: "Rename identifier at caret across the active statement or console"
                .to_string(),
            shortcut: sc(ShortcutId::RenameSymbol),
            action: PaletteAction::RenameSymbol,
        });
        candidates.push(PaletteItem {
            category: "EDITOR",
            title: "Add Next Occurrence (Multi-Cursor)".to_string(),
            subtitle: "Select word at caret or add the next matching occurrence as a cursor"
                .to_string(),
            shortcut: sc(ShortcutId::SelectNextOccurrence),
            action: PaletteAction::SelectNextOccurrence,
        });
        candidates.push(PaletteItem {
            category: "EDITOR",
            title: "Jump to Matching Bracket / Quote".to_string(),
            subtitle: "Move caret to matching (), [], {}, '', or \"\" delimiter".to_string(),
            shortcut: sc(ShortcutId::JumpToMatchingBracket),
            action: PaletteAction::JumpToMatchingBracket,
        });
        candidates.push(PaletteItem {
            category: "EDITOR",
            title: "Fold All SQL Regions".to_string(),
            subtitle: "Collapse all multi-line CTEs, subqueries, CASE blocks, and statements"
                .to_string(),
            shortcut: sc(ShortcutId::FoldAll),
            action: PaletteAction::FoldAll,
        });
        candidates.push(PaletteItem {
            category: "EDITOR",
            title: "Unfold All SQL Regions".to_string(),
            subtitle: "Expand every folded SQL block in the active console".to_string(),
            shortcut: sc(ShortcutId::UnfoldAll),
            action: PaletteAction::UnfoldAll,
        });
        candidates.push(PaletteItem {
            category: "EDITOR",
            title: "Toggle Fold at Caret".to_string(),
            subtitle: "Fold or unfold the SQL block enclosing the current line".to_string(),
            shortcut: sc(ShortcutId::ToggleFold),
            action: PaletteAction::ToggleFold,
        });
        candidates.push(PaletteItem {
            category: "REFACTOR",
            title: "Expand SELECT * to Explicit Columns".to_string(),
            subtitle: "Replace SELECT * with schema-resolved column names".to_string(),
            shortcut: sc(ShortcutId::ExpandSelectStar),
            action: PaletteAction::ExpandSelectStar,
        });
        candidates.push(PaletteItem {
            category: "REFACTOR",
            title: "Qualify Column Names with Table Alias".to_string(),
            subtitle: "Prefix unqualified SELECT columns with table/alias names".to_string(),
            shortcut: sc(ShortcutId::QualifyColumns),
            action: PaletteAction::QualifyColumns,
        });
        candidates.push(PaletteItem {
            category: "REFACTOR",
            title: "Extract Subquery into CTE (WITH ...)".to_string(),
            subtitle: "Refactor FROM (SELECT ...) into a clean CTE".to_string(),
            shortcut: sc(ShortcutId::ExtractCte),
            action: PaletteAction::ExtractCte,
        });
        candidates.push(PaletteItem {
            category: "DIFF",
            title: "Data Compare (Row-Level Diff & Sync SQL)".to_string(),
            subtitle: "Compare two result sets row-by-row and generate sync SQL".to_string(),
            shortcut: sc(ShortcutId::OpenDataCompare),
            action: PaletteAction::OpenDataCompare,
        });
        candidates.push(PaletteItem {
            category: "SEARCH",
            title: "Find in Database (Tables, Columns, Routines)".to_string(),
            subtitle: "Search across all database objects in active connection".to_string(),
            shortcut: sc(ShortcutId::OpenDbSearch),
            action: PaletteAction::OpenDbSearch,
        });
        candidates.push(PaletteItem {
            category: "VIEW",
            title: "Toggle Sidebar Visibility".to_string(),
            subtitle: "Show or hide the left Connections & Schema Explorer".to_string(),
            shortcut: sc(ShortcutId::ToggleSidebar),
            action: PaletteAction::ToggleSidebar,
        });
        candidates.push(PaletteItem {
            category: "VIEW",
            title: "Toggle Results Pane Position (Bottom / Right)".to_string(),
            subtitle: "Dock results below editor or side-by-side on ultrawide monitors".to_string(),
            shortcut: sc(ShortcutId::ToggleResultsLayout),
            action: PaletteAction::ToggleResultsLayout,
        });
        candidates.push(PaletteItem {
            category: "VIEW",
            title: "Toggle Transpose Results Grid".to_string(),
            subtitle: "Pivot rows and columns for wide tables".to_string(),
            shortcut: sc(ShortcutId::ToggleTranspose),
            action: PaletteAction::ToggleTranspose,
        });
        candidates.push(PaletteItem {
            category: "VISUAL",
            title: "Toggle GPU Charts View (Bar / Line / Scatter)".to_string(),
            subtitle: "Visualize numeric query results as interactive charts & export SVG"
                .to_string(),
            shortcut: sc(ShortcutId::ToggleChartView),
            action: PaletteAction::ToggleChartView,
        });
        candidates.push(PaletteItem {
            category: "SERVER",
            title: "Live Server Session & Lock Monitor".to_string(),
            subtitle:
                "Inspect active database sessions (pg_stat_activity / PROCESSLIST) and kill queries"
                    .to_string(),
            shortcut: sc(ShortcutId::OpenSessionMonitor),
            action: PaletteAction::OpenSessionMonitor,
        });
        candidates.push(PaletteItem {
            category: "AI",
            title: "AI SQL Assistant (Opt-In Local Ollama / BYO Key)".to_string(),
            subtitle: "Generate or optimize SQL using schema-only context (zero telemetry)"
                .to_string(),
            shortcut: sc(ShortcutId::OpenAiAssistant),
            action: PaletteAction::OpenAiAssistant,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Format SQL Query".to_string(),
            subtitle: "Uppercase keywords and align SQL clauses".to_string(),
            shortcut: sc(ShortcutId::FormatSql),
            action: PaletteAction::FormatSql,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Review SQL Diff & Commit Edits".to_string(),
            subtitle: "Preview pending UPDATE/DELETE/INSERT SQL transaction".to_string(),
            shortcut: sc(ShortcutId::OpenDiffPreview),
            action: PaletteAction::OpenDiffPreview,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Insert New Row into Active Table".to_string(),
            subtitle: "Stage a new INSERT statement for the current table".to_string(),
            shortcut: sc(ShortcutId::OpenInsertRow),
            action: PaletteAction::OpenInsertRow,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Toggle Cell Inspector Drawer".to_string(),
            subtitle: "Inspect & edit selected cell value, JSON, or bytes".to_string(),
            shortcut: sc(ShortcutId::ToggleInspector),
            action: PaletteAction::ToggleInspector,
        });
        candidates.push(PaletteItem {
            category: "EXPORT",
            title: "Download / Export Results Dialog".to_string(),
            subtitle: "Export all or selected cells with live preview (CSV, JSON, SQL, MD)"
                .to_string(),
            shortcut: sc(ShortcutId::OpenExportDialog),
            action: PaletteAction::OpenExportDialog,
        });
        candidates.push(PaletteItem {
            category: "EXPORT",
            title: "Copy Selected Results (Active Format)".to_string(),
            subtitle: "Copy selected rows/columns using the chosen copy extractor format"
                .to_string(),
            shortcut: sc(ShortcutId::Copy),
            action: PaletteAction::CopySelection,
        });
        candidates.push(PaletteItem {
            category: "EXPORT",
            title: "Export Results to CSV File".to_string(),
            subtitle: "Save active query results as .csv".to_string(),
            shortcut: sc(ShortcutId::ExportCsv),
            action: PaletteAction::ExportFile(ExportFormat::Csv),
        });
        candidates.push(PaletteItem {
            category: "EXPORT",
            title: "Export Results to JSONL File".to_string(),
            subtitle: "Save active query results as newline-delimited JSON".to_string(),
            shortcut: sc(ShortcutId::ExportJsonl),
            action: PaletteAction::ExportFile(ExportFormat::Jsonl),
        });
        candidates.push(PaletteItem {
            category: "EXPORT",
            title: "Export Results to SQL INSERT File".to_string(),
            subtitle: "Save active query results as SQL INSERT statements".to_string(),
            shortcut: sc(ShortcutId::ExportSql),
            action: PaletteAction::ExportFile(ExportFormat::SqlInserts),
        });
        candidates.push(PaletteItem {
            category: "EXPORT",
            title: "Export Results to Markdown File".to_string(),
            subtitle: "Save active query results as a Markdown table".to_string(),
            shortcut: sc(ShortcutId::ExportMarkdown),
            action: PaletteAction::ExportFile(ExportFormat::Markdown),
        });
        candidates.push(PaletteItem {
            category: "IMPORT",
            title: "Import CSV into Active Table".to_string(),
            subtitle: "Bulk-insert rows from a .csv file in one transaction".to_string(),
            shortcut: sc(ShortcutId::ImportCsv),
            action: PaletteAction::ImportCsv,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Save SQL Script".to_string(),
            subtitle: "Save current tab to a .sql file".to_string(),
            shortcut: sc(ShortcutId::SaveScript),
            action: PaletteAction::SaveScript,
        });
        candidates.push(PaletteItem {
            category: "IMPORT",
            title: "Import / Export Connections (JSON & DataGrip)".to_string(),
            subtitle: "Export/import connections via file or clipboard, or import from DataGrip"
                .to_string(),
            shortcut: sc(ShortcutId::OpenTransferConnections),
            action: PaletteAction::OpenTransferConnections,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "New Scratch File".to_string(),
            subtitle:
                "Create a scratch file with auto-detect or chosen language & syntax highlight"
                    .to_string(),
            shortcut: sc(ShortcutId::NewScratchFile),
            action: PaletteAction::NewScratchFile,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "New Database Connection".to_string(),
            subtitle: "Connect to PostgreSQL (TLS/SSH), Oracle, MySQL, MSSQL, or SQLite"
                .to_string(),
            shortcut: sc(ShortcutId::ToggleConnect),
            action: PaletteAction::ToggleConnect,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Refresh Database Schema".to_string(),
            subtitle: "Reload schemas, tables, views, and columns".to_string(),
            shortcut: sc(ShortcutId::RefreshSchema),
            action: PaletteAction::RefreshSchema,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Reconnect Active Database".to_string(),
            subtitle: "Reset TCP/TLS/SSH tunnel and reconnect".to_string(),
            shortcut: sc(ShortcutId::ReconnectActive),
            action: PaletteAction::ReconnectActive,
        });
        candidates.push(PaletteItem {
            category: "ACTION",
            title: "Open Query History".to_string(),
            subtitle: "Browse and filter past SQL executions".to_string(),
            shortcut: sc(ShortcutId::ShowHistory),
            action: PaletteAction::ShowHistory,
        });
        candidates.push(PaletteItem {
            category: "SETTINGS",
            title: "Open Settings".to_string(),
            subtitle: "Configure UI theme, shortcuts, SQL scripts folder, and row limits"
                .to_string(),
            shortcut: sc(ShortcutId::OpenSettings),
            action: PaletteAction::OpenSettings,
        });
        candidates.push(PaletteItem {
            category: "THEME",
            title: "Cycle UI Theme Preset".to_string(),
            subtitle: "Switch between Dark, Darcula, Tokyo Night, Catppuccin, Light".to_string(),
            shortcut: sc(ShortcutId::ToggleTheme),
            action: PaletteAction::ToggleTheme,
        });
        for &theme_preset in ThemePreset::ALL {
            candidates.push(PaletteItem {
                category: "THEME",
                title: format!("Theme: {}", theme_preset.label()),
                subtitle: format!("Apply {} color palette", theme_preset.label()),
                shortcut: None,
                action: PaletteAction::SetTheme(theme_preset),
            });
        }
        for (theme_id, theme_name) in custom_themes {
            candidates.push(PaletteItem {
                category: "THEME",
                title: format!("Custom Theme: {theme_name}"),
                subtitle: "Apply custom JSON theme".to_string(),
                shortcut: None,
                action: PaletteAction::ApplyCustomTheme(theme_id.clone()),
            });
        }
    }

    // Open Tabs
    if matches!(tab, PaletteTab::All | PaletteTab::Objects) {
        for (tid, title, subtitle) in open_tabs {
            candidates.push(PaletteItem {
                category: "TAB",
                title: title.clone(),
                subtitle: subtitle.clone(),
                shortcut: None,
                action: PaletteAction::SwitchTab(*tid),
            });
        }
    }

    // Connections
    if matches!(tab, PaletteTab::All | PaletteTab::Connections) {
        for cfg in connections {
            candidates.push(PaletteItem {
                category: "CONN",
                title: cfg.name.clone(),
                subtitle: cfg.subtitle(),
                shortcut: None,
                action: PaletteAction::SwitchConnection(cfg.id),
            });
        }
    }

    // Tables, Views & Saved Scripts
    if matches!(tab, PaletteTab::All | PaletteTab::Objects) {
        for schema in schemas {
            for table in &schema.tables {
                let cols_preview: String = table
                    .columns
                    .iter()
                    .take(4)
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                candidates.push(PaletteItem {
                    category: table.kind.badge(),
                    title: table.qualified_name(),
                    subtitle: if cols_preview.is_empty() {
                        format!("Preview {}", table.name)
                    } else {
                        format!("Columns: {cols_preview}")
                    },
                    shortcut: None,
                    action: PaletteAction::PreviewTable(table.clone()),
                });
            }
            for routine in &schema.routines {
                candidates.push(PaletteItem {
                    category: "FUNC",
                    title: if schema.name.is_empty() {
                        routine.name.clone()
                    } else {
                        format!("{}.{}", schema.name, routine.name)
                    },
                    subtitle: routine.kind.clone(),
                    shortcut: None,
                    action: PaletteAction::OpenRoutineDdl {
                        schema: schema.name.clone(),
                        name: routine.name.clone(),
                        kind: routine.kind.clone(),
                    },
                });
            }
            for seq in &schema.sequences {
                candidates.push(PaletteItem {
                    category: "SEQ",
                    title: if schema.name.is_empty() {
                        seq.name.clone()
                    } else {
                        format!("{}.{}", schema.name, seq.name)
                    },
                    subtitle: "Sequence".to_string(),
                    shortcut: None,
                    action: PaletteAction::OpenSequenceDdl {
                        schema: schema.name.clone(),
                        name: seq.name.clone(),
                    },
                });
            }
        }

        for script in scripts {
            candidates.push(PaletteItem {
                category: "SCRIPT",
                title: script.name.clone(),
                subtitle: script.path.display().to_string(),
                shortcut: None,
                action: PaletteAction::OpenScript(script.path.clone()),
            });
        }

        for scratch in scratches {
            candidates.push(PaletteItem {
                category: "SCRATCH",
                title: scratch.name.clone(),
                subtitle: scratch.path.display().to_string(),
                shortcut: None,
                action: PaletteAction::OpenScratch(scratch.path.clone()),
            });
        }

        for snippet in snippets {
            let subtitle = if snippet.tags.trim().is_empty() {
                snippet.sql.lines().next().unwrap_or("").trim().to_string()
            } else {
                format!("tags: {}", snippet.tags.trim())
            };
            candidates.push(PaletteItem {
                category: "SNIPPET",
                title: snippet.title.clone(),
                subtitle,
                shortcut: None,
                action: PaletteAction::InsertSnippet(snippet.sql.clone()),
            });
        }
    }

    let mru_boost = |title: &str| -> i32 {
        recent_titles
            .iter()
            .position(|r| r == title)
            .map(|idx| (18 - idx as i32).max(7))
            .unwrap_or(0)
    };

    let trimmed = query.trim();
    if trimmed.is_empty() {
        return match tab {
            PaletteTab::All => {
                // Balance empty-query All tab across recent, actions, connections, and objects
                let mut out = Vec::with_capacity(60);
                let mut used = std::collections::HashSet::new();
                for rtitle in recent_titles {
                    if let Some(found) = candidates.iter().find(|i| &i.title == rtitle)
                        && used.insert(found.title.clone())
                    {
                        out.push(found.clone());
                    }
                }
                let mut action_n = 0usize;
                let mut conn_n = 0usize;
                let mut obj_n = 0usize;
                for item in candidates {
                    if used.contains(&item.title) {
                        continue;
                    }
                    let take = match item.category {
                        "CONN" if conn_n < 16 => {
                            conn_n += 1;
                            true
                        }
                        "TBL" | "TABLE" | "VIEW" | "MVIEW" | "SCRIPT" | "SCRATCH" | "TAB"
                        | "FUNC" | "SEQ"
                            if obj_n < 20 =>
                        {
                            obj_n += 1;
                            true
                        }
                        "CONN" | "TBL" | "TABLE" | "VIEW" | "MVIEW" | "SCRIPT" | "SCRATCH"
                        | "TAB" | "FUNC" | "SEQ" => false,
                        _ if action_n < 24 => {
                            action_n += 1;
                            true
                        }
                        _ => false,
                    };
                    if take {
                        used.insert(item.title.clone());
                        out.push(item);
                    }
                    if out.len() >= 60 {
                        break;
                    }
                }
                out
            }
            PaletteTab::Actions | PaletteTab::Connections | PaletteTab::Objects => candidates,
        };
    }

    let mut scored: Vec<(i32, PaletteItem)> = candidates
        .into_iter()
        .filter_map(|item| {
            let title_score = fuzzy_score(trimmed, &item.title);
            let sub_score = fuzzy_score(trimmed, &item.subtitle).map(|s| s - 8);
            let cat_score = fuzzy_score(trimmed, item.category).map(|s| s - 12);
            let best = [title_score, sub_score, cat_score]
                .into_iter()
                .flatten()
                .max()?;
            Some((best + mru_boost(&item.title), item))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
    scored
        .into_iter()
        .take(if tab == PaletteTab::All { 40 } else { 80 })
        .map(|(_, item)| item)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opengrip_core::{ColumnInfo, TableKind};
    use std::prelude::v1::test;

    fn sample_schemas() -> Vec<SchemaInfo> {
        vec![SchemaInfo {
            name: "public".into(),
            tables: vec![
                TableInfo {
                    schema: "public".into(),
                    name: "users".into(),
                    kind: TableKind::Table,
                    columns: vec![
                        ColumnInfo {
                            name: "id".into(),
                            data_type: "bigint".into(),
                            nullable: false,
                            is_primary_key: true,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                        ColumnInfo {
                            name: "email".into(),
                            data_type: "text".into(),
                            nullable: false,
                            is_primary_key: false,
                            default_value: None,
                            comment: None,
                            enum_values: Vec::new(),
                        },
                    ],
                    foreign_keys: Vec::new(),
                    indexes: Vec::new(),
                    triggers: Vec::new(),
                    row_estimate: Some(100),
                    comment: None,
                    check_constraints: Vec::new(),
                },
                TableInfo {
                    schema: "public".into(),
                    name: "empty_view".into(),
                    kind: TableKind::View,
                    columns: Vec::new(),
                    foreign_keys: Vec::new(),
                    indexes: Vec::new(),
                    triggers: Vec::new(),
                    row_estimate: None,
                    comment: None,
                    check_constraints: Vec::new(),
                },
            ]
            .into(),
            routines: Vec::new().into(),
            sequences: Vec::new().into(),
        }]
    }

    #[test]
    fn export_format_extensions_and_labels() {
        assert_eq!(ExportFormat::Csv.extension(), "csv");
        assert_eq!(ExportFormat::Csv.label(), "CSV");
        assert_eq!(ExportFormat::Jsonl.extension(), "jsonl");
        assert_eq!(ExportFormat::Jsonl.label(), "JSONL");
        assert_eq!(ExportFormat::SqlInserts.extension(), "sql");
        assert_eq!(ExportFormat::SqlInserts.label(), "SQL INSERTs");
        assert_eq!(ExportFormat::Markdown.extension(), "md");
        assert_eq!(ExportFormat::Markdown.label(), "Markdown");
    }

    #[test]
    fn build_palette_items_filters_tabs_and_respects_custom_shortcuts() {
        let conns = vec![
            ConnectionConfig::demo_sqlite(),
            ConnectionConfig::postgres("Prod Analytics", "db.local", 5432, "analytics", "u", "p"),
        ];
        let schemas = sample_schemas();
        let scripts = vec![SavedScript {
            name: "daily_kpis.sql".into(),
            path: PathBuf::from("/tmp/daily_kpis.sql"),
        }];
        let mut overrides = CustomKeybindings::new();
        overrides.insert(
            ShortcutId::OpenErDiagram.id().to_string(),
            "cmd-shift-e".to_string(),
        );

        // Connections tab shows only connections
        let conn_items = build_palette_items_for_tab(
            "",
            PaletteTab::Connections,
            &conns,
            &schemas,
            &scripts,
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert_eq!(conn_items.len(), 2);
        assert!(conn_items.iter().all(|i| i.category == "CONN"));

        // Actions tab shows all actions without 24-item truncation, and reflects custom override
        let action_items = build_palette_items_for_tab(
            "",
            PaletteTab::Actions,
            &conns,
            &schemas,
            &scripts,
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert!(action_items.len() > 35);
        assert!(
            action_items
                .iter()
                .all(|i| i.category != "CONN" && i.category != "SCRIPT")
        );
        let er = action_items
            .iter()
            .find(|i| matches!(i.action, PaletteAction::OpenErDiagram))
            .expect("ER diagram action present");
        assert_eq!(er.shortcut.as_deref(), Some("⇧⌘E"));

        // Objects tab shows tables, views, and scripts only
        let obj_items = build_palette_items_for_tab(
            "",
            PaletteTab::Objects,
            &conns,
            &schemas,
            &scripts,
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert_eq!(obj_items.len(), 3);
        assert!(obj_items.iter().any(|i| i.title == "public.users"));
        assert!(obj_items.iter().any(|i| i.title == "daily_kpis.sql"));

        // Fuzzy query works on All tab
        let matched = build_palette_items("daily_kpis", &conns, &schemas, &scripts);
        assert!(matched.iter().any(|i| i.title == "daily_kpis.sql"));
    }

    #[test]
    fn palette_tab_cycles_forward_and_backward() {
        assert_eq!(PaletteTab::All.next(), PaletteTab::Actions);
        assert_eq!(PaletteTab::Actions.next(), PaletteTab::Connections);
        assert_eq!(PaletteTab::Connections.next(), PaletteTab::Objects);
        assert_eq!(PaletteTab::Objects.next(), PaletteTab::All);
        assert_eq!(PaletteTab::All.prev(), PaletteTab::Objects);
        assert_eq!(PaletteTab::Objects.prev(), PaletteTab::Connections);
    }

    #[test]
    fn palette_balances_all_tab_indexes_extended_objects_and_boosts_mru() {
        let schemas = sample_schemas();
        let scripts = vec![SavedScript {
            name: "daily_kpis.sql".into(),
            path: PathBuf::from("/tmp/daily_kpis.sql"),
        }];
        let scratches = vec![SavedScript {
            name: "scratch_1.json".into(),
            path: PathBuf::from("/tmp/scratch_1.json"),
        }];
        let tab_id = Uuid::new_v4();
        let open_tabs = vec![(tab_id, "console-9.sql".into(), "Open tab".into())];
        let custom_themes = vec![("nord".into(), "Nord Frost".into())];
        let conns = vec![ConnectionConfig::sqlite_file("Prod", "/tmp/prod.db")];
        let recent = vec!["console-9.sql".to_string(), "Prod".to_string()];
        let overrides = CustomKeybindings::new();

        let snippets = vec![SavedSnippet {
            id: Uuid::new_v4(),
            title: "Active Users Query".into(),
            folder: None,
            tags: "users,analytics".into(),
            engine: Some("postgres".into()),
            sql: "SELECT * FROM users WHERE active = true;".into(),
            updated_at: String::new(),
        }];

        // Empty query on All balances recent items, actions, connections, and objects
        let all = build_palette_items_for_tab_ext(
            "",
            PaletteTab::All,
            &conns,
            &schemas,
            &scripts,
            &scratches,
            &snippets,
            &open_tabs,
            &custom_themes,
            &recent,
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert_eq!(all[0].title, "console-9.sql");
        assert_eq!(all[1].title, "Prod");
        assert!(all.iter().any(|i| i.category == "CONN"));
        assert!(all.iter().any(|i| i.title == "public.users"));
        assert!(all.iter().any(|i| i.title == "scratch_1.json"));

        // Filtered query indexes custom themes, snippets, and applies MRU boost
        let theme_hits = build_palette_items_for_tab_ext(
            "Nord",
            PaletteTab::All,
            &conns,
            &schemas,
            &scripts,
            &scratches,
            &snippets,
            &open_tabs,
            &custom_themes,
            &recent,
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert!(
            theme_hits
                .iter()
                .any(|i| i.title == "Custom Theme: Nord Frost")
        );

        let snippet_hits = build_palette_items_for_tab_ext(
            "Active Users",
            PaletteTab::All,
            &conns,
            &schemas,
            &scripts,
            &scratches,
            &snippets,
            &open_tabs,
            &custom_themes,
            &recent,
            KeymapPreset::Native,
            Platform::MacOs,
            &overrides,
        );
        assert!(snippet_hits.iter().any(|i| {
            i.category == "SNIPPET" && matches!(&i.action, PaletteAction::InsertSnippet(_))
        }));
    }
}
