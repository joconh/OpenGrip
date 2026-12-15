//! A fixed-row-height list that only builds the rows visible in its scroll container.
//!
//! Unlike `uniform_list`, it does not scroll on its own: it reserves the full height inside an
//! ancestor's scroll area (such as the Database Explorer tree) and, at prepaint, builds just the
//! rows that intersect the current content mask.

use gpui_kit::*;
use std::ops::Range;

/// Extra rows built above and below the viewport.
const OVERSCAN: usize = 4;

type RenderRows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

pub struct VirtualRows {
    count: usize,
    row_height: Pixels,
    gap: Pixels,
    render: RenderRows,
}

impl VirtualRows {
    pub fn new(
        count: usize,
        row_height: Pixels,
        gap: Pixels,
        render: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
    ) -> Self {
        Self {
            count,
            row_height,
            gap,
            render: Box::new(render),
        }
    }
}

/// Rows intersecting `view_top..view_bottom` for a list starting at `list_top`.
fn visible_range(
    list_top: f32,
    view_top: f32,
    view_bottom: f32,
    stride: f32,
    count: usize,
) -> Range<usize> {
    if count == 0 || stride <= 0. || view_bottom <= view_top {
        return 0..0;
    }
    let first = ((view_top - list_top) / stride).floor().max(0.) as usize;
    let end = ((view_bottom - list_top) / stride).ceil().max(0.) as usize;
    if end == 0 || first >= count {
        return 0..0;
    }
    first.saturating_sub(OVERSCAN)..(end + OVERSCAN).min(count)
}

impl Element for VirtualRows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let height = self.row_height * self.count + self.gap * self.count.saturating_sub(1);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = height.into();
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mask = window.content_mask().bounds;
        let stride = self.row_height + self.gap;
        let range = visible_range(
            f32::from(bounds.top()),
            f32::from(mask.top()),
            f32::from(mask.bottom()),
            f32::from(stride),
            self.count,
        );
        if range.is_empty() {
            return Vec::new();
        }
        let space = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(self.row_height),
        );
        let mut rows = (self.render)(range.clone(), window, cx);
        for (row, ix) in rows.iter_mut().zip(range) {
            row.layout_as_root(space, window, cx);
            row.prepaint_at(bounds.origin + point(px(0.), stride * ix), window, cx);
        }
        rows
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        rows: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in rows {
            row.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate gpui_kit as gpui;

    use super::{VirtualRows, visible_range};
    use gpui_kit::{
        Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
        StatefulInteractiveElement as _, Styled as _, Window, div, point, px,
    };
    use std::cell::RefCell;
    use std::ops::Range;
    use std::rc::Rc;

    #[test]
    fn visible_range_covers_viewport_plus_overscan() {
        // List at the top of a 260px viewport, 26px per row.
        assert_eq!(visible_range(0., 0., 260., 26., 10_000), 0..14);
        // Scrolled down by 100 rows.
        assert_eq!(visible_range(-2600., 0., 260., 26., 10_000), 96..114);
        // Clamped at the end.
        assert_eq!(visible_range(-2600., 0., 260., 26., 105), 96..105);
    }

    #[test]
    fn visible_range_is_empty_when_list_is_off_screen() {
        assert_eq!(visible_range(500., 0., 260., 26., 100), 0..0);
        assert_eq!(visible_range(-5000., 0., 260., 26., 100), 0..0);
        assert_eq!(visible_range(0., 0., 260., 26., 0), 0..0);
    }

    #[test]
    fn visible_range_handles_degenerate_geometry_and_partial_overlap() {
        // Non-positive stride returns empty range
        assert_eq!(visible_range(0., 0., 260., 0., 100), 0..0);
        assert_eq!(visible_range(0., 0., 260., -10., 100), 0..0);

        // Inverted or zero-height viewport returns empty range
        assert_eq!(visible_range(0., 100., 100., 26., 100), 0..0);
        assert_eq!(visible_range(0., 200., 100., 26., 100), 0..0);

        // Partial overlap where list starts below viewport top (list_top > view_top)
        // Visible slice of list is 0..(260 - 130) = 0..130 => 5 rows, plus OVERSCAN (4) => 0..9
        assert_eq!(visible_range(130., 0., 260., 26., 100), 0..9);

        // Clamped when count is smaller than visible + overscan
        assert_eq!(visible_range(130., 0., 260., 26., 3), 0..3);
    }

    type Log = Rc<RefCell<Vec<Range<usize>>>>;

    /// The explorer's shape in miniature: a scroll area holding one long virtual list.
    struct Tree {
        built: Log,
        scroll: ScrollHandle,
    }

    impl Render for Tree {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let log = self.built.clone();
            div()
                .id("scroll")
                .w(px(300.))
                .h(px(260.))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(VirtualRows::new(
                    10_000,
                    px(24.),
                    px(2.),
                    move |range, _, _| {
                        log.borrow_mut().push(range.clone());
                        range
                            .map(|_| div().w_full().h(px(24.)).into_any_element())
                            .collect()
                    },
                ))
        }
    }

    #[gpui::test]
    fn builds_only_the_rows_scrolled_into_view(cx: &mut gpui::TestAppContext) {
        let built: Log = Default::default();
        let scroll = ScrollHandle::new();
        let (view, cx) = cx.add_window_view({
            let (built, scroll) = (built.clone(), scroll.clone());
            |_, _| Tree { built, scroll }
        });
        cx.run_until_parked();
        assert_eq!(built.borrow().last(), Some(&(0..14)));

        // Scroll down by 100 rows (26px each) and redraw.
        scroll.set_offset(point(px(0.), px(-2600.)));
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(built.borrow().last(), Some(&(96..114)));
    }
}
