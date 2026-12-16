use crate::fuzzy::fuzzy_score;
use crate::keymap::{KeymapPreset, Platform, ShortcutId, shortcut_label};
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
    build_palette_items_for_keymap(
        query,
        connections,
        schemas,
        scripts,
        KeymapPreset::Native,
        Platform::current(),
    )
}

pub fn build_palette_items_for_keymap(
    query: &str,
    connections: &[ConnectionConfig],
    schemas: &[SchemaInfo],
    scripts: &[SavedScript],
    preset: KeymapPreset,
    platform: Platform,
) -> Vec<PaletteItem> {
    let sc = |id: ShortcutId| Some(shortcut_label(id, preset, platform));
    let mut candidates = Vec::new();

    // Built-in commands
    candidates.push(PaletteItem {
        category: "ACTION",
        title: "New SQL Console Tab".to_string(),
        subtitle: "Open a new query editor tab".to_string(),
        shortcut: sc(ShortcutId::NewTab),
        action: PaletteAction::NewTab,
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
        title: "Rename SQL Symbol / Alias".to_string(),
        subtitle: "Rename identifier at caret across the active statement or console".to_string(),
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
        shortcut: None,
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
        shortcut: sc(ShortcutId::FormatSql),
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
        shortcut: sc(ShortcutId::Copy),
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
        shortcut: sc(ShortcutId::SaveScript),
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
        shortcut: sc(ShortcutId::OpenSettings),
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

#[cfg(test)]
mod tests {
    use super::{ExportFormat, PaletteAction, build_palette_items};
    use crate::themes::ThemePreset;
    use opengrip_core::{ColumnInfo, ConnectionConfig, SchemaInfo, TableInfo, TableKind};
    use opengrip_storage::SavedScript;
    use std::path::PathBuf;

    fn make_col(name: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.to_string(),
            data_type: "text".to_string(),
            nullable: true,
            is_primary_key: false,
            default_value: None,
            comment: None,
        }
    }

    fn make_table(schema: &str, name: &str, kind: TableKind, cols: &[&str]) -> TableInfo {
        TableInfo {
            schema: schema.to_string(),
            name: name.to_string(),
            kind,
            columns: cols.iter().map(|c| make_col(c)).collect(),
            foreign_keys: vec![],
            indexes: vec![],
            triggers: vec![],
            row_estimate: None,
            comment: None,
        }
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
    fn empty_and_whitespace_query_caps_at_24_builtin_items() {
        let items = build_palette_items("", &[], &[], &[]);
        assert_eq!(items.len(), 24);
        assert!(matches!(items[0].action, PaletteAction::NewTab));
        assert_eq!(
            items[0].shortcut,
            Some(crate::keymap::shortcut_label_current(
                crate::keymap::ShortcutId::NewTab,
                crate::keymap::KeymapPreset::Native
            ))
        );

        let win_dg = super::build_palette_items_for_keymap(
            "Rename SQL Symbol",
            &[],
            &[],
            &[],
            crate::keymap::KeymapPreset::DataGrip,
            crate::keymap::Platform::Other,
        );
        assert!(
            win_dg
                .iter()
                .any(|i| matches!(i.action, PaletteAction::RenameSymbol)
                    && i.shortcut == Some("Shift+F6"))
        );

        let ws_items = build_palette_items("   \t  ", &[], &[], &[]);
        assert_eq!(ws_items.len(), 24);
    }

    #[test]
    fn finds_all_five_themes_connections_tables_views_and_scripts() {
        let conn = ConnectionConfig::sqlite_file("Prod Analytics DB", "/tmp/prod.db");
        let conn_id = conn.id;
        let schemas = vec![SchemaInfo {
            name: "public".to_string(),
            tables: vec![
                make_table(
                    "public",
                    "billing_invoices",
                    TableKind::Table,
                    &[
                        "id",
                        "org_id",
                        "amount",
                        "currency",
                        "created_at",
                        "paid_at",
                    ],
                ),
                make_table("public", "active_users_v", TableKind::View, &[]),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];
        let scripts = vec![SavedScript {
            name: "nightly_cleanup.sql".to_string(),
            path: PathBuf::from("/scripts/nightly_cleanup.sql"),
        }];

        // All 5 ThemePreset variants appear when querying "Theme:"
        let theme_items = build_palette_items("Theme:", &[], &[], &[]);
        let presets: Vec<ThemePreset> = theme_items
            .iter()
            .filter_map(|i| match i.action {
                PaletteAction::SetTheme(p) => Some(p),
                _ => None,
            })
            .collect();
        for &preset in ThemePreset::ALL {
            assert!(
                presets.contains(&preset),
                "missing theme preset {:?} in palette",
                preset
            );
        }

        // Connection lookup
        let conns = [conn];
        let conn_hits = build_palette_items("Prod Analytics DB", &conns, &schemas, &scripts);
        let conn_item = conn_hits
            .iter()
            .find(|i| matches!(i.action, PaletteAction::SwitchConnection(id) if id == conn_id))
            .expect("connection item found");
        assert_eq!(conn_item.category, "CONN");
        assert_eq!(conn_item.title, "Prod Analytics DB");

        // Table with >4 columns truncates preview to first 4 columns
        let tbl_hits = build_palette_items("billing_invoices", &conns, &schemas, &scripts);
        let tbl_item = tbl_hits
            .iter()
            .find(|i| matches!(&i.action, PaletteAction::PreviewTable(t) if t.name == "billing_invoices"))
            .expect("table item found");
        assert_eq!(tbl_item.category, TableKind::Table.badge());
        assert_eq!(tbl_item.title, "public.billing_invoices");
        assert_eq!(tbl_item.subtitle, "Columns: id, org_id, amount, currency");

        // View with 0 columns falls back to "Preview <name>"
        let view_hits = build_palette_items("active_users_v", &conns, &schemas, &scripts);
        let view_item = view_hits
            .iter()
            .find(|i| matches!(&i.action, PaletteAction::PreviewTable(t) if t.name == "active_users_v"))
            .expect("view item found");
        assert_eq!(view_item.category, TableKind::View.badge());
        assert_eq!(view_item.subtitle, "Preview active_users_v");

        // Saved script lookup
        let script_hits = build_palette_items("nightly_cleanup", &conns, &schemas, &scripts);
        let script_item = script_hits
            .iter()
            .find(|i| matches!(&i.action, PaletteAction::OpenScript(p) if p == &PathBuf::from("/scripts/nightly_cleanup.sql")))
            .expect("script item found");
        assert_eq!(script_item.category, "SCRIPT");
        assert_eq!(script_item.subtitle, "/scripts/nightly_cleanup.sql");
    }

    #[test]
    fn scored_query_caps_at_20_and_handles_no_matches() {
        let tables: Vec<TableInfo> = (0..30)
            .map(|i| {
                make_table(
                    "public",
                    &format!("widget_item_{i:02}"),
                    TableKind::Table,
                    &["id"],
                )
            })
            .collect();
        let schemas = vec![SchemaInfo {
            name: "public".to_string(),
            tables: tables.into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let hits = build_palette_items("widget_item", &[], &schemas, &[]);
        assert_eq!(hits.len(), 20);

        let none = build_palette_items("zzzz_definitely_no_match_9999", &[], &schemas, &[]);
        assert!(none.is_empty());
    }

    #[test]
    fn title_subtitle_category_weighting_and_tie_breaks() {
        // Two tables with identical score for "zzz": tie-breaks alphabetically by title
        let schemas = vec![SchemaInfo {
            name: "s".to_string(),
            tables: vec![
                make_table("s", "zzz_b", TableKind::Table, &[]),
                make_table("s", "zzz_a", TableKind::Table, &[]),
                // Table whose subtitle matches "qxz9" via column name (subtitle penalty -8)
                make_table("s", "other_tbl", TableKind::Table, &["qxz9"]),
                // Table whose title matches "qxz9" directly (no penalty)
                make_table("s", "qxz9", TableKind::Table, &[]),
            ]
            .into(),
            routines: vec![].into(),
            sequences: vec![].into(),
        }];

        let tied = build_palette_items("zzz", &[], &schemas, &[]);
        let titles: Vec<&str> = tied.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["s.zzz_a", "s.zzz_b"]);

        // Title match beats subtitle match
        let weighted = build_palette_items("qxz9", &[], &schemas, &[]);
        assert_eq!(weighted.len(), 2);
        assert_eq!(weighted[0].title, "s.qxz9");
        assert_eq!(weighted[1].title, "s.other_tbl");

        // Category match ("SCRIPT") finds scripts even when title/subtitle don't contain "SCRIPT"
        let scripts = vec![SavedScript {
            name: "alpha.sql".to_string(),
            path: PathBuf::from("/tmp/alpha.sql"),
        }];
        let by_cat = build_palette_items("SCRIPT", &[], &[], &scripts);
        assert!(
            by_cat
                .iter()
                .any(|i| matches!(&i.action, PaletteAction::OpenScript(_)))
        );
    }
}
