use crate::assets::{UiIcon, render_ui_icon};
use crate::themes::DataGripTokens;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;

/// Compact JetBrains New UI hover tooltip with optional macOS keyboard shortcut pill.
pub struct JbTooltip {
    label: SharedString,
    shortcut: Option<SharedString>,
}

impl JbTooltip {
    pub fn build(
        label: impl Into<SharedString>,
        shortcut: Option<&'static str>,
        cx: &mut App,
    ) -> AnyView {
        let label = label.into();
        let shortcut = shortcut.map(SharedString::from);
        cx.new(|_| Self { label, shortcut }).into()
    }
}

impl Render for JbTooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .px_2()
            .py_1()
            .gap_1p5()
            .items_center()
            .rounded_md()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().popover_foreground)
                    .child(self.label.clone()),
            )
            .when_some(self.shortcut.clone(), |row, sc| {
                row.child(
                    div()
                        .px_1()
                        .py_0p5()
                        .rounded_sm()
                        .bg(cx.theme().secondary)
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_size(px(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().muted_foreground)
                        .child(sc),
                )
            })
    }
}

/// Crisp JetBrains New UI 24x24 flat icon button (transparent at rest, subtle hover fill,
/// rounded-md corners, optional `#2E436E` active pill, and native hover tooltip with shortcut).
pub fn jb_icon_btn(
    id: impl Into<ElementId>,
    icon: UiIcon,
    icon_size: f32,
    active: bool,
    tint: Option<Hsla>,
    tooltip: &'static str,
    shortcut: Option<&'static str>,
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
        .tooltip(move |_window, cx| JbTooltip::build(tooltip, shortcut, cx))
        .child(render_ui_icon(icon, icon_size, icon_color))
}

/// 30x30 vertical Tool Window Rail icon button (JetBrains New UI left/right rail) with tooltip.
pub fn jb_rail_btn(
    id: impl Into<ElementId>,
    icon: UiIcon,
    active: bool,
    tooltip: &'static str,
    shortcut: Option<&'static str>,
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
        .tooltip(move |_window, cx| JbTooltip::build(tooltip, shortcut, cx))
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

/// 1px full-height subtle vertical divider between DataGrip editor/result tabs.
pub fn jb_tab_divider(cx: &App) -> Div {
    div()
        .w(px(1.))
        .h(px(18.))
        .bg(cx.theme().border)
        .opacity(0.65)
        .flex_shrink_0()
}

/// Compact GPU-animated spinning loader pill for connection and database switches.
pub fn jb_loader_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> impl IntoElement {
    let primary = cx.theme().primary;
    let id = id.into();
    h_flex()
        .px_2()
        .py_0p5()
        .gap_1p5()
        .items_center()
        .rounded_md()
        .bg(primary.opacity(0.14))
        .border_1()
        .border_color(primary.opacity(0.35))
        .child(
            svg()
                .path(UiIcon::Refresh.path())
                .size(px(11.))
                .text_color(primary)
                .flex_shrink_0()
                .with_animation(
                    id,
                    Animation::new(Duration::from_millis(850)).repeat(),
                    |icon, delta| {
                        icon.with_transformation(Transformation::rotate(percentage(delta)))
                    },
                ),
        )
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(primary)
                .child(label.into()),
        )
}

/// Authentic macOS traffic-light red close button (`12×12` circle `#FF5F57` with `#E0443E` ring
/// and crisp dark `×` glyph on hover, matching native macOS sheets and dialogs).
pub fn macos_dialog_close_btn(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .group("macos-close-dot")
        .w(px(12.))
        .h(px(12.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .cursor_pointer()
        .bg(rgb(0xff5f57))
        .border_1()
        .border_color(rgb(0xe0443e))
        .hover(|s| s.bg(rgb(0xff3b30)))
        .active(|s| s.bg(rgb(0xd93025)))
        .child(
            div()
                .text_size(px(9.))
                .line_height(px(9.))
                .font_weight(FontWeight::BOLD)
                .text_color(hsla(0., 0., 0., 0.))
                .group_hover("macos-close-dot", |s| s.text_color(rgb(0x4d0000)))
                .child("×"),
        )
}
