use crate::assets::{UiIcon, render_ui_icon};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use opengrip_core::TableInfo;
use std::path::PathBuf;
use uuid::Uuid;

/// Schema-explorer node type for right-click context menus outside tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerNodeMenuKind {
    Database,
    Schema,
    Column,
    Index,
    Trigger,
    Routine,
    Sequence,
}

/// Single consolidated state enum for all main-window transient context menus & dropdowns.
#[derive(Debug, Clone)]
pub enum ActivePopover {
    EditorContext(Point<Pixels>),
    TabContext(Uuid, Point<Pixels>),
    ResultTabContext(Uuid, usize, Point<Pixels>),
    GridCellContext {
        data_row: usize,
        data_col: usize,
        visual_row: usize,
        pos: Point<Pixels>,
    },
    HistoryContext(i64, Point<Pixels>),
    ConnectionContext(Uuid, Point<Pixels>),
    FolderContext(String, Point<Pixels>),
    SidebarEmptyContext(Point<Pixels>),
    NewExplorerMenu(Point<Pixels>),
    TableContext(TableInfo, Point<Pixels>),
    SchemaNodeContext {
        kind: ExplorerNodeMenuKind,
        schema: String,
        name: String,
        table_name: Option<String>,
        pos: Point<Pixels>,
    },
    ScriptContext {
        path: PathBuf,
        is_scratch: bool,
        pos: Point<Pixels>,
    },
    CopyFormatMenu(Point<Pixels>),
    DatabaseDropdown(Point<Pixels>),
    ConnectionDropdown(Point<Pixels>),
    TabConnectionDropdown(Uuid, Point<Pixels>),
    SchemaDropdown(Point<Pixels>),
    TabSchemaDropdown(Uuid, Point<Pixels>),
    ScratchLangDropdown(Point<Pixels>),
    TabOverflowMenu(Point<Pixels>),
    ResultTabOverflowMenu(Point<Pixels>),
}

/// Clamp a popover's top-left origin inside `viewport` with an 8px safety margin
/// so menus near window edges never clip off-screen.
pub fn clamp_popover_origin(
    pos: Point<Pixels>,
    menu_w: Pixels,
    menu_h: Pixels,
    viewport: Size<Pixels>,
) -> Point<Pixels> {
    let margin = px(8.0);
    let max_x = (viewport.width - menu_w - margin).max(margin);
    let max_y = (viewport.height - menu_h - margin).max(margin);
    point(pos.x.clamp(margin, max_x), pos.y.clamp(margin, max_y))
}

/// Reusable themed container for any viewport-clamped context menu or dropdown.
pub fn popover_card(
    id: impl Into<ElementId>,
    pos: Point<Pixels>,
    menu_w: Pixels,
    est_menu_h: Pixels,
    viewport: Size<Pixels>,
    cx: &App,
) -> Stateful<Div> {
    let origin = clamp_popover_origin(pos, menu_w, est_menu_h, viewport);
    v_flex()
        .id(id)
        .occlude()
        .absolute()
        .left(origin.x)
        .top(origin.y)
        .w(menu_w)
        .max_h((viewport.height - px(16.0)).max(px(120.0)))
        .overflow_y_scroll()
        .py_1()
        .bg(cx.theme().popover)
        .border_1()
        .border_color(cx.theme().border)
        .rounded_md()
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
}

/// Uniform themed menu row with optional leading SVG icon and right-aligned shortcut label.
pub fn popover_item(
    id: impl Into<ElementId>,
    icon: Option<UiIcon>,
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    destructive: bool,
    cx: &App,
) -> Stateful<Div> {
    let fg = if destructive {
        cx.theme().danger
    } else {
        cx.theme().foreground
    };
    let icon_color = if destructive {
        cx.theme().danger
    } else {
        cx.theme().muted_foreground
    };
    let hover_bg = if destructive {
        cx.theme().danger.opacity(0.14)
    } else {
        cx.theme().list_hover
    };
    h_flex()
        .id(id)
        .w_full()
        .px_2p5()
        .py_1p5()
        .gap_2()
        .items_center()
        .justify_between()
        .cursor_pointer()
        .text_xs()
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(match icon {
                    Some(ic) => render_ui_icon(ic, 13.0, icon_color).into_any_element(),
                    None => div().w(px(13.0)).flex_shrink_0().into_any_element(),
                })
                .child(div().truncate().child(label.into())),
        )
        .when_some(shortcut, |row, sc| {
            row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .text_color(cx.theme().muted_foreground)
                    .child(sc),
            )
        })
}

pub fn popover_divider(cx: &App) -> Div {
    div().w_full().h(px(1.0)).my_1().bg(cx.theme().border)
}

pub fn popover_section_header(label: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px_2p5()
        .pt_1()
        .pb_0p5()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::clamp_popover_origin;
    use gpui_kit::{point, px, size};

    #[test]
    fn clamp_popover_origin_keeps_menus_inside_viewport() {
        let vp = size(px(1200.0), px(800.0));
        // Inside bounds -> unchanged
        let inside = clamp_popover_origin(point(px(200.0), px(150.0)), px(220.0), px(300.0), vp);
        assert_eq!(inside, point(px(200.0), px(150.0)));

        // Right/bottom overflow -> clamped to viewport - menu_size - 8
        let overflow = clamp_popover_origin(point(px(1180.0), px(790.0)), px(220.0), px(300.0), vp);
        assert_eq!(overflow, point(px(972.0), px(492.0)));

        // Negative origin -> clamped to 8px margin
        let neg = clamp_popover_origin(point(px(-20.0), px(-10.0)), px(220.0), px(300.0), vp);
        assert_eq!(neg, point(px(8.0), px(8.0)));

        // Menu larger than viewport -> pinned to 8px margin without inverting
        let tiny = size(px(150.0), px(100.0));
        let clamped_tiny =
            clamp_popover_origin(point(px(120.0), px(80.0)), px(220.0), px(300.0), tiny);
        assert_eq!(clamped_tiny, point(px(8.0), px(8.0)));
    }
}
