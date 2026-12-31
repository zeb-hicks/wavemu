use std::ops::Range;

use crate::meivm2::{MEM_BLOCK_END, MEM_BLOCK_START};
use gpui_kit::component::Icon;
use gpui_kit::component::Theme;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::{
    App, Bounds, ContentMask, Context, Hsla, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollEvent, ShapedLine, SharedString, TextAlign, TextRun,
    Window, canvas, div, fill, point, prelude::*, px, size,
};
use gpui_kit_assets::IconName;

use crate::app::{
    CodeAddress, CodeRegion, VmRunState, WaveApp,
    memory::{self, ROW_HEIGHT, Row, SECTIONS},
    theme::Palette,
};

#[cfg(test)]
use crate::app::USER_ID;

use super::components::{VectorGrouping, word_presentation};

const ADDRESS_WIDTH: f32 = 55.;
const WORD_WIDTH: f32 = 41.25;
const ROW_WIDTH: f32 = ADDRESS_WIDTH + 4. * WORD_WIDTH;
pub(super) const WORD_ROW_GAP: f32 = 2.;

struct PaintedWord {
    value: Option<u16>,
    selected: bool,
    link: Option<MemoryLink>,
    info: Option<memory::WordInfo>,
}

#[derive(Clone, Copy)]
enum MemoryLink {
    Mapped { dim: bool },
    Generated,
}

struct PaintedRow {
    index: usize,
    address: u16,
    grouping: VectorGrouping,
    words: [PaintedWord; 4],
}

fn grouping(snapshot: &memory::MemorySnapshot, address: u16) -> VectorGrouping {
    match snapshot.module_word(address) {
        Some((1 | 2, 4)) | Some((0x4050, 12)) => VectorGrouping::TripleLast,
        Some((0x4040, word @ 8..=28)) if word % 4 == 0 => VectorGrouping::TripleLast,
        _ => VectorGrouping::Words,
    }
}

fn visible_rows(top: f32, bottom: f32, count: usize) -> Range<usize> {
    let start = (top / ROW_HEIGHT).floor().max(0.) as usize;
    let end = (bottom / ROW_HEIGHT).ceil().max(0.) as usize;
    start.min(count)..end.min(count).max(start.min(count))
}

fn word_at_x(grouping: VectorGrouping, x: f32) -> Option<usize> {
    if !(ADDRESS_WIDTH..ROW_WIDTH).contains(&x) {
        return None;
    }
    let column = ((x - ADDRESS_WIDTH) / WORD_WIDTH).floor() as usize;
    grouping.ranges().iter().find_map(|&(start, end)| {
        (start <= column && column < end).then(|| start + end - 1 - column)
    })
}

fn row_index(app: &WaveApp, address: u16) -> Option<usize> {
    app.memory_view
        .rows()
        .iter()
        .position(|row| *row == Row::Words(address & !3))
}

fn anchor_index(rows: &[Row], anchor: Row) -> Option<usize> {
    if let Some(index) = rows.iter().position(|row| *row == anchor) {
        return Some(index);
    }
    let address = match anchor {
        Row::Header(section) => return rows.iter().position(|row| *row == Row::Header(section)),
        Row::Words(address) | Row::Ellipsis(address, _) => address,
    };
    let section = SECTIONS
        .iter()
        .position(|&(_, start, end)| (start..end).contains(&address))?;
    let header = rows.iter().position(|row| *row == Row::Header(section))?;
    rows.iter()
        .enumerate()
        .skip(header + 1)
        .take_while(|(_, row)| !matches!(row, Row::Header(_)))
        .min_by_key(|(_, row)| match **row {
            Row::Words(row_address) => address.abs_diff(row_address),
            Row::Ellipsis(start, end) => {
                if (start..end).contains(&address) {
                    0
                } else {
                    address.abs_diff(start).min(address.abs_diff(end - 4))
                }
            }
            Row::Header(_) => unreachable!(),
        })
        .map(|(index, _)| index)
        .or(Some(header))
}

fn location(address: u16, bank: u16) -> CodeAddress {
    CodeAddress {
        region: if (0x0100..0x0300).contains(&address) {
            CodeRegion::Bank(bank)
        } else {
            CodeRegion::Private
        },
        address,
    }
}

pub(super) fn mapped_word_bounds(app: &WaveApp, target: CodeAddress) -> Option<Bounds<Pixels>> {
    let snapshot = app.memory_snapshot.as_ref()?;
    let active = snapshot.active_bank;
    if matches!(target.region, CodeRegion::Bank(bank) if bank != app.memory_view.bank(active)) {
        return None;
    }
    let index = row_index(app, target.address)?;
    let offset = usize::from(target.address % 4);
    let group = grouping(snapshot, target.address & !3);
    let column = group.ranges().iter().find_map(|&(start, end)| {
        (start <= offset && offset < end).then(|| start + end - 1 - offset)
    })?;
    let viewport = app.memory_view.scroll.bounds();
    let bounds = Bounds::new(
        point(
            viewport.left() + px(ADDRESS_WIDTH + column as f32 * WORD_WIDTH),
            viewport.top() + app.memory_view.scroll.offset().y + px(index as f32 * ROW_HEIGHT),
        ),
        size(px(WORD_WIDTH), px(ROW_HEIGHT - WORD_ROW_GAP)),
    );
    super::source_link::intersection(bounds, viewport)
}

fn hovered_word(app: &WaveApp, rows: &[Row], position: Point<Pixels>) -> Option<u16> {
    let scroll = &app.memory_view.scroll;
    let bounds = scroll.bounds();
    if !bounds.contains(&position) {
        return None;
    }
    let x = f32::from(position.x - bounds.left());
    let y = f32::from(position.y - bounds.top() - scroll.offset().y);
    if y < 0. {
        return None;
    }
    let index = (y / ROW_HEIGHT).floor() as usize;
    let Row::Words(address) = *rows.get(index)? else {
        return None;
    };
    Some(address + word_at_x(grouping(app.memory_snapshot.as_ref()?, address), x)? as u16)
}

pub(super) fn render(
    app: &mut WaveApp,
    palette: &Palette,
    window: &mut Window,
    cx: &mut Context<WaveApp>,
) -> impl IntoElement {
    let active = app.core.active_bank().unwrap_or(0);
    let bank = app.memory_view.bank(active);
    let snapshot = std::sync::Arc::new(app.core.memory_snapshot(app.memory_view.expanded, bank));
    app.memory_snapshot = Some(snapshot.clone());
    let old_rows = app.memory_view.rows();
    let changed = if app.run_state == VmRunState::Running {
        update_running_rows(app, snapshot.clone(), cx)
    } else {
        app.memory_row_input = None;
        app.memory_row_result = None;
        app.memory_view
            .update_snapshot(&snapshot, &app.loaded_word_map)
    };
    let rows = app.memory_view.rows();
    let scroll = app.memory_view.scroll.clone();
    if changed {
        app.memory_view.hovered = None;
        if app.memory_view.pending_reveal.is_none()
            && scroll.bounds().size.height > px(0.)
            && !old_rows.is_empty()
        {
            let top = (-f32::from(scroll.offset().y)).max(0.);
            let old_index = (top / ROW_HEIGHT).floor() as usize;
            if let Some(anchor) = old_rows.get(old_index.min(old_rows.len() - 1))
                && let Some(index) = anchor_index(&rows, *anchor)
            {
                let max =
                    (px(rows.len() as f32 * ROW_HEIGHT) - scroll.bounds().size.height).max(px(0.));
                let new_top = px(index as f32 * ROW_HEIGHT + top % ROW_HEIGHT).clamp(px(0.), max);
                scroll.set_offset(point(scroll.offset().x, -new_top));
            }
        }
    }
    if let Some(address) = app.memory_view.pending_reveal
        && scroll.bounds().size.height > px(0.)
        && let Some(index) = rows.iter().position(|row| *row == Row::Words(address))
    {
        let height = scroll.bounds().size.height;
        let max = (px(rows.len() as f32 * ROW_HEIGHT) - height).max(px(0.));
        let centered =
            (px(index as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.) - height / 2.).clamp(px(0.), max);
        scroll.set_offset(point(px(0.), -centered));
        app.memory_view.pending_reveal = None;
    }
    let current = app.memory_source_current;
    let tooltip = app.memory_view.hovered.and_then(|address| {
        let generated = current
            && app
                .loaded_word_map
                .binary_search_by_key(&location(address, bank), |word| word.location)
                .ok()
                .is_some_and(|index| app.loaded_word_map[index].generated);
        let text = if generated {
            "Generated code for the banked jump trampoline.".to_owned()
        } else {
            let info = snapshot.word_info(address)?;
            format!("{}: {}", info.name, info.description)
        };
        let row = row_index(app, address)?;
        let offset = usize::from(address % 4);
        let group = grouping(&snapshot, address & !3);
        let column = group.ranges().iter().find_map(|&(start, end)| {
            (start <= offset && offset < end).then(|| start + end - 1 - offset)
        })?;
        let bounds = scroll.bounds();
        let width = f32::from(bounds.size.width).min(320.).max(0.);
        let height = f32::from(bounds.size.height);
        let cell_top = row as f32 * ROW_HEIGHT + f32::from(scroll.offset().y);
        if width <= 0. || cell_top + ROW_HEIGHT <= 0. || cell_top >= height {
            return None;
        }
        let left = (ADDRESS_WIDTH + column as f32 * WORD_WIDTH)
            .min((f32::from(bounds.size.width) - width).max(0.));
        let top = if cell_top + ROW_HEIGHT + 60. <= height {
            cell_top + ROW_HEIGHT
        } else {
            (cell_top - 60.).max(0.)
        };
        Some((address, left, top, width, text))
    });
    let palette = palette.clone();
    let paint_palette = palette.clone();
    let alt_view = app.alt_view;
    let entity = cx.entity();
    let paint_rows = rows.clone();
    let paint_snapshot = snapshot.clone();
    let hover_rows = rows.clone();
    let click_rows = rows.clone();
    let content_height = px(rows.len() as f32 * ROW_HEIGHT);
    let show_scrollbar = !window.is_inspector_picking(cx);
    let empty_scroll = scroll.clone();
    let scrollbar_thumb = Theme::global(cx).tokens.scrollbar_thumb;

    let headers = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            if let Row::Header(section) = *row {
                Some(header(app, section, index, &palette, cx))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();

    let viewport = div()
        .id("memory-scroll")
        .debug_selector(|| "memory-scroll-viewport".into())
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            let hovered = hovered_word(this, &hover_rows, event.position);
            if this.memory_view.hovered != hovered {
                this.memory_view.hovered = hovered;
                cx.notify();
            }
        }))
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            if !hovered && this.memory_view.hovered.take().is_some() {
                cx.notify();
            }
        }))
        .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
            if this.memory_view.hovered.take().is_some() {
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if event.modifiers.control
                    && !event.modifiers.alt
                    && !event.modifiers.shift
                    && let Some(address) = hovered_word(this, &click_rows, event.position)
                {
                    let active = this
                        .memory_snapshot
                        .as_ref()
                        .map_or(0, |snapshot| snapshot.active_bank);
                    this.navigate_from_memory(
                        location(address, this.memory_view.bank(active)),
                        window,
                        cx,
                    );
                }
            }),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(content_height)
                .flex_shrink_0()
                .child(
                    canvas(
                        move |bounds, window, cx| {
                            let revealed = entity.update(cx, |app, _| {
                                let Some(address) = app.memory_view.pending_reveal else {
                                    return false;
                                };
                                let scroll = &app.memory_view.scroll;
                                let height = scroll.bounds().size.height;
                                let Some(index) = paint_rows
                                    .iter()
                                    .position(|row| *row == Row::Words(address))
                                else {
                                    return false;
                                };
                                if height <= px(0.) {
                                    return false;
                                }
                                let max = (bounds.size.height - height).max(px(0.));
                                let centered = (px(index as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.)
                                    - height / 2.)
                                    .clamp(px(0.), max);
                                scroll.set_offset(point(px(0.), -centered));
                                app.memory_view.pending_reveal = None;
                                true
                            });
                            if revealed {
                                window.refresh();
                            }
                            let mask = window.content_mask().bounds;
                            let range = visible_rows(
                                f32::from(mask.top() - bounds.top()),
                                f32::from(mask.bottom() - bounds.top()),
                                paint_rows.len(),
                            );
                            let app = entity.read(cx);
                            let ellipses = range
                                .clone()
                                .filter(|&index| matches!(paint_rows[index], Row::Ellipsis(..)))
                                .collect::<Vec<_>>();
                            let rows = range
                                .filter_map(|index| {
                                    let Row::Words(address) = paint_rows[index] else {
                                        return None;
                                    };
                                    let words = std::array::from_fn(|offset| {
                                        let address = address + offset as u16;
                                        let location = location(address, bank);
                                        let link = if current {
                                            app.loaded_word_map
                                                .binary_search_by_key(&location, |word| {
                                                    word.location
                                                })
                                                .ok()
                                                .map(|index| {
                                                    let word = &app.loaded_word_map[index];
                                                    if word.generated {
                                                        MemoryLink::Generated
                                                    } else {
                                                        MemoryLink::Mapped { dim: word.dim_link }
                                                    }
                                                })
                                        } else {
                                            None
                                        };
                                        PaintedWord {
                                            value: paint_snapshot.value(address),
                                            selected: app.memory_view.selected.contains(&location),
                                            link,
                                            info: paint_snapshot.word_info(address),
                                        }
                                    });
                                    Some(PaintedRow {
                                        index,
                                        address,
                                        grouping: grouping(&paint_snapshot, address),
                                        words,
                                    })
                                })
                                .collect::<Vec<_>>();
                            #[cfg(test)]
                            {
                                let mut painted = app.memory_view.painted_words.borrow_mut();
                                painted.clear();
                                painted.extend(rows.iter().flat_map(|row| {
                                    row.words.iter().enumerate().map(|(offset, word)| {
                                        (row.address + offset as u16, word.value)
                                    })
                                }));
                            }
                            (rows, ellipses)
                        },
                        move |bounds, (rows, ellipses), window, cx| {
                            for row in rows {
                                paint_row(bounds, &row, alt_view, &paint_palette, window, cx);
                            }
                            for index in ellipses {
                                paint_text(
                                    "...".to_owned(),
                                    point(
                                        bounds.left() + px(4.),
                                        bounds.top() + px(index as f32 * ROW_HEIGHT),
                                    ),
                                    paint_palette.muted_foreground,
                                    &paint_palette.mono_font,
                                    window,
                                    cx,
                                );
                            }
                        },
                    )
                    .w_full()
                    .h(content_height),
                )
                .children(headers),
        );

    div()
        .relative()
        .size_full()
        .flex()
        .overflow_hidden()
        .child(viewport)
        .child(
            div()
                .debug_selector(|| "memory-scrollbar-track".into())
                .relative()
                .w(Scrollbar::width())
                .h_full()
                .flex_shrink_0()
                .when(show_scrollbar, |track| {
                    track
                        .child(
                            Scrollbar::vertical(&scroll)
                                .id("memory-scrollbar")
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        )
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    empty_scrollbar_thumb(bounds, empty_scroll.max_offset().y)
                                },
                                move |_, thumb, window, _| {
                                    if let Some(bounds) = thumb {
                                        window.paint_quad(
                                            fill(bounds, scrollbar_thumb)
                                                .corner_radii(palette.radius),
                                        );
                                    }
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                }),
        )
        .when_some(tooltip, |content, (address, left, top, width, text)| {
            content.child(
                div()
                    .debug_selector(move || format!("memory-tooltip-{address:04x}"))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(width))
                    .p_2()
                    .bg(palette.surface)
                    .border_1()
                    .border_color(palette.border)
                    .rounded(palette.radius)
                    .text_size(px(11.))
                    .text_color(palette.foreground)
                    .child(text),
            )
        })
}

fn empty_scrollbar_thumb(bounds: Bounds<Pixels>, max_offset: Pixels) -> Option<Bounds<Pixels>> {
    let inset = px(4.);
    let width = px(6.).min((bounds.size.width - inset).max(px(0.)));
    let height = (bounds.size.height - 2. * inset).max(px(0.));
    (max_offset <= px(0.) && width > px(0.) && height > px(0.)).then(|| {
        Bounds::new(
            point(bounds.right() - inset - width, bounds.top() + inset),
            size(width, height),
        )
    })
}

fn update_running_rows(
    app: &mut WaveApp,
    snapshot: std::sync::Arc<memory::MemorySnapshot>,
    cx: &mut Context<WaveApp>,
) -> bool {
    let bank = app.memory_view.bank(snapshot.active_bank);
    let expanded = app.memory_view.expanded;
    let changed = if let Some((run, compile, input, rows)) = app.memory_row_result.take() {
        if run == app.run_generation
            && compile == app.compile_generation
            && input.matches(expanded, bank)
        {
            app.memory_view.replace_rows(rows)
        } else {
            app.memory_row_input = None;
            false
        }
    } else {
        false
    };
    if app.memory_row_job_in_flight {
        return changed;
    }

    let input = std::sync::Arc::new(memory::RowInput::new(snapshot, &app.loaded_word_map));
    if app.memory_row_input.as_deref() == Some(input.as_ref()) {
        return changed;
    }
    app.memory_row_input = Some(input.clone());
    app.memory_row_job_in_flight = true;
    let run = app.run_generation;
    let compile = app.compile_generation;
    cx.spawn(async move |this, cx| {
        let worker_input = input.clone();
        let rows = cx
            .background_executor()
            .spawn(async move { worker_input.rows() })
            .await;
        let Some(entity) = this.upgrade() else {
            return;
        };
        entity.update(cx, |this, cx| {
            this.memory_row_job_in_flight = false;
            if this.run_state == VmRunState::Running
                && this.run_generation == run
                && this.compile_generation == compile
            {
                this.memory_row_result = Some((run, compile, input, rows));
            } else {
                this.memory_row_input = None;
            }
            cx.notify();
        });
    })
    .detach();
    changed
}

fn header(
    app: &WaveApp,
    section: usize,
    index: usize,
    palette: &Palette,
    cx: &mut Context<WaveApp>,
) -> gpui_kit::Div {
    let (name, start, end) = SECTIONS[section];
    let expanded = app.memory_view.expanded[section];
    let mut row = div()
        .absolute()
        .top(px(index as f32 * ROW_HEIGHT))
        .left_0()
        .right_0()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .bg(palette.surface)
        .text_size(px(11.))
        .child(
            div()
                .id(("memory-section", section))
                .debug_selector(move || format!("memory-section-{section}"))
                .flex_1()
                .cursor_pointer()
                .child(format!(
                    "{} {name} {start:04X}-{:04X}",
                    if expanded { "▾" } else { "▸" },
                    end - 1
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.memory_view.expanded[section] = !this.memory_view.expanded[section];
                    this.memory_view.hovered = None;
                    cx.notify();
                })),
        );
    if section == 2 {
        let active = app
            .memory_snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.active_bank);
        let label = bank_label(&app.memory_view, active);
        let follow_color = if app.memory_view.bank_override.is_none() {
            Hsla {
                h: 0.35,
                s: 0.8,
                l: 0.8,
                a: 1.0,
            }
        } else {
            Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.5,
                a: 1.0,
            }
        };
        row = row
            .child(
                div()
                    .id("bank-prev")
                    .debug_selector(|| "memory-bank-prev".into())
                    .cursor_pointer()
                    .px_1()
                    .child("◀")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let active = this
                            .memory_snapshot
                            .as_ref()
                            .map_or(0, |snapshot| snapshot.active_bank);
                        this.memory_view.bank_override = Some(
                            this.memory_view
                                .bank(active)
                                .saturating_sub(1)
                                .clamp(MEM_BLOCK_START as u16, (MEM_BLOCK_END - 1) as u16),
                        );
                        cx.notify();
                    })),
            )
            .child(div().child(label).font_family(palette.mono_font.clone()))
            .child(
                div()
                    .id("bank-next")
                    .debug_selector(|| "memory-bank-next".into())
                    .cursor_pointer()
                    .px_1()
                    .child("▶")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let active = this
                            .memory_snapshot
                            .as_ref()
                            .map_or(0, |snapshot| snapshot.active_bank);
                        this.memory_view.bank_override = Some(
                            this.memory_view
                                .bank(active)
                                .saturating_add(1)
                                .clamp(MEM_BLOCK_START as u16, (MEM_BLOCK_END - 1) as u16),
                        );
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("bank-follow")
                    .debug_selector(|| "memory-bank-follow".into())
                    .cursor_pointer()
                    .px_1()
                    .text_color(follow_color)
                    .child(Icon::new(IconName::Crosshair))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.memory_view.bank_override = None;
                        cx.notify();
                    })),
            );
    }
    row
}

fn bank_label(view: &memory::MemoryView, active: u16) -> String {
    let bank = view.bank(active);
    if (MEM_BLOCK_START..MEM_BLOCK_END).contains(&usize::from(bank)) {
        format!("{:02X}", bank - MEM_BLOCK_START as u16)
    } else {
        format!("??")
    }
}

fn memory_text_run(
    text: &str,
    color: Hsla,
    font_family: &SharedString,
    window: &Window,
) -> TextRun {
    let mut font = window.text_style().font();
    font.family = font_family.clone();
    TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn paint_text(
    text: String,
    origin: Point<Pixels>,
    color: Hsla,
    font_family: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    let run = memory_text_run(&text, color, font_family, window);
    let line = window.text_system().shape_line(text, px(11.), &[run], None);
    if let Err(error) = line.paint(origin, px(ROW_HEIGHT), TextAlign::Left, None, window, cx) {
        eprintln!("Could not paint memory text: {error}");
    }
}

fn centered_value_origin(bounds: Bounds<Pixels>, text_width: Pixels) -> Point<Pixels> {
    point(
        bounds.left() + (bounds.size.width - text_width) / 2.,
        bounds.top(),
    )
}

fn paint_value(
    text: String,
    bounds: Bounds<Pixels>,
    color: Hsla,
    font_family: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    let run = memory_text_run(&text, color, font_family, window);
    let line = window.text_system().shape_line(text, px(11.), &[run], None);
    let origin = centered_value_origin(bounds, line.width());
    if let Err(error) = line.paint(
        origin,
        bounds.size.height,
        TextAlign::Left,
        None,
        window,
        cx,
    ) {
        eprintln!("Could not paint memory value: {error}");
    }
}

fn underline_color(selected: bool, link: Option<MemoryLink>, palette: &Palette) -> Option<Hsla> {
    if selected {
        Some(palette.accent_foreground)
    } else {
        link.map(|link| match link {
            MemoryLink::Generated => palette.memory_generated.alpha(0.5),
            MemoryLink::Mapped { dim: true } => palette.memory_mapping.alpha(0.4),
            MemoryLink::Mapped { dim: false } => palette.memory_mapping.alpha(0.6),
        })
    }
}

fn register_labels(row: &PaintedRow) -> Vec<(Range<usize>, &str)> {
    let mut labels = Vec::new();
    for &(start, end) in row.grouping.ranges() {
        let mut column = start;
        while column < end {
            let index = start + end - 1 - column;
            let Some(info) = &row.words[index].info else {
                column += 1;
                continue;
            };
            let first = column;
            column += 1;
            while column < end {
                let index = start + end - 1 - column;
                if row.words[index].info.as_ref().map(|info| &info.name) != Some(&info.name) {
                    break;
                }
                column += 1;
            }
            labels.push((first..column, info.name.as_str()));
        }
    }
    labels
}

fn displayed_value(
    word: &PaintedWord,
    alt_view: bool,
    palette: &Palette,
) -> Option<(String, Hsla)> {
    if alt_view && word.info.is_some() {
        return None;
    }
    let (text, color) = word_presentation(word.value, palette);
    Some((
        text,
        if alt_view {
            color.alpha(color.a * 0.3)
        } else {
            color
        },
    ))
}

fn shape_register_label(
    text: &str,
    available: Pixels,
    color: Hsla,
    font_family: &SharedString,
    window: &mut Window,
) -> ShapedLine {
    let text: SharedString = text.to_owned().into();
    let run = memory_text_run(&text, color, font_family, window);
    let mut line =
        window
            .text_system()
            .shape_line(text.clone(), px(11.), std::slice::from_ref(&run), None);
    if line.width() > available {
        let scale = 0.95 * f32::from(available) / f32::from(line.width());
        line = window
            .text_system()
            .shape_line(text, px(11. * scale), &[run], None);
    }
    line
}

fn paint_register_label(
    text: &str,
    bounds: Bounds<Pixels>,
    color: Hsla,
    font_family: &SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let available = (bounds.size.width - px(4.)).max(px(0.));
    let line = shape_register_label(text, available, color, font_family, window);
    let origin = point(
        bounds.left() + (bounds.size.width - line.width()).max(px(0.)) / 2.,
        bounds.top(),
    );
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        if let Err(error) = line.paint(origin, px(ROW_HEIGHT), TextAlign::Left, None, window, cx) {
            eprintln!("Could not paint memory register label: {error}");
        }
    });
}

fn paint_row(
    bounds: Bounds<Pixels>,
    row: &PaintedRow,
    alt_view: bool,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
) {
    let y = bounds.top() + px(row.index as f32 * ROW_HEIGHT);
    let origin = point(bounds.left(), y);
    window.paint_quad(fill(
        Bounds::new(origin, size(px(ROW_WIDTH), px(ROW_HEIGHT - WORD_ROW_GAP))),
        palette.surface,
    ));
    paint_text(
        format!("{:04X}", row.address),
        origin + point(px(4.), px(0.)),
        palette.foreground,
        &palette.mono_font,
        window,
        cx,
    );
    for &(start, end) in row.grouping.ranges() {
        let left = bounds.left() + px(ADDRESS_WIDTH + start as f32 * WORD_WIDTH);
        let width = px((end - start) as f32 * WORD_WIDTH);
        let cell = Bounds::new(point(left, y), size(width, px(ROW_HEIGHT - WORD_ROW_GAP)));
        window.paint_quad(fill(cell, palette.background));
        window.paint_quad(fill(
            Bounds::new(cell.origin, size(px(1.), cell.size.height)),
            palette.border,
        ));
        for column in start..end {
            let index = start + end - 1 - column;
            let word = &row.words[index];
            let word_left = bounds.left() + px(ADDRESS_WIDTH + column as f32 * WORD_WIDTH);
            if let Some((text, color)) = displayed_value(word, alt_view, palette) {
                paint_value(
                    text,
                    Bounds::new(point(word_left, y), size(px(WORD_WIDTH), cell.size.height)),
                    color,
                    &palette.mono_font,
                    window,
                    cx,
                );
            }
            if let Some(color) = underline_color(word.selected, word.link, palette) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(word_left, y + px(ROW_HEIGHT - 4.)),
                        size(px(WORD_WIDTH), px(2.)),
                    ),
                    color,
                ));
            }
        }
    }
    if alt_view {
        for (columns, name) in register_labels(row) {
            let label_bounds = Bounds::new(
                point(
                    bounds.left() + px(ADDRESS_WIDTH + columns.start as f32 * WORD_WIDTH),
                    y,
                ),
                size(
                    px(columns.len() as f32 * WORD_WIDTH),
                    px(ROW_HEIGHT - WORD_ROW_GAP),
                ),
            );
            paint_register_label(
                name,
                label_bounds,
                palette.foreground,
                &palette.mono_font,
                window,
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_scrollbar_fills_track_only_without_overflow() {
        let viewport = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(100.)));
        assert_eq!(
            empty_scrollbar_thumb(viewport, px(0.)),
            Some(Bounds::new(point(px(200.), px(24.)), size(px(6.), px(92.))))
        );
        assert_eq!(empty_scrollbar_thumb(viewport, px(1.)), None);
        assert_eq!(
            empty_scrollbar_thumb(
                Bounds::new(point(px(0.), px(0.)), size(px(3.), px(100.))),
                px(0.)
            ),
            None
        );
    }

    #[test]
    fn bank_header_distinguishes_default_active_and_override() {
        let mut view = memory::MemoryView::default();
        assert_eq!(bank_label(&view, 0), "Bank 0 default");
        assert_eq!(bank_label(&view, MEM_BLOCK_START as u16), "Bank 0 active");
        assert_eq!(bank_label(&view, 0x12), "Bank 2 active");
        view.bank_override = Some(0x11);
        assert_eq!(bank_label(&view, 0), "Bank 1 viewed");
        view.bank_override = Some(0);
        assert_eq!(bank_label(&view, 0x12), "Bank 0000 unmapped");
    }

    #[gpui_kit::test]
    fn memory_values_are_centered_in_each_word(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::install_theme(cx);
        });
        let (_, cx) = cx.add_window_view(WaveApp::new);
        cx.update(|window, cx| {
            let palette = Palette::from_global(cx);
            for value in [Some(0x0000), Some(0xffff), None] {
                let (text, color) = word_presentation(value, &palette);
                let run = memory_text_run(&text, color, &palette.mono_font, window);
                let line = window
                    .text_system()
                    .shape_line(text.into(), px(11.), &[run], None);
                for column in 0..4 {
                    let bounds = Bounds::new(
                        point(px(ADDRESS_WIDTH + column as f32 * WORD_WIDTH), px(24.)),
                        size(px(WORD_WIDTH), px(ROW_HEIGHT - WORD_ROW_GAP)),
                    );
                    let origin = centered_value_origin(bounds, line.width());
                    let left_gap = origin.x - bounds.left();
                    let right_gap = bounds.right() - (origin.x + line.width());
                    assert!((f32::from(left_gap - right_gap)).abs() < 0.001);
                    assert_eq!(origin.y, bounds.top());
                }
            }
        });
    }

    #[test]
    fn register_labels_follow_display_groups_and_skip_unnamed_words() {
        let word = |name: Option<&str>| PaintedWord {
            value: Some(0x1234),
            selected: false,
            link: None,
            info: name.map(|name| memory::WordInfo {
                name: name.to_owned(),
                description: "",
            }),
        };
        let row = PaintedRow {
            index: 0,
            address: 0x304,
            grouping: VectorGrouping::TripleLast,
            words: [
                word(Some("CCRL")),
                word(Some("CUID")),
                word(Some("CUID")),
                word(Some("CUID")),
            ],
        };
        assert_eq!(register_labels(&row), vec![(0..1, "CCRL"), (1..4, "CUID")]);

        let row = PaintedRow {
            words: [
                word(Some("X")),
                word(Some("Y")),
                word(None),
                word(Some("Z")),
            ],
            ..row
        };
        assert_eq!(
            register_labels(&row),
            vec![(0..1, "X"), (1..2, "Z"), (3..4, "Y")]
        );
    }

    #[gpui_kit::test]
    fn alt_view_dims_unnamed_values_and_replaces_named_values(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::install_theme(cx);
            let mut palette = Palette::from_global(cx);
            palette.foreground = palette.foreground.alpha(0.8);
            for value in [Some(0x1234), None] {
                let mut word = PaintedWord {
                    value,
                    selected: false,
                    link: None,
                    info: None,
                };
                let (text, color) = word_presentation(value, &palette);
                assert_eq!(
                    displayed_value(&word, false, &palette),
                    Some((text.clone(), color))
                );
                assert_eq!(
                    displayed_value(&word, true, &palette),
                    Some((text.clone(), color.alpha(color.a * 0.3)))
                );
                word.info = Some(memory::WordInfo {
                    name: "CCRL".to_owned(),
                    description: "",
                });
                assert_eq!(displayed_value(&word, false, &palette), Some((text, color)));
                assert!(displayed_value(&word, true, &palette).is_none());
            }
        });
    }

    #[gpui_kit::test]
    fn register_labels_fit_within_their_cells(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::install_theme(cx);
        });
        let (_, cx) = cx.add_window_view(WaveApp::new);
        cx.update(|window, cx| {
            let palette = Palette::from_global(cx);
            let width = px(WORD_WIDTH - 4.);
            for name in ["C0.X", "CS7.X", "CS31.X", "CUID"] {
                let line = shape_register_label(
                    name,
                    width,
                    palette.foreground,
                    &palette.mono_font,
                    window,
                );
                assert!(line.width() <= width, "{name} does not fit");
            }
            let run = memory_text_run("1234", palette.foreground, &palette.mono_font, window);
            assert_eq!(run.font.family, palette.mono_font);
        });
    }

    #[gpui_kit::test]
    fn followed_words_override_both_mapped_underline_opacities(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::install_theme(cx);
            let palette = Palette::from_global(cx);
            let blue = Hsla::from(gpui_kit::rgb(0x60a5fa));

            assert_eq!(underline_color(false, None, &palette), None);
            assert_eq!(
                underline_color(false, Some(MemoryLink::Mapped { dim: false }), &palette),
                Some(blue.alpha(0.6))
            );
            assert_eq!(
                underline_color(false, Some(MemoryLink::Mapped { dim: true }), &palette),
                Some(blue.alpha(0.4))
            );
            assert_eq!(
                underline_color(false, Some(MemoryLink::Generated), &palette),
                Some(palette.memory_generated.alpha(0.5))
            );
            for link in [
                None,
                Some(MemoryLink::Mapped { dim: false }),
                Some(MemoryLink::Mapped { dim: true }),
                Some(MemoryLink::Generated),
            ] {
                assert_eq!(
                    underline_color(true, link, &palette),
                    Some(palette.accent_foreground)
                );
            }
        });
    }

    #[test]
    fn visible_range_is_clamped_and_includes_partial_rows() {
        assert_eq!(visible_rows(-10., 25., 10), 0..2);
        assert_eq!(visible_rows(24., 48., 10), 1..2);
        assert_eq!(visible_rows(230., 300., 10), 9..10);
        assert_eq!(visible_rows(300., 400., 10), 10..10);
    }

    #[test]
    fn scroll_anchor_tracks_rows_and_falls_back_within_the_section() {
        let rows = [
            Row::Header(0),
            Row::Words(0),
            Row::Ellipsis(4, 0x3c),
            Row::Words(0x3c),
            Row::Header(1),
        ];
        assert_eq!(anchor_index(&rows, Row::Words(0)), Some(1));
        assert_eq!(anchor_index(&rows, Row::Words(0x20)), Some(2));
        assert_eq!(anchor_index(&rows, Row::Ellipsis(8, 0x3c)), Some(2));
        assert_eq!(anchor_index(&rows, Row::Header(1)), Some(4));
        assert_eq!(anchor_index(&rows, Row::Words(0x40)), Some(4));
    }

    #[gpui_kit::test]
    fn ellipsis_has_no_word_hit_or_geometry(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::install_theme(cx);
        });
        let (app, cx) = cx.add_window_view(WaveApp::new);
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.memory_view.expanded = [false, false, true, false, false, false, false];
                app.workspace
                    .show(super::super::DockView::Memory, window, cx);
                cx.notify();
            });
            window.draw(cx).clear(cx);
        });
        app.read_with(cx, |app, _| {
            let rows = app.memory_view.rows();
            let index = rows
                .iter()
                .position(|row| matches!(row, Row::Ellipsis(..)))
                .unwrap();
            let viewport = app.memory_view.scroll.bounds();
            let position =
                viewport.origin + point(px(ADDRESS_WIDTH + 1.), px(index as f32 * ROW_HEIGHT + 1.));
            assert_eq!(hovered_word(app, &rows, position), None);
            assert!(
                mapped_word_bounds(
                    app,
                    CodeAddress {
                        region: CodeRegion::Bank(app.memory_view.bank(0)),
                        address: 0x104,
                    },
                )
                .is_none()
            );
            let last = rows
                .iter()
                .position(|row| *row == Row::Words(0x2fc))
                .unwrap();
            let location = CodeAddress {
                region: CodeRegion::Bank(app.memory_view.bank(0)),
                address: 0x2fc,
            };
            let bounds = mapped_word_bounds(app, location).unwrap();
            assert_eq!(
                bounds.top(),
                viewport.top() + app.memory_view.scroll.offset().y + px(last as f32 * ROW_HEIGHT)
            );
            assert_eq!(hovered_word(app, &rows, bounds.center()), Some(0x2fc));
        });
    }

    #[test]
    fn hit_testing_reverses_words_only_inside_groups() {
        assert_eq!(
            word_at_x(VectorGrouping::TripleLast, ADDRESS_WIDTH + 1.),
            Some(0)
        );
        assert_eq!(
            word_at_x(VectorGrouping::TripleLast, ADDRESS_WIDTH + WORD_WIDTH + 1.),
            Some(3)
        );
        assert_eq!(
            word_at_x(
                VectorGrouping::TripleLast,
                ADDRESS_WIDTH + 3. * WORD_WIDTH + 1.
            ),
            Some(1)
        );
        assert_eq!(word_at_x(VectorGrouping::Quad, ADDRESS_WIDTH), Some(3));
        assert_eq!(word_at_x(VectorGrouping::Quad, ROW_WIDTH), None);
        assert_eq!(
            word_at_x(VectorGrouping::Pairs, ADDRESS_WIDTH + 1.),
            Some(1)
        );
        assert_eq!(
            word_at_x(VectorGrouping::Pairs, ADDRESS_WIDTH + WORD_WIDTH + 1.),
            Some(0)
        );
    }

    #[test]
    fn groups_follow_the_current_module_mapping() {
        let mut vm = crate::meivm2::SimulationVM::new();
        vm.make_user(USER_ID);
        let snapshot = memory::MemorySnapshot::capture(&vm, [true; SECTIONS.len()], 0);
        assert_eq!(grouping(&snapshot, 0x304), VectorGrouping::TripleLast);
        assert_eq!(grouping(&snapshot, 0x328), VectorGrouping::Words);
        vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4040;
        let snapshot = memory::MemorySnapshot::capture(&vm, [true; SECTIONS.len()], 0);
        assert_eq!(grouping(&snapshot, 0x328), VectorGrouping::TripleLast);
        vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4050;
        let snapshot = memory::MemorySnapshot::capture(&vm, [true; SECTIONS.len()], 0);
        assert_eq!(grouping(&snapshot, 0x328), VectorGrouping::Words);
        assert_eq!(grouping(&snapshot, 0x32c), VectorGrouping::TripleLast);
    }
}
