//! The code editor with wavemu's own gutter: breakpoint pills, the execution marker,
//! jump arrows and heat bars, painted over the stock editor from its public geometry.

use std::ops::Range;

use gpui_kit::component::Theme;
use gpui_kit::component::input::{
    Editor, EditorState, GutterColumn, InputHitArea, LineDecoration, LineDecorationProvider,
    RopeExt as _,
};
use gpui_kit::{
    App, Bounds, ContentMask, Context, CursorStyle, Half as _, Hitbox, HitboxBehavior, Hsla,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, Path, PathBuilder, Pixels, Point,
    ShapedLine, SharedString, TextAlign, TextRun, Window, canvas, div, fill, point, prelude::*, px,
    relative, size,
};

use crate::app::{HEAT_GUTTER_WIDTH, JUMP_LANE_SPACING, WaveApp};

const PILL_PADDING: Pixels = px(3.);
const INDICATOR_TEXT_SIZE: Pixels = px(10.);

/// Backgrounds behind whole rows.
#[derive(Debug, Default, PartialEq)]
pub(in crate::app) struct RowTints(pub(in crate::app) Vec<(Range<usize>, Hsla)>);

impl LineDecorationProvider for RowTints {
    fn line_decorations(&self, visible: Range<usize>, _: &App) -> Vec<LineDecoration> {
        self.0
            .iter()
            .flat_map(|(rows, color)| {
                (rows.start.max(visible.start)..rows.end.min(visible.end))
                    .map(|row| LineDecoration::new(row).with_background(*color))
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct JumpArrow {
    pub(in crate::app) source: usize,
    pub(in crate::app) target: usize,
    pub(in crate::app) lane: usize,
    pub(in crate::app) color: Hsla,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ExecutionMarker {
    pub(in crate::app) row: usize,
    pub(in crate::app) color: Hsla,
    /// Text shown in place of the line number, and its color.
    pub(in crate::app) text: Option<(SharedString, Hsla)>,
}

/// Where the editor laid out its rows and gutter columns in the current frame.
struct Geometry {
    line_height: Pixels,
    rows: Vec<(usize, Bounds<Pixels>)>,
    numbers: Range<Pixels>,
    arrows_right: Pixels,
}

impl Geometry {
    fn measure(editor: &EditorState) -> Option<Self> {
        let rows: Vec<_> = (0..editor.text().lines_len())
            .filter_map(|row| Some((row, editor.row_bounds(row)?)))
            .collect();
        if rows.is_empty() {
            return None;
        }
        Some(Self {
            line_height: editor.line_height()?,
            rows,
            numbers: column(editor, GutterColumn::LineNumbers)?,
            arrows_right: column(editor, GutterColumn::Decorations)?.end,
        })
    }

    fn row(&self, row: usize) -> Option<Bounds<Pixels>> {
        let ix = self.rows.binary_search_by_key(&row, |(row, _)| *row).ok()?;
        Some(self.rows[ix].1)
    }

    /// The top of a row, extrapolated when it is scrolled out of view. A row hidden
    /// by a fold is placed on the row which shows the fold.
    fn row_top(&self, row: usize) -> Pixels {
        let after = self.rows.partition_point(|(visible, _)| *visible <= row);
        let Some(before) = after.checked_sub(1) else {
            let (first, bounds) = self.rows[0];
            return bounds.top() - self.line_height * (first - row) as f32;
        };
        let (last, bounds) = self.rows[before];
        if last == row || after < self.rows.len() {
            bounds.top()
        } else {
            bounds.bottom() + self.line_height * (row - last - 1) as f32
        }
    }
}

/// The horizontal extent of a gutter column. The editor only answers what a point is
/// over, so its edges are searched for.
fn column(editor: &EditorState, column: GutterColumn) -> Option<Range<Pixels>> {
    let input = editor.input_bounds();
    let y = input.center().y;
    let inside = |x: f32| {
        editor.hit_test(point(px(x), y)).is_some_and(|hit| {
            matches!(hit.area, InputHitArea::Gutter { column: Some(found), .. } if found == column)
        })
    };
    let edge = |mut inner: f32, mut outer: f32| {
        for _ in 0..12 {
            let middle = (inner + outer) / 2.;
            if inside(middle) {
                inner = middle;
            } else {
                outer = middle;
            }
        }
        px(inner)
    };
    let left = f32::from(input.left());
    let steps = f32::from(editor.line_number_width()).ceil() as usize;
    let positions = (0..=steps).map(|step| left + step as f32 + 0.5);
    let first = positions.clone().find(|&x| inside(x))?;
    let last = positions.rev().find(|&x| inside(x))?;
    Some(edge(first, first - 1.)..edge(last, last + 1.))
}

/// A jump arrow placed in the window, from the middle of one row to that of another.
#[derive(Debug)]
pub(in crate::app) struct PlacedArrow {
    pub(in crate::app) source_y: Pixels,
    pub(in crate::app) target_y: Pixels,
    right: Pixels,
    lane: usize,
    color: Hsla,
}

fn arrow_paths(arrow: &PlacedArrow) -> Option<[Path; 2]> {
    let &PlacedArrow {
        source_y,
        target_y,
        right,
        lane,
        ..
    } = arrow;
    let radius = px(JUMP_LANE_SPACING);
    let rail_x = right - radius * 2. - radius * lane as f32;
    let head_x = right - px(6.);

    let mut shaft = PathBuilder::stroke(px(1.5));
    shaft.move_to(point(right, source_y));
    if source_y != target_y {
        let bend = if source_y < target_y { radius } else { -radius };
        shaft.line_to(point(rail_x + radius, source_y));
        shaft.curve_to(point(rail_x, source_y + bend), point(rail_x, source_y));
        shaft.line_to(point(rail_x, target_y - bend));
        shaft.curve_to(point(rail_x + radius, target_y), point(rail_x, target_y));
    }
    shaft.line_to(point(head_x, target_y));

    let mut head = PathBuilder::fill();
    head.move_to(point(right, target_y));
    head.line_to(point(head_x, target_y - px(3.)));
    head.line_to(point(head_x, target_y + px(3.)));
    head.close();
    Some([shaft.build().ok()?, head.build().ok()?])
}

fn indicator_path(bounds: Bounds<Pixels>) -> Option<Path> {
    let middle = bounds.center().y;
    let mut path = PathBuilder::fill();
    path.move_to(point(bounds.left() - px(6.), bounds.top()));
    path.line_to(point(bounds.right() - px(1.), bounds.top()));
    path.line_to(point(bounds.right() + px(7.), middle));
    path.line_to(point(bounds.right() - px(1.), bounds.bottom()));
    path.line_to(point(bounds.left() - px(6.), bounds.bottom()));
    path.line_to(point(bounds.left() + px(2.), middle));
    path.close();
    path.build().ok()
}

fn shape(text: SharedString, size: Pixels, color: Hsla, window: &Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text, size, &[run], None)
}

#[derive(Debug)]
pub(in crate::app) struct Pill {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::app) row: usize,
    pub(in crate::app) bounds: Bounds<Pixels>,
    pub(in crate::app) color: Hsla,
}

/// Everything the overlay paints in one frame, in window coordinates.
pub(in crate::app) struct GutterLayout {
    clip: Bounds<Pixels>,
    pub(in crate::app) numbers: Bounds<Pixels>,
    pub(in crate::app) heat: Vec<(Bounds<Pixels>, Hsla)>,
    pub(in crate::app) pills: Vec<Pill>,
    pub(in crate::app) indicator: Option<Pill>,
    pub(in crate::app) arrows: Vec<PlacedArrow>,
    texts: Vec<(ShapedLine, Point<Pixels>)>,
    line_height: Pixels,
}

/// `bounds` are those of the container, whose left edge holds the heat bars.
pub(in crate::app) fn layout(
    app: &WaveApp,
    bounds: Bounds<Pixels>,
    window: &Window,
    cx: &App,
) -> Option<GutterLayout> {
    let editor = app.editor.read(cx);
    let geometry = Geometry::measure(editor)?;
    let theme = Theme::global(cx);
    let line_height = geometry.line_height;
    let text_size = theme.mono_font_size;
    let cursor_row = editor.text().offset_to_point(editor.cursor()).row;
    let number = |row: usize| {
        let color = if row == cursor_row {
            theme.foreground
        } else {
            theme.muted_foreground
        };
        shape((row + 1).to_string().into(), text_size, color, window)
    };
    let pill_height = (line_height - px(4.)).max(px(0.));
    let pill_bounds = |left: Pixels, width: Pixels, top: Pixels| {
        Bounds::new(
            point(
                left - PILL_PADDING,
                top + (line_height - pill_height).half(),
            ),
            size(width + PILL_PADDING * 2., pill_height),
        )
    };

    let mut pills = Vec::new();
    let mut texts = Vec::new();
    let breakpoints = app.breakpoint_rows(cx);
    let marker = app.execution_marker.as_ref();
    let hovered = app
        .hovered_gutter_row
        .map(|row| (row, theme.foreground.opacity(0.12), false));
    for (row, color, opaque) in breakpoints
        .into_iter()
        .map(|row| (row, theme.danger, true))
        .chain(hovered)
    {
        let Some(row_bounds) = geometry.row(row) else {
            continue;
        };
        let text = number(row);
        let left = geometry.numbers.end - text.width;
        pills.push(Pill {
            row,
            bounds: pill_bounds(left, text.width, row_bounds.top()),
            color,
        });
        // The editor has already painted the number, which an opaque pill covers.
        if opaque && marker.is_none_or(|marker| marker.row != row) {
            texts.push((text, point(left, row_bounds.top())));
        }
    }

    let indicator = marker.and_then(|marker| {
        let top = geometry.row(marker.row)?.top();
        let number = number(marker.row);
        let label = marker.text.as_ref().map(|(text, color)| {
            shape(
                text.clone(),
                text_size.min(INDICATOR_TEXT_SIZE),
                *color,
                window,
            )
        });
        let width = number
            .width
            .max(label.as_ref().map_or(px(0.), |label| label.width));
        let left = geometry.numbers.end - number.width - (width - number.width).half();
        let text = label.unwrap_or(number);
        let text_left = left + (width - text.width).half();
        texts.push((text, point(text_left, top)));
        Some(Pill {
            row: marker.row,
            bounds: pill_bounds(left, width, top),
            color: marker.color,
        })
    });

    let first = geometry.rows.first()?.0;
    let last = geometry.rows.last()?.0;
    let arrows = app
        .jump_arrows
        .iter()
        .chain(&app.dynamic_jump_arrows)
        .filter(|arrow| {
            arrow.source.min(arrow.target) <= last && arrow.source.max(arrow.target) >= first
        })
        .map(|arrow| {
            let middle = |row| geometry.row_top(row) + line_height.half();
            PlacedArrow {
                source_y: middle(arrow.source),
                target_y: middle(arrow.target),
                right: geometry.arrows_right,
                lane: arrow.lane,
                color: arrow.color,
            }
        })
        .collect();

    let heat = app
        .heat
        .iter()
        .filter_map(|&(row, color)| {
            let row = geometry.row(row)?;
            Some((
                Bounds::new(
                    point(bounds.left(), row.top()),
                    size(px(HEAT_GUTTER_WIDTH), row.size.height),
                ),
                color,
            ))
        })
        .collect();

    // The input leaves out the editor's padding, which rows scroll through.
    let vertical = |left, right| {
        Bounds::from_corners(point(left, bounds.top()), point(right, bounds.bottom()))
    };
    Some(GutterLayout {
        clip: bounds,
        numbers: vertical(geometry.numbers.start, geometry.numbers.end),
        heat,
        pills,
        indicator,
        arrows,
        texts,
        line_height,
    })
}

fn paint(layout: GutterLayout, hitbox: &Hitbox, window: &mut Window, cx: &mut App) {
    window.set_cursor_style(CursorStyle::PointingHand, hitbox);
    let mask = ContentMask {
        bounds: layout.clip,
        ..Default::default()
    };
    window.with_content_mask(Some(mask), |window| {
        for (bounds, color) in layout.heat {
            window.paint_quad(fill(bounds, color));
        }
        for pill in layout.pills {
            let radius = pill.bounds.size.height.half();
            window.paint_quad(fill(pill.bounds, pill.color).corner_radii(radius));
        }
        if let Some(indicator) = layout.indicator
            && let Some(path) = indicator_path(indicator.bounds)
        {
            window.paint_path(path, indicator.color);
        }
        for arrow in &layout.arrows {
            for path in arrow_paths(arrow).into_iter().flatten() {
                window.paint_path(path, arrow.color);
            }
        }
        for (text, origin) in layout.texts {
            let _ = text.paint(
                origin,
                layout.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    });
}

/// The row whose line number is at `position`.
fn number_row(app: &WaveApp, position: Point<Pixels>, cx: &App) -> Option<usize> {
    let hit = app.editor.read(cx).hit_test(position)?;
    match hit.area {
        InputHitArea::Gutter {
            column: Some(GutterColumn::LineNumbers),
            ..
        } => hit.row,
        _ => None,
    }
}

fn mouse_down(
    app: &mut WaveApp,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut Context<WaveApp>,
) {
    if event.button != MouseButton::Left {
        return;
    }
    if let Some(row) = number_row(app, event.position, cx) {
        window.prevent_default();
        cx.stop_propagation();
        app.toggle_breakpoint(row, cx);
        return;
    }
    let modifiers = event.modifiers;
    if !modifiers.control || modifiers.alt || modifiers.shift {
        return;
    }
    if let Some(hit) = app.editor.read(cx).hit_test(event.position)
        && let InputHitArea::Text { offset, .. } = hit.area
    {
        // The editor handles the same click first, and moves its caret.
        cx.defer_in(window, move |app, window, cx| {
            app.navigate_from_code(offset, window, cx);
        });
    }
}

fn set_hovered_row(app: &mut WaveApp, row: Option<usize>, cx: &mut Context<WaveApp>) {
    if app.hovered_gutter_row != row {
        app.hovered_gutter_row = row;
        cx.notify();
    }
}

pub(super) fn render(app: &WaveApp, cx: &mut Context<WaveApp>) -> impl IntoElement {
    let theme = Theme::global(cx);
    let entity = cx.entity();
    div()
        .id("code-editor")
        .relative()
        .size_full()
        .pl(px(HEAT_GUTTER_WIDTH))
        .bg(theme
            .highlight_theme
            .style
            .editor_background
            .unwrap_or(theme.background))
        // The overlay shapes its text with the font the editor uses.
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size)
        .capture_any_mouse_down(cx.listener(mouse_down))
        .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
            let row = number_row(app, event.position, cx);
            set_hovered_row(app, row, cx);
        }))
        .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
            if !hovered {
                set_hovered_row(app, None, cx);
            }
        }))
        .child(Editor::new(&app.editor).h(relative(1.)).bordered(false))
        .child(
            canvas(
                move |bounds, window, cx| {
                    let layout = layout(entity.read(cx), bounds, window, cx)?;
                    let hitbox = window.insert_hitbox(layout.numbers, HitboxBehavior::Normal);
                    Some((layout, hitbox))
                },
                |_, prepaint, window, cx| {
                    if let Some((layout, hitbox)) = prepaint {
                        paint(layout, &hitbox, window, cx);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}
