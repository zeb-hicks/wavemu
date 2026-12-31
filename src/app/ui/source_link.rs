use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, Bounds, Entity, Hsla, IntoElement, PathBuilder, Pixels, Point, Window, canvas, point,
    prelude::*, px, rgb, size,
};

use crate::app::{CodeAddress, WaveApp, source_line_range};

use super::memory;

const FADE_DURATION: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub(in crate::app) struct SourceLink {
    started: Instant,
    links: Vec<(usize, CodeAddress)>,
    #[cfg(test)]
    painted: std::rc::Rc<std::cell::Cell<usize>>,
}

impl SourceLink {
    pub(in crate::app) fn new(links: Vec<(usize, CodeAddress)>) -> Self {
        Self {
            started: Instant::now(),
            links,
            #[cfg(test)]
            painted: Default::default(),
        }
    }
}

fn opacity(elapsed: Duration) -> f32 {
    let t = elapsed.as_secs_f32() / FADE_DURATION.as_secs_f32();
    if t >= 1. {
        return 0.;
    }
    let end = (-5_f32).exp();
    ((-5. * t).exp() - end) / (1. - end)
}

pub(super) fn intersection(a: Bounds<Pixels>, b: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let left = a.left().max(b.left());
    let right = a.right().min(b.right());
    let top = a.top().max(b.top());
    let bottom = a.bottom().min(b.bottom());
    (left < right && top < bottom)
        .then(|| Bounds::new(point(left, top), size(right - left, bottom - top)))
}

fn vertices(bounds: Bounds<Pixels>) -> [Point<Pixels>; 4] {
    [
        point(bounds.left(), bounds.top()),
        point(bounds.right(), bounds.top()),
        point(bounds.left(), bounds.bottom()),
        point(bounds.right(), bounds.bottom()),
    ]
}

fn nearest_vertices(a: Bounds<Pixels>, outline: &Outline) -> (Point<Pixels>, Point<Pixels>) {
    let mut best = (vertices(a)[0], outline.edges[0].0);
    let mut distance = f32::INFINITY;
    for from in vertices(a) {
        for &(start, end) in &outline.edges {
            for to in [start, end] {
                let dx = f32::from(from.x - to.x);
                let dy = f32::from(from.y - to.y);
                let candidate = dx * dx + dy * dy;
                if candidate < distance {
                    best = (from, to);
                    distance = candidate;
                }
            }
        }
    }
    best
}

fn source_rows(app: &WaveApp, line: usize, cx: &App) -> Vec<Bounds<Pixels>> {
    let Some(source) = app.loaded_source.as_deref() else {
        return Vec::new();
    };
    let Some(range) = source_line_range(source, line) else {
        return Vec::new();
    };
    let editor = app.editor.read(cx);
    let viewport = editor.input_bounds();
    let text = source[range.clone()].trim_end_matches(['\r', '\n']);
    let mut rows = Vec::new();
    let first = editor.range_to_bounds(&(range.start..range.start));
    let last_offset = range.start + text.char_indices().last().map_or(0, |(i, _)| i);
    let last = editor.range_to_bounds(&(last_offset..last_offset));
    let (Some(first), Some(last)) = (first, last) else {
        return rows;
    };
    let mut add_row = |caret: Bounds<Pixels>| {
        let row = Bounds::new(
            point(viewport.left(), caret.top()),
            size(viewport.size.width, caret.size.height),
        );
        if let Some(row) = intersection(row, viewport)
            && !rows.contains(&row)
        {
            rows.push(row);
        }
    };
    if first.top() == last.top() {
        add_row(first);
    } else {
        let offsets = text
            .char_indices()
            .map(|(index, _)| range.start + index)
            .collect::<Vec<_>>();
        let caret_at = |index: usize| editor.range_to_bounds(&(offsets[index]..offsets[index]));
        let mut index = offsets.partition_point(|&offset| {
            editor
                .range_to_bounds(&(offset..offset))
                .is_some_and(|caret| caret.bottom() <= viewport.top())
        });
        while index < offsets.len() {
            let Some(caret) = caret_at(index) else { break };
            if caret.top() >= viewport.bottom() {
                break;
            }
            add_row(caret);
            index += offsets[index..].partition_point(|&offset| {
                editor
                    .range_to_bounds(&(offset..offset))
                    .is_some_and(|next| next.top() <= caret.top())
            });
        }
    }
    rows
}

fn merge_adjacent(mut bounds: Vec<Bounds<Pixels>>) -> Vec<Bounds<Pixels>> {
    bounds.sort_by(|a, b| {
        f32::from(a.top())
            .total_cmp(&f32::from(b.top()))
            .then_with(|| f32::from(a.left()).total_cmp(&f32::from(b.left())))
    });
    let mut merged: Vec<Bounds<Pixels>> = Vec::new();
    for rect in bounds {
        if let Some(last) = merged.last_mut()
            && last.top() == rect.top()
            && last.bottom() == rect.bottom()
            && rect.left() <= last.right() + px(0.1)
        {
            last.size.width = last.right().max(rect.right()) - last.left();
        } else {
            merged.push(rect);
        }
    }
    merged
}

struct Outline {
    edges: Vec<(Point<Pixels>, Point<Pixels>)>,
}

fn row_bridge(a: Bounds<Pixels>, b: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let (a, b) = if a.top() <= b.top() { (a, b) } else { (b, a) };
    let gap = b.top() - a.bottom();
    let left = a.left().max(b.left());
    let right = a.right().min(b.right());
    if (f32::from(gap) - memory::WORD_ROW_GAP).abs() > 0.1 || left >= right {
        return None;
    }
    Some(Bounds::new(
        point(left, a.bottom()),
        size(right - left, gap),
    ))
}

// Bridge the visual row gap only where mapped cells overlap horizontally.
fn outlines(bounds: Vec<Bounds<Pixels>>) -> Vec<Outline> {
    let rows = merge_adjacent(bounds);
    let mut visited = vec![false; rows.len()];
    let mut result = Vec::new();
    for start in 0..rows.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut members = vec![start];
        let mut cursor = 0;
        while cursor < members.len() {
            let current = members[cursor];
            for next in 0..rows.len() {
                if !visited[next] && row_bridge(rows[current], rows[next]).is_some() {
                    visited[next] = true;
                    members.push(next);
                }
            }
            cursor += 1;
        }
        let mut rectangles = members.iter().map(|&index| rows[index]).collect::<Vec<_>>();
        for (i, &first) in members.iter().enumerate() {
            for &second in &members[i + 1..] {
                if let Some(bridge) = row_bridge(rows[first], rows[second]) {
                    rectangles.push(bridge);
                }
            }
        }
        result.push(outline_union(&rectangles));
    }
    result
}

// Trace exposed edges on a coordinate-compressed grid, preserving steps and holes.
fn outline_union(rectangles: &[Bounds<Pixels>]) -> Outline {
    let mut xs = rectangles
        .iter()
        .flat_map(|r| [r.left(), r.right()])
        .collect::<Vec<_>>();
    let mut ys = rectangles
        .iter()
        .flat_map(|r| [r.top(), r.bottom()])
        .collect::<Vec<_>>();
    for coordinates in [&mut xs, &mut ys] {
        coordinates.sort_by(|a, b| f32::from(*a).total_cmp(&f32::from(*b)));
        coordinates.dedup();
    }
    let width = xs.len() - 1;
    let height = ys.len() - 1;
    let mut filled = vec![false; width * height];
    for rect in rectangles {
        let left = xs.iter().position(|x| *x == rect.left()).unwrap();
        let right = xs.iter().position(|x| *x == rect.right()).unwrap();
        let top = ys.iter().position(|y| *y == rect.top()).unwrap();
        let bottom = ys.iter().position(|y| *y == rect.bottom()).unwrap();
        for y in top..bottom {
            for x in left..right {
                filled[y * width + x] = true;
            }
        }
    }
    let occupied = |x: usize, y: usize| filled[y * width + x];
    let mut edges = Vec::new();
    for y in 0..=height {
        let boundary = |x| {
            let above = y > 0 && occupied(x, y - 1);
            let below = y < height && occupied(x, y);
            (above != below).then_some(above)
        };
        let mut x = 0;
        while x < width {
            let Some(side) = boundary(x) else {
                x += 1;
                continue;
            };
            let start = x;
            while x < width && boundary(x) == Some(side) {
                x += 1;
            }
            edges.push((point(xs[start], ys[y]), point(xs[x], ys[y])));
        }
    }
    for x in 0..=width {
        let boundary = |y| {
            let left = x > 0 && occupied(x - 1, y);
            let right = x < width && occupied(x, y);
            (left != right).then_some(left)
        };
        let mut y = 0;
        while y < height {
            let Some(side) = boundary(y) else {
                y += 1;
                continue;
            };
            let start = y;
            while y < height && boundary(y) == Some(side) {
                y += 1;
            }
            edges.push((point(xs[x], ys[start]), point(xs[x], ys[y])));
        }
    }
    Outline { edges }
}

fn paint_memory_outline(outline: &Outline, color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::stroke(px(1.));
    for &(from, to) in &outline.edges {
        path.move_to(from);
        path.line_to(to);
    }
    window.paint_path(path.build().expect("memory outline has edges"), color);
}

fn paint_outline(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let points = vertices(bounds);
    let mut path = PathBuilder::stroke(px(1.));
    path.move_to(points[0]);
    path.line_to(points[1]);
    path.line_to(points[3]);
    path.line_to(points[2]);
    path.line_to(points[0]);
    window.paint_path(path.build().expect("outline has four vertices"), color);
}

pub(super) fn render(app: Entity<WaveApp>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            let app_state = app.read(cx);
            let Some(link) = app_state.source_link.as_ref() else {
                return;
            };
            let alpha = opacity(link.started.elapsed());
            if alpha <= 0.
                || !app_state.workspace.source_views_visible(cx)
                || !app_state.memory_source_current
            {
                let started = link.started;
                cx.defer({
                    let app = app.downgrade();
                    move |cx| {
                        let _ = app.update(cx, |app, cx| {
                            if app
                                .source_link
                                .as_ref()
                                .is_some_and(|link| link.started == started)
                            {
                                app.source_link = None;
                                cx.notify();
                            }
                        });
                    }
                });
                return;
            }
            let mut by_line: BTreeMap<usize, Vec<Bounds<Pixels>>> = BTreeMap::new();
            for &(line, location) in &link.links {
                if let Some(bounds) = memory::mapped_word_bounds(app_state, location) {
                    by_line.entry(line).or_default().push(bounds);
                }
            }
            let color = Hsla::from(rgb(0xffffff)).alpha(alpha);
            #[cfg(test)]
            let mut painted = 0;
            for (line, words) in by_line {
                let source = source_rows(app_state, line, cx);
                let words = outlines(words);
                for &line_bounds in &source {
                    paint_outline(line_bounds, color, window);
                    #[cfg(test)]
                    {
                        painted += 1;
                    }
                    for outline in &words {
                        let (from, to) = nearest_vertices(line_bounds, outline);
                        if from == to {
                            continue;
                        }
                        let mut path = PathBuilder::stroke(px(1.));
                        path.move_to(from);
                        path.line_to(to);
                        window.paint_path(path.build().expect("link has distinct vertices"), color);
                        #[cfg(test)]
                        {
                            painted += 1;
                        }
                    }
                }
                if !source.is_empty() {
                    for word in &words {
                        paint_memory_outline(word, color, window);
                        #[cfg(test)]
                        {
                            painted += 1;
                        }
                    }
                }
            }
            #[cfg(test)]
            link.painted.set(painted);
            window.request_animation_frame();
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{CodeRegion, install_theme};
    use gpui_kit::{Modifiers, MouseButton, TestAppContext};
    use waveasm::assemble;

    #[test]
    fn fade_geometry_and_grouping() {
        assert_eq!(opacity(Duration::ZERO), 1.);
        assert!(opacity(Duration::from_millis(500)) > 0.);
        assert!(opacity(Duration::from_millis(999)) > 0.);
        assert!(opacity(Duration::from_secs(2)) > 0.);
        assert_eq!(opacity(Duration::from_secs(3)), 0.);
        let a = Bounds::new(point(px(0.), px(0.)), size(px(10.), px(10.)));
        let b = Bounds::new(point(px(20.), px(20.)), size(px(10.), px(10.)));
        assert_eq!(
            nearest_vertices(a, &outlines(vec![b])[0]),
            (point(px(10.), px(10.)), point(px(20.), px(20.)))
        );
        let adjacent = Bounds::new(point(px(10.), px(0.)), size(px(10.), px(10.)));
        let different_row = Bounds::new(point(px(0.), px(20.)), size(px(10.), px(10.)));
        assert_eq!(
            merge_adjacent(vec![different_row, adjacent, a]),
            vec![
                Bounds::new(point(px(0.), px(0.)), size(px(20.), px(10.))),
                different_row
            ]
        );
    }

    #[test]
    fn adjacent_rows_form_a_stepped_outline_with_real_vertices() {
        let upper = Bounds::new(point(px(0.), px(0.)), size(px(30.), px(22.)));
        let lower = Bounds::new(point(px(10.), px(24.)), size(px(10.), px(22.)));
        let outlines = outlines(vec![upper, lower]);
        assert_eq!(outlines.len(), 1);
        let edge = |x1, y1, x2, y2| (point(px(x1), px(y1)), point(px(x2), px(y2)));
        let expected = [
            edge(0., 0., 30., 0.),
            edge(0., 22., 10., 22.),
            edge(20., 22., 30., 22.),
            edge(10., 46., 20., 46.),
            edge(0., 0., 0., 22.),
            edge(10., 22., 10., 46.),
            edge(20., 22., 20., 46.),
            edge(30., 0., 30., 22.),
        ];
        assert_eq!(outlines[0].edges.len(), expected.len());
        for edge in expected {
            assert!(outlines[0].edges.contains(&edge), "missing {edge:?}");
        }
        let source = Bounds::new(point(px(-10.), px(40.)), size(px(5.), px(5.)));
        assert_eq!(
            nearest_vertices(source, &outlines[0]),
            (point(px(-5.), px(45.)), point(px(10.), px(46.)))
        );
    }

    #[test]
    fn outlines_keep_holes_and_disconnected_cells() {
        let rect = |x, y, width| Bounds::new(point(px(x), px(y)), size(px(width), px(22.)));
        let ring = outlines(vec![
            rect(0., 0., 30.),
            rect(0., 24., 10.),
            rect(20., 24., 10.),
            rect(0., 48., 30.),
        ]);
        assert_eq!(ring.len(), 1);
        assert_eq!(ring[0].edges.len(), 8);
        assert!(
            ring[0]
                .edges
                .contains(&(point(px(10.), px(22.)), point(px(20.), px(22.))))
        );
        assert!(
            ring[0]
                .edges
                .contains(&(point(px(10.), px(48.)), point(px(20.), px(48.))))
        );
        assert_eq!(
            outlines(vec![rect(0., 0., 10.), rect(10., 24., 10.)]).len(),
            2
        );
        assert_eq!(
            outlines(vec![rect(0., 0., 10.), rect(0., 48., 10.)]).len(),
            2
        );
    }

    #[gpui_kit::test]
    fn explicit_navigation_paints_only_when_both_views_are_visible(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install_theme(cx);
        });
        let (app, cx) = cx.add_window_view(WaveApp::new);
        cx.simulate_resize(size(px(1400.), px(900.)));
        let source = ".memory\n0001 0002 0003 0004 0005\n.code\nhalt\n";
        let program = assemble(source).unwrap();
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.editor
                    .update(cx, |editor, cx| editor.set_value(source, window, cx));
                app.load_program(&program, source).unwrap();
                app.navigate_from_code(source.find("0001").unwrap(), window, cx);
                assert!(app.source_link.is_none());
                app.workspace.split_source_views(window, cx);
            });
            window.draw(cx).clear(cx);
            app.update(cx, |app, cx| {
                assert!(app.workspace.source_views_visible(cx));
                app.navigate_from_code(source.find("0001").unwrap(), window, cx);
                assert_eq!(app.source_link.as_ref().unwrap().links.len(), 5);
            });
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            app.read_with(cx, |app, cx| {
                assert!(app.source_link.as_ref().unwrap().painted.get() >= 3);
                let source_bounds = source_rows(app, 1, cx);
                assert_eq!(source_bounds.len(), 1);
                let locations = &app.source_link.as_ref().unwrap().links;
                let words = outlines(
                    locations
                        .iter()
                        .filter_map(|(_, location)| memory::mapped_word_bounds(app, *location))
                        .collect(),
                );
                assert_eq!(words.len(), 1);
                assert_eq!(words[0].edges.len(), 6);
            });
        });
        let word = app.read_with(cx, |app, _| {
            memory::mapped_word_bounds(
                app,
                CodeAddress {
                    region: CodeRegion::Private,
                    address: 0,
                },
            )
            .unwrap()
            .center()
        });
        let previous = app.read_with(cx, |app, _| {
            app.source_link.as_ref().unwrap().painted.clone()
        });
        cx.simulate_mouse_down(
            word,
            MouseButton::Left,
            Modifiers {
                control: true,
                ..Modifiers::none()
            },
        );
        app.read_with(cx, |app, _| {
            let link = app
                .source_link
                .as_ref()
                .expect("overlay must not block memory clicks");
            assert!(
                !std::rc::Rc::ptr_eq(&previous, &link.painted),
                "new navigation replaces the effect"
            );
        });
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.workspace
                    .zoom_view(super::super::DockView::Assembly, window, cx);
                assert!(!app.workspace.source_views_visible(cx));
            });
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        app.read_with(cx, |app, _| assert!(app.source_link.is_none()));
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.navigate_from_memory(
                    CodeAddress {
                        region: CodeRegion::Private,
                        address: 0,
                    },
                    window,
                    cx,
                );
                assert!(app.source_link.is_none());
                app.workspace.reset(window, cx);
                app.navigate_from_code(source.find("0001").unwrap(), window, cx);
                assert!(app.source_link.is_none());
            });
        });
    }

    #[gpui_kit::test]
    fn shared_word_navigation_preserves_each_source_association(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install_theme(cx);
        });
        let (app, cx) = cx.add_window_view(WaveApp::new);
        let source = ".bank 1\njmp :target\nnop\njmp :target\n.bank 2\n:target\nhalt\n";
        let program = assemble(source).unwrap();
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.workspace.split_source_views(window, cx);
                app.editor
                    .update(cx, |editor, cx| editor.set_value(source, window, cx));
                app.load_program(&program, source).unwrap();
                let shared = CodeAddress {
                    region: CodeRegion::Private,
                    address: 0x40,
                };
                app.navigate_from_memory(shared, window, cx);
                let links = &app.source_link.as_ref().unwrap().links;
                assert!(links.contains(&(1, shared)));
                assert!(links.contains(&(3, shared)));
                let inline = CodeAddress {
                    region: CodeRegion::Bank(0x11),
                    address: 0x100,
                };
                assert!(links.contains(&(1, inline)));
                assert!(!links.contains(&(3, inline)));
                app.editor
                    .update(cx, |editor, cx| editor.set_value("changed", window, cx));
                app.navigate_from_memory(shared, window, cx);
                assert!(app.source_link.is_none());
            });
        });
    }

    #[gpui_kit::test]
    fn link_geometry_filters_banks_and_scrolls_with_memory(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install_theme(cx);
        });
        let (app, cx) = cx.add_window_view(WaveApp::new);
        cx.simulate_resize(size(px(1400.), px(900.)));
        cx.update(|window, cx| {
            app.update(cx, |app, cx| app.workspace.split_source_views(window, cx));
            window.draw(cx).clear(cx);
            app.read_with(cx, |app, _| {
                let wrong_bank = CodeAddress {
                    region: CodeRegion::Bank(2),
                    address: 0x100,
                };
                assert!(memory::mapped_word_bounds(app, wrong_bank).is_none());
                let first = CodeAddress {
                    region: CodeRegion::Private,
                    address: 0,
                };
                let before = memory::mapped_word_bounds(app, first).unwrap();
                app.memory_view.scroll.set_offset(point(px(0.), -px(24.)));
                let after = memory::mapped_word_bounds(app, first);
                assert!(after.is_none_or(|after| after.top() < before.top()));
            });
        });
    }

    #[gpui_kit::test]
    fn wrapped_source_lines_and_expired_links(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install_theme(cx);
        });
        let (app, cx) = cx.add_window_view(WaveApp::new);
        cx.simulate_resize(size(px(1100.), px(800.)));
        let source = format!(
            ".memory\n0001 0002 ; {}\n.code\nhalt\n",
            "α word ".repeat(100)
        );
        let program = assemble(&source).unwrap();
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.workspace.split_source_views(window, cx);
                app.editor.update(cx, |editor, cx| {
                    editor.set_value(source.clone(), window, cx)
                });
                app.load_program(&program, &source).unwrap();
            });
            window.draw(cx).clear(cx);
            app.update(cx, |app, cx| {
                app.navigate_from_code(source.find("0001").unwrap(), window, cx);
            });
            window.draw(cx).clear(cx);
            window.draw(cx).clear(cx);
            app.read_with(cx, |app, cx| {
                let rows = source_rows(app, 1, cx);
                assert!(
                    rows.len() > 1,
                    "wrapped line should have multiple visible outlines"
                );
                assert!(app.source_link.as_ref().unwrap().painted.get() >= 4);
            });
            app.update(cx, |app, cx| {
                app.source_link.as_mut().unwrap().started = Instant::now() - Duration::from_secs(4);
                cx.notify();
            });
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        app.read_with(cx, |app, _| assert!(app.source_link.is_none()));
    }
}
