mod results_table;
mod runtime;
mod workspace;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use workspace::{CancelQuery, OpenGripWorkspace, Quit, RefreshSchema, RunQuery, ToggleConnect};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Ensure background Tokio runtime is ready before opening windows.
    let _ = runtime::runtime();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            cx.bind_keys([
                KeyBinding::new("cmd-enter", RunQuery, None),
                KeyBinding::new("cmd-.", CancelQuery, None),
                KeyBinding::new("cmd-k", ToggleConnect, None),
                KeyBinding::new("cmd-r", RefreshSchema, None),
                KeyBinding::new("cmd-q", Quit, None),
            ]);

            cx.on_action(|_: &Quit, cx: &mut App| cx.quit());

            let bounds = Bounds::centered(None, size(px(1360.), px(860.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("OpenGrip")),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| OpenGripWorkspace::new(window, cx))
            })
            .expect("Failed to open OpenGrip window");

            cx.activate(true);
        });
}
