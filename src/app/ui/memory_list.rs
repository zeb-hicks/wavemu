use std::{cell::Cell, ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, ScrollHandle, Style, Window, point, px,
    relative, size,
};

use crate::app::memory::{ROW_HEIGHT, Row};

pub(super) struct MemoryList {
    rows: Rc<Vec<Row>>,
    scroll: ScrollHandle,
    pending_reveal: Rc<Cell<Option<Row>>>,
    render_rows: Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<Div>>,
}

impl MemoryList {
    pub(super) fn new(
        rows: Rc<Vec<Row>>,
        scroll: ScrollHandle,
        pending_reveal: Rc<Cell<Option<Row>>>,
        render_rows: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<Div> + 'static,
    ) -> Self {
        Self {
            rows,
            scroll,
            pending_reveal,
            render_rows: Box::new(render_rows),
        }
    }
}

fn visible_rows(top: f64, bottom: f64, count: usize) -> Range<usize> {
    let height = f64::from(ROW_HEIGHT);
    let start = (top / height).floor().max(0.) as usize;
    let end = (bottom / height).ceil().max(0.) as usize;
    start.min(count)..end.min(count).max(start.min(count))
}

impl Element for MemoryList {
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
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = px(ROW_HEIGHT * self.rows.len() as f32).into();
        style.flex_shrink = 0.;
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let viewport = self.scroll.bounds();
        if viewport.size.height > px(0.)
            && let Some(target) = self.pending_reveal.take()
            && let Some(index) = self.rows.iter().position(|row| *row == target)
        {
            let offset = self.scroll.offset();
            let top = px(index as f32 * ROW_HEIGHT);
            let bottom = top + px(ROW_HEIGHT);
            if top < -offset.y || bottom > -offset.y + viewport.size.height {
                let max = (bounds.size.height - viewport.size.height).max(px(0.));
                let centered =
                    (top + px(ROW_HEIGHT / 2.) - viewport.size.height / 2.).clamp(px(0.), max);
                self.scroll.set_offset(point(offset.x, -centered));
                window.refresh();
            }
        }

        let mask = window.content_mask().bounds;
        let range = visible_rows(
            (mask.top() - bounds.top()).to_f64(),
            (mask.bottom() - bounds.top()).to_f64(),
            self.rows.len(),
        );
        let mut rendered = Vec::with_capacity(range.len());
        for (index, row) in range.clone().zip((self.render_rows)(range, window, cx)) {
            let mut row = row.into_any_element();
            row.layout_as_root(
                size(
                    AvailableSpace::Definite(bounds.size.width),
                    AvailableSpace::Definite(px(ROW_HEIGHT)),
                ),
                window,
                cx,
            );
            row.prepaint_at(
                bounds.origin + point(px(0.), px(index as f32 * ROW_HEIGHT)),
                window,
                cx,
            );
            rendered.push(row);
        }
        rendered
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        rows: &mut Vec<AnyElement>,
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
    use super::visible_rows;

    #[test]
    fn visible_range_handles_partial_rows_and_clamps_to_content() {
        assert_eq!(visible_rows(-10., 25., 10), 0..2);
        assert_eq!(visible_rows(24., 48., 10), 1..2);
        assert_eq!(visible_rows(230., 300., 10), 9..10);
        assert_eq!(visible_rows(300., 400., 10), 10..10);
        assert_eq!(visible_rows(-100., -50., 10), 0..0);
    }
}
