mod ai;
mod assets;
mod charts;
mod fuzzy;
mod m1_helpers;
mod palette;
mod results_table;
mod runtime;
mod sql_lsp;
mod tabs;
mod themes;
mod ui_chrome;
mod virtual_rows;
mod visuals;
mod workspace;

use gpui_kit::component::input::language_config::LanguageConfig;
use gpui_kit::component::input::{
    AutoClosingPair, BracketPair, SyntaxContext, set_language_config,
};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use workspace::{
    CancelQuery, CloseTab, CopyConnection, CopyGridSelection, DismissOverlay, DuplicateConnection,
    EditSelectedCell, ExpandSelectStar, ExplainQuery, ExplorerDown, ExplorerEnter, ExplorerLeft,
    ExplorerRight, ExplorerUp, ExtractCte, FormatSql, GoToDefinition, HideApp, HideOtherApps,
    JumpToForeignKey, MinimizeWindow, NewTab, OpenAbout, OpenAiAssistant, OpenDataCompare,
    OpenDbSearch, OpenDumpRestore, OpenErDiagram, OpenGripWorkspace, OpenImportWizard,
    OpenSchemaDiff, OpenSessionMonitor, OpenSettings, OpenTableDesigner, OpenTransfer,
    PaletteConfirm, PaletteDown, PaletteUp, PasteConnection, QualifyColumns, Quit, RefreshSchema,
    RunQuery, RunScript, SaveScript, SelectAllGrid, ShowAllApps, ToggleChartView, ToggleConnect,
    ToggleFullScreen, TogglePalette, ToggleResultsLayout, ToggleSidebar, ToggleTranspose,
    WINDOW_HEIGHT_KEY, WINDOW_WIDTH_KEY, ZoomWindow,
};

fn build_app_menus() -> Vec<Menu> {
    vec![
        Menu {
            name: "OpenGrip".into(),
            items: vec![
                MenuItem::action("About OpenGrip", OpenAbout),
                MenuItem::separator(),
                MenuItem::action("Settings...", OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Hide OpenGrip", HideApp),
                MenuItem::action("Hide Others", HideOtherApps),
                MenuItem::action("Show All", ShowAllApps),
                MenuItem::separator(),
                MenuItem::action("Quit OpenGrip", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New SQL Console", NewTab),
                MenuItem::action("Close Tab", CloseTab),
                MenuItem::separator(),
                MenuItem::action("New Connection...", ToggleConnect),
                MenuItem::action("Import / Export Connections...", OpenTransfer),
                MenuItem::separator(),
                MenuItem::action("Save SQL Script", SaveScript),
            ],
            disabled: false,
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", gpui_kit::component::input::Undo, OsAction::Undo),
                MenuItem::os_action("Redo", gpui_kit::component::input::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", gpui_kit::component::input::Cut, OsAction::Cut),
                MenuItem::os_action("Copy", gpui_kit::component::input::Copy, OsAction::Copy),
                MenuItem::os_action("Paste", gpui_kit::component::input::Paste, OsAction::Paste),
                MenuItem::os_action(
                    "Select All",
                    gpui_kit::component::input::SelectAll,
                    OsAction::SelectAll,
                ),
                MenuItem::separator(),
                MenuItem::action("Format SQL", FormatSql),
                MenuItem::action("Expand SELECT *", ExpandSelectStar),
                MenuItem::action("Qualify Columns", QualifyColumns),
                MenuItem::action("Extract Subquery to CTE", ExtractCte),
                MenuItem::separator(),
                MenuItem::action("Find in Database...", OpenDbSearch),
            ],
            disabled: false,
        },
        Menu {
            name: "Query".into(),
            items: vec![
                MenuItem::action("Run Statement", RunQuery),
                MenuItem::action("Run Full Script", RunScript),
                MenuItem::action("Explain Query Plan", ExplainQuery),
                MenuItem::action("Stop Running Query", CancelQuery),
                MenuItem::separator(),
                MenuItem::action("Refresh Schema", RefreshSchema),
            ],
            disabled: false,
        },
        Menu {
            name: "Tools".into(),
            items: vec![
                MenuItem::action("Visual Table Designer...", OpenTableDesigner),
                MenuItem::action("ER Diagram...", OpenErDiagram),
                MenuItem::action("Schema Diff...", OpenSchemaDiff),
                MenuItem::action("Data Compare...", OpenDataCompare),
                MenuItem::separator(),
                MenuItem::action("Database Dump & Restore...", OpenDumpRestore),
                MenuItem::action("Import Data Wizard...", OpenImportWizard),
                MenuItem::separator(),
                MenuItem::action("Live Session Monitor...", OpenSessionMonitor),
                MenuItem::action("Toggle AI SQL Assistant", OpenAiAssistant),
            ],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Command Palette...", TogglePalette),
                MenuItem::separator(),
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
                MenuItem::action(
                    "Toggle Results Layout (Bottom / Right)",
                    ToggleResultsLayout,
                ),
                MenuItem::action("Toggle GPU Charts View", ToggleChartView),
                MenuItem::action("Toggle Transpose Grid", ToggleTranspose),
            ],
            disabled: false,
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", MinimizeWindow),
                MenuItem::action("Zoom", ZoomWindow),
                MenuItem::separator(),
                MenuItem::action("Toggle Full Screen", ToggleFullScreen),
            ],
            disabled: false,
        },
    ]
}

fn clamp_window_size(width: Option<&str>, height: Option<&str>) -> Size<Pixels> {
    let default_w = 1360.0_f32;
    let default_h = 860.0_f32;
    let w = width
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(960.0, 2560.0))
        .unwrap_or(default_w);
    let h = height
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(640.0, 1600.0))
        .unwrap_or(default_h);
    size(px(w), px(h))
}

fn load_saved_window_size() -> Size<Pixels> {
    let Ok(store) = opengrip_storage::WorkspaceStore::open_default() else {
        return clamp_window_size(None, None);
    };
    let w = store.get_setting(WINDOW_WIDTH_KEY).ok().flatten();
    let h = store.get_setting(WINDOW_HEIGHT_KEY).ok().flatten();
    clamp_window_size(w.as_deref(), h.as_deref())
}

fn configure_sql_editor(cx: &mut App) {
    let sql_config = LanguageConfig::default()
        .brackets([BracketPair::new("(", ")"), BracketPair::new("[", "]")])
        .auto_closing_pairs(
            [
                AutoClosingPair::new("(", ")"),
                AutoClosingPair::new("[", "]"),
                AutoClosingPair::new("'", "'"),
                AutoClosingPair::new("\"", "\""),
            ]
            .into_iter()
            .map(|pair| pair.not_in([SyntaxContext::String, SyntaxContext::Comment])),
        );
    set_language_config("sql", sql_config, cx);
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Collect optional file paths passed on the CLI (e.g. `opengrip data.parquet`).
    let cli_paths: Vec<std::path::PathBuf> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .filter(|p| p.exists())
        .collect();

    // Ensure background Tokio runtime is ready before opening windows.
    let _ = runtime::runtime();

    gpui_kit::application()
        .with_assets(assets::OpenGripAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            configure_sql_editor(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            cx.bind_keys([
                KeyBinding::new("cmd-enter", RunQuery, None),
                KeyBinding::new("cmd-shift-enter", RunScript, None),
                KeyBinding::new("cmd-e", ExplainQuery, None),
                KeyBinding::new("cmd-.", CancelQuery, None),
                KeyBinding::new("cmd-k", TogglePalette, None),
                KeyBinding::new("cmd-b", ToggleSidebar, None),
                KeyBinding::new("cmd-shift-f", OpenDbSearch, None),
                KeyBinding::new("cmd-,", OpenSettings, None),
                KeyBinding::new("cmd-shift-n", ToggleConnect, None),
                KeyBinding::new("cmd-t", NewTab, None),
                KeyBinding::new("cmd-w", CloseTab, None),
                KeyBinding::new("cmd-s", SaveScript, None),
                KeyBinding::new("cmd-alt-l", FormatSql, None),
                KeyBinding::new("cmd-alt-e", ExpandSelectStar, None),
                KeyBinding::new("cmd-alt-q", QualifyColumns, None),
                KeyBinding::new("cmd-alt-c", ExtractCte, None),
                KeyBinding::new("cmd-r", RefreshSchema, None),
                KeyBinding::new("escape", DismissOverlay, None),
                KeyBinding::new("up", PaletteUp, Some("CommandPalette")),
                KeyBinding::new("down", PaletteDown, Some("CommandPalette")),
                KeyBinding::new("enter", PaletteConfirm, Some("CommandPalette")),
                KeyBinding::new("cmd-c", CopyGridSelection, Some("ResultsGrid")),
                KeyBinding::new("cmd-a", SelectAllGrid, Some("ResultsGrid")),
                KeyBinding::new("enter", EditSelectedCell, Some("ResultsGrid")),
                KeyBinding::new("cmd-down", JumpToForeignKey, Some("ResultsGrid")),
                KeyBinding::new("f12", GoToDefinition, None),
                KeyBinding::new("cmd-c", CopyConnection, Some("DatabaseExplorer")),
                KeyBinding::new("cmd-v", PasteConnection, Some("DatabaseExplorer")),
                KeyBinding::new("cmd-d", DuplicateConnection, Some("DatabaseExplorer")),
                KeyBinding::new("up", ExplorerUp, Some("DatabaseExplorer")),
                KeyBinding::new("down", ExplorerDown, Some("DatabaseExplorer")),
                KeyBinding::new("right", ExplorerRight, Some("DatabaseExplorer")),
                KeyBinding::new("left", ExplorerLeft, Some("DatabaseExplorer")),
                KeyBinding::new("enter", ExplorerEnter, Some("DatabaseExplorer")),
                KeyBinding::new("cmd-h", HideApp, None),
                KeyBinding::new("cmd-alt-h", HideOtherApps, None),
                KeyBinding::new("cmd-m", MinimizeWindow, None),
                KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
                KeyBinding::new("cmd-q", Quit, None),
            ]);

            cx.set_menus(build_app_menus());
            cx.on_action(|_: &HideApp, cx: &mut App| cx.hide());
            cx.on_action(|_: &HideOtherApps, cx: &mut App| cx.hide_other_apps());
            cx.on_action(|_: &ShowAllApps, cx: &mut App| cx.unhide_other_apps());
            cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
            cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let initial_size = load_saved_window_size();
            let bounds = Bounds::centered(None, initial_size, cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("OpenGrip")),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.), px(12.))),
                }),
                ..Default::default()
            };

            let startup_paths = cli_paths.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                let workspace = cx.new(|cx| OpenGripWorkspace::new(startup_paths, window, cx));
                let ws_for_close = workspace.clone();
                window.on_window_should_close(cx, move |window, cx| {
                    ws_for_close.update(cx, |ws, cx| {
                        ws.persist_all_consoles(cx);
                        ws.persist_window_size(window.viewport_size());
                        ws.close_open_dialog_window(cx);
                    });
                    true
                });
                workspace
            })
            .expect("Failed to open OpenGrip window");

            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    extern crate gpui_kit as gpui;

    use super::{build_app_menus, clamp_window_size, configure_sql_editor};
    use gpui_kit::component::Rope;
    use gpui_kit::component::highlighter::{HighlightTheme, LanguageRegistry, SyntaxHighlighter};
    use gpui_kit::px;

    #[test]
    fn tree_sitter_sql_highlighter_produces_spans() {
        assert!(
            LanguageRegistry::singleton()
                .language("sql")
                .is_some_and(|cfg| cfg.has_grammar()),
            "SQL tree-sitter grammar must be registered"
        );

        let sql = "SELECT id, name FROM users WHERE active = 1 -- active users\nORDER BY id DESC;";
        let rope = Rope::from(sql);
        let mut highlighter = SyntaxHighlighter::new("sql");
        assert!(highlighter.update(None, &rope, None));

        let theme = HighlightTheme::default_dark();
        let spans = highlighter.styles(&(0..sql.len()), theme.as_ref());
        assert!(
            spans.len() >= 5,
            "Expected multiple SQL syntax highlight spans, got {}",
            spans.len()
        );
    }

    #[test]
    fn build_app_menus_contains_expected_top_level_menus() {
        let menus = build_app_menus();
        let names: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(
            names,
            vec![
                "OpenGrip", "File", "Edit", "Query", "Tools", "View", "Window"
            ]
        );
        for menu in &menus {
            assert!(!menu.disabled, "menu {} should be enabled", menu.name);
            assert!(
                !menu.items.is_empty(),
                "menu {} should have items",
                menu.name
            );
        }
    }

    #[test]
    fn clamp_window_size_applies_defaults_and_bounds() {
        let def = clamp_window_size(None, None);
        assert_eq!(def.width, px(1360.0));
        assert_eq!(def.height, px(860.0));

        let too_small = clamp_window_size(Some("200"), Some("100"));
        assert_eq!(too_small.width, px(960.0));
        assert_eq!(too_small.height, px(640.0));

        let too_large = clamp_window_size(Some("9999"), Some("4000"));
        assert_eq!(too_large.width, px(2560.0));
        assert_eq!(too_large.height, px(1600.0));

        let in_range = clamp_window_size(Some(" 1440.5 "), Some("900"));
        assert_eq!(in_range.width, px(1440.5));
        assert_eq!(in_range.height, px(900.0));

        let invalid = clamp_window_size(Some("not-a-num"), Some("NaN"));
        assert_eq!(invalid.width, px(1360.0));
        assert_eq!(invalid.height, px(860.0));
    }

    #[gpui::test]
    fn configure_sql_editor_registers_sql_language_config(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            configure_sql_editor(cx);
        });
    }
}
