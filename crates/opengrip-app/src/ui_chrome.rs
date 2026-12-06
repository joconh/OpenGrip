use crate::assets::{UiIcon, render_ui_icon};
use crate::themes::DataGripTokens;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

/// Crisp JetBrains New UI 24x24 flat icon button (transparent at rest, subtle hover fill,
/// rounded-md corners, optional `#2E436E` active pill).
pub fn jb_icon_btn(
    id: impl Into<ElementId>,
    icon: UiIcon,
    icon_size: f32,
    active: bool,
    tint: Option<Hsla>,
    cx: &App,
) -> Stateful<Div> {
    let tokens = DataGripTokens::for_theme(cx);
    let icon_color = tint.unwrap_or_else(|| {
        if active {
            cx.theme().primary
        } else {
            cx.theme().foreground
        }
    });
    h_flex()
        .id(id)
        .w(px(24.))
        .h(px(24.))
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .bg(if active {
            tokens.rail_active_bg
        } else {
            cx.theme().transparent
        })
        .hover(|s| s.bg(cx.theme().list_hover))
        .child(render_ui_icon(icon, icon_size, icon_color))
}

/// 30x30 vertical Tool Window Rail icon button (JetBrains New UI left/right rail).
pub fn jb_rail_btn(
    id: impl Into<ElementId>,
    icon: UiIcon,
    active: bool,
    cx: &App,
) -> Stateful<Div> {
    let tokens = DataGripTokens::for_theme(cx);
    let icon_color = if active {
        cx.theme().primary
    } else {
        cx.theme().muted_foreground
    };
    h_flex()
        .id(id)
        .w(px(30.))
        .h(px(30.))
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .bg(if active {
            tokens.rail_active_bg
        } else {
            cx.theme().transparent
        })
        .hover(|s| s.bg(cx.theme().list_hover))
        .child(render_ui_icon(icon, 16., icon_color))
}

/// 1px vertical hairline divider for JetBrains toolbars.
pub fn jb_hairline_v(cx: &App) -> Div {
    div()
        .w(px(1.))
        .h(px(14.))
        .mx_1()
        .bg(cx.theme().border)
        .flex_shrink_0()
}
