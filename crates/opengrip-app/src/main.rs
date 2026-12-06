mod ai;
mod assets;
mod charts;
mod fuzzy;
mod palette;
mod results_table;
mod runtime;
mod sql_lsp;
mod tabs;
mod themes;
mod visuals;
mod workspace;

use gpui_kit::component::input::language_config::LanguageConfig;
use gpui_kit::component::input::{
    AutoClosingPair, BracketPair, SyntaxContext, set_language_config,
};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use workspace::{
    CancelQuery, CloseTab, CopyGridSelection, DismissOverlay, EditSelectedCell, ExplainQuery,
    FormatSql, NewTab, OpenDbSearch, OpenGripWorkspace, OpenSettings, PaletteConfirm, PaletteDown,
    PaletteUp, Quit, RefreshSchema, RunQuery, RunScript, SaveScript, SelectAllGrid, ToggleConnect,
    TogglePalette, ToggleSidebar,
};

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
                KeyBinding::new("cmd-r", RefreshSchema, None),
                KeyBinding::new("escape", DismissOverlay, None),
                KeyBinding::new("up", PaletteUp, Some("CommandPalette")),
                KeyBinding::new("down", PaletteDown, Some("CommandPalette")),
                KeyBinding::new("enter", PaletteConfirm, Some("CommandPalette")),
                KeyBinding::new("cmd-c", CopyGridSelection, Some("ResultsGrid")),
                KeyBinding::new("cmd-a", SelectAllGrid, Some("ResultsGrid")),
                KeyBinding::new("enter", EditSelectedCell, Some("ResultsGrid")),
                KeyBinding::new("cmd-q", Quit, None),
            ]);

            cx.on_action(|_: &Quit, cx: &mut App| cx.quit());

            let bounds = Bounds::centered(None, size(px(1360.), px(860.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("OpenGrip 0.12")),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };

            let startup_paths = cli_paths.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| OpenGripWorkspace::new(startup_paths, window, cx))
            })
            .expect("Failed to open OpenGrip window");

            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::Rope;
    use gpui_kit::component::highlighter::{HighlightTheme, LanguageRegistry, SyntaxHighlighter};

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
}
