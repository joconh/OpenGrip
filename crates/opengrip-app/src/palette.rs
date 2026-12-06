use crate::fuzzy::fuzzy_score;
use crate::themes::ThemePreset;
use opengrip_core::{ConnectionConfig, SchemaInfo, TableInfo};
use opengrip_storage::SavedScript;
use std::path::PathBuf;
use uuid::Uuid;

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
    NewTab,
    RunScript,
    ExplainQuery,
    FormatSql,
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
    ToggleVimMode,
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
    ToggleTheme,
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub category: &'static str,
    pub title: String,
    pub subtitle: String,
    pub shortcut: Option<&'static str>,
    pub action: PaletteAction,
}

pub fn build_palette_items(
    query: &str,
    connections: &[ConnectionConfig],
    schemas: &[SchemaInfo],
    scripts: &[SavedScript],
) -> Vec<PaletteItem> {
    let mut candidates = Vec::new();

    // Built-in commands
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "New SQL Console Tab".to_string(),
        subtitle: "Open a new query editor tab".to_string(),
        shortcut: Some("⌘T"),
        action: PaletteAction::NewTab,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Run Full SQL Script".to_string(),
        subtitle: "Execute every statement in the active tab".to_string(),
        shortcut: Some("⌘⇧↵"),
        action: PaletteAction::RunScript,
    });
    candidates.push(PaletteItem {
        category: "VISUAL",
        title: "Explain Query Plan (EXPLAIN ANALYZE)".to_string(),
        subtitle: "Profile query plan with flamebars & bottleneck detection".to_string(),
        shortcut: Some("⌘E"),
        action: PaletteAction::ExplainQuery,
    });
    candidates.push(PaletteItem {
        category: "VISUAL",
        title: "Open Interactive ER Diagram".to_string(),
        subtitle: "Visualize schema relationships & export Mermaid / SVG".to_string(),
        shortcut: None,
        action: PaletteAction::OpenErDiagram,
    });
    candidates.push(PaletteItem {
        category: "SCHEMA",
        title: "Compare Schemas & Generate Migration SQL".to_string(),
        subtitle: "Diff two databases and preview ALTER/CREATE migration script".to_string(),
        shortcut: None,
        action: PaletteAction::OpenSchemaDiff,
    });
    candidates.push(PaletteItem {
        category: "SCHEMA",
        title: "Visual Table Designer (CREATE TABLE)".to_string(),
        subtitle: "Design a new table with columns, PK, NOT NULL & live DDL preview".to_string(),
        shortcut: None,
        action: PaletteAction::OpenTableDesigner,
    });
    candidates.push(PaletteItem {
        category: "BACKUP",
        title: "Database Dump & SQL Restore".to_string(),
        subtitle: "Export full schema + data SQL dump or restore from a .sql file".to_string(),
        shortcut: None,
        action: PaletteAction::OpenDumpRestore,
    });
    candidates.push(PaletteItem {
        category: "IMPORT",
        title: "Multi-Format Data Import Wizard (CSV / TSV / JSON / JSONL)".to_string(),
        subtitle: "Preview columns, infer CREATE TABLE, and bulk-insert transactionally"
            .to_string(),
        shortcut: None,
        action: PaletteAction::OpenImportWizard,
    });
    candidates.push(PaletteItem {
        category: "SCHEMA",
        title: "Inspect Active Table DDL".to_string(),
        subtitle: "View CREATE TABLE DDL and generate ADD COLUMN statements".to_string(),
        shortcut: None,
        action: PaletteAction::InspectTableDdl,
    });
    candidates.push(PaletteItem {
        category: "REFACTOR",
        title: "Expand SELECT * to Explicit Columns".to_string(),
        subtitle: "Replace SELECT * with schema-resolved column names".to_string(),
        shortcut: None,
        action: PaletteAction::ExpandSelectStar,
    });
    candidates.push(PaletteItem {
        category: "REFACTOR",
        title: "Qualify Column Names with Table Alias".to_string(),
        subtitle: "Prefix unqualified SELECT columns with table/alias names".to_string(),
        shortcut: None,
        action: PaletteAction::QualifyColumns,
    });
    candidates.push(PaletteItem {
        category: "REFACTOR",
        title: "Extract Subquery into CTE (WITH ...)".to_string(),
        subtitle: "Refactor FROM (SELECT ...) into a clean CTE".to_string(),
        shortcut: None,
        action: PaletteAction::ExtractCte,
    });
    candidates.push(PaletteItem {
        category: "DIFF",
        title: "Data Compare (Row-Level Diff & Sync SQL)".to_string(),
        subtitle: "Compare two result sets row-by-row and generate sync SQL".to_string(),
        shortcut: None,
        action: PaletteAction::OpenDataCompare,
    });
    candidates.push(PaletteItem {
        category: "SEARCH",
        title: "Find in Database (Tables, Columns, Routines)".to_string(),
        subtitle: "Search across all database objects in active connection".to_string(),
        shortcut: Some("⌘⇧F"),
        action: PaletteAction::OpenDbSearch,
    });
    candidates.push(PaletteItem {
        category: "VIEW",
        title: "Toggle Sidebar Visibility".to_string(),
        subtitle: "Show or hide the left Connections & Schema Explorer".to_string(),
        shortcut: Some("⌘B"),
        action: PaletteAction::ToggleSidebar,
    });
    candidates.push(PaletteItem {
        category: "VIEW",
        title: "Toggle Results Pane Position (Bottom / Right)".to_string(),
        subtitle: "Dock results below editor or side-by-side on ultrawide monitors".to_string(),
        shortcut: None,
        action: PaletteAction::ToggleResultsLayout,
    });
    candidates.push(PaletteItem {
        category: "VIEW",
        title: "Toggle Transpose Results Grid".to_string(),
        subtitle: "Pivot rows and columns for wide tables".to_string(),
        shortcut: None,
        action: PaletteAction::ToggleTranspose,
    });
    candidates.push(PaletteItem {
        category: "VISUAL",
        title: "Toggle GPU Charts View (Bar / Line / Scatter)".to_string(),
        subtitle: "Visualize numeric query results as interactive charts & export SVG".to_string(),
        shortcut: None,
        action: PaletteAction::ToggleChartView,
    });
    candidates.push(PaletteItem {
        category: "SERVER",
        title: "Live Server Session & Lock Monitor".to_string(),
        subtitle:
            "Inspect active database sessions (pg_stat_activity / PROCESSLIST) and kill queries"
                .to_string(),
        shortcut: None,
        action: PaletteAction::OpenSessionMonitor,
    });
    candidates.push(PaletteItem {
        category: "AI",
        title: "AI SQL Assistant (Opt-In Local Ollama / BYO Key)".to_string(),
        subtitle: "Generate or optimize SQL using schema-only context (zero telemetry)".to_string(),
        shortcut: None,
        action: PaletteAction::OpenAiAssistant,
    });
    candidates.push(PaletteItem {
        category: "EDITOR",
        title: "Toggle Vim Mode Indicator".to_string(),
        subtitle: "Enable/disable Vim modal status indicator in editor & settings".to_string(),
        shortcut: None,
        action: PaletteAction::ToggleVimMode,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Format SQL Query".to_string(),
        subtitle: "Uppercase keywords and align SQL clauses".to_string(),
        shortcut: Some("⌘⌥L"),
        action: PaletteAction::FormatSql,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Review SQL Diff & Commit Edits".to_string(),
        subtitle: "Preview pending UPDATE/DELETE/INSERT SQL transaction".to_string(),
        shortcut: None,
        action: PaletteAction::OpenDiffPreview,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Insert New Row into Active Table".to_string(),
        subtitle: "Stage a new INSERT statement for the current table".to_string(),
        shortcut: None,
        action: PaletteAction::OpenInsertRow,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Toggle Cell Inspector Drawer".to_string(),
        subtitle: "Inspect & edit selected cell value, JSON, or bytes".to_string(),
        shortcut: None,
        action: PaletteAction::ToggleInspector,
    });
    candidates.push(PaletteItem {
        category: "EXPORT",
        title: "Download / Export Results Dialog".to_string(),
        subtitle: "Export all or selected cells with live preview (CSV, JSON, SQL, MD)".to_string(),
        shortcut: None,
        action: PaletteAction::OpenExportDialog,
    });
    candidates.push(PaletteItem {
        category: "EXPORT",
        title: "Copy Selected Results (Active Format)".to_string(),
        subtitle: "Copy selected rows/columns using the chosen copy extractor format".to_string(),
        shortcut: Some("⌘C"),
        action: PaletteAction::CopySelection,
    });
    candidates.push(PaletteItem {
        category: "EXPORT",
        title: "Export Results to CSV File".to_string(),
        subtitle: "Save active query results as .csv".to_string(),
        shortcut: None,
        action: PaletteAction::ExportFile(ExportFormat::Csv),
    });
    candidates.push(PaletteItem {
        category: "EXPORT",
        title: "Export Results to JSONL File".to_string(),
        subtitle: "Save active query results as newline-delimited JSON".to_string(),
        shortcut: None,
        action: PaletteAction::ExportFile(ExportFormat::Jsonl),
    });
    candidates.push(PaletteItem {
        category: "EXPORT",
        title: "Export Results to SQL INSERT File".to_string(),
        subtitle: "Save active query results as SQL INSERT statements".to_string(),
        shortcut: None,
        action: PaletteAction::ExportFile(ExportFormat::SqlInserts),
    });
    candidates.push(PaletteItem {
        category: "EXPORT",
        title: "Export Results to Markdown File".to_string(),
        subtitle: "Save active query results as a Markdown table".to_string(),
        shortcut: None,
        action: PaletteAction::ExportFile(ExportFormat::Markdown),
    });
    candidates.push(PaletteItem {
        category: "IMPORT",
        title: "Import CSV into Active Table".to_string(),
        subtitle: "Bulk-insert rows from a .csv file in one transaction".to_string(),
        shortcut: None,
        action: PaletteAction::ImportCsv,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Save SQL Script".to_string(),
        subtitle: "Save current tab to a .sql file".to_string(),
        shortcut: Some("⌘S"),
        action: PaletteAction::SaveScript,
    });
    candidates.push(PaletteItem {
        category: "IMPORT",
        title: "Import / Export Connections (JSON & DataGrip)".to_string(),
        subtitle: "Export/import connections via file or clipboard, or import from DataGrip"
            .to_string(),
        shortcut: None,
        action: PaletteAction::OpenTransferConnections,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "New Database Connection".to_string(),
        subtitle: "Connect to PostgreSQL (TLS/SSH) or SQLite".to_string(),
        shortcut: Some("⌘⇧N"),
        action: PaletteAction::ToggleConnect,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Refresh Database Schema".to_string(),
        subtitle: "Reload schemas, tables, views, and columns".to_string(),
        shortcut: Some("⌘R"),
        action: PaletteAction::RefreshSchema,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Reconnect Active Database".to_string(),
        subtitle: "Reset TCP/TLS/SSH tunnel and reconnect".to_string(),
        shortcut: None,
        action: PaletteAction::ReconnectActive,
    });
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "Open Query History".to_string(),
        subtitle: "Browse and filter past SQL executions".to_string(),
        shortcut: None,
        action: PaletteAction::ShowHistory,
    });
    candidates.push(PaletteItem {
        category: "SETTINGS",
        title: "Open Settings".to_string(),
        subtitle: "Configure UI theme, SQL scripts folder, and row limits".to_string(),
        shortcut: Some("⌘,"),
        action: PaletteAction::OpenSettings,
    });
    candidates.push(PaletteItem {
        category: "THEME",
        title: "Cycle UI Theme Preset".to_string(),
        subtitle: "Switch between Dark, Darcula, Tokyo Night, Catppuccin, Light".to_string(),
        shortcut: None,
        action: PaletteAction::ToggleTheme,
    });
    for &preset in ThemePreset::ALL {
        candidates.push(PaletteItem {
            category: "THEME",
            title: format!("Theme: {}", preset.label()),
            subtitle: format!("Apply {} color palette", preset.label()),
            shortcut: None,
            action: PaletteAction::SetTheme(preset),
        });
    }

    // Connections
    for cfg in connections {
        candidates.push(PaletteItem {
            category: "CONN",
            title: cfg.name.clone(),
            subtitle: cfg.subtitle(),
            shortcut: None,
            action: PaletteAction::SwitchConnection(cfg.id),
        });
    }

    // Tables & Views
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
    }

    // Saved .sql scripts
    for script in scripts {
        candidates.push(PaletteItem {
            category: "SCRIPT",
            title: script.name.clone(),
            subtitle: script.path.display().to_string(),
            shortcut: None,
            action: PaletteAction::OpenScript(script.path.clone()),
        });
    }

    let trimmed = query.trim();
    if trimmed.is_empty() {
        return candidates.into_iter().take(24).collect();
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
            Some((best, item))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
    scored.into_iter().take(20).map(|(_, item)| item).collect()
}
