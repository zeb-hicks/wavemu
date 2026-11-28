use std::ops::Range;

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    App, Bounds, Context, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, ScrollEvent, SharedString, TextAlign, TextRun, Window, canvas, div, fill, point,
    prelude::*, px, size,
};
use meivm2::{MEM_BLOCK_END, MEM_BLOCK_START, SimulationVM};

use crate::app::{
    CodeAddress, CodeRegion, USER_ID, WaveApp,
    memory::{self, ROW_HEIGHT, Row, SECTIONS},
    theme::Palette,
};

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

fn grouping(vm: &SimulationVM, address: u16) -> VectorGrouping {
    match memory::module_word(vm, address) {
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
    let mut index = 0;
    for (section, &(_, start, end)) in SECTIONS.iter().enumerate() {
        index += 1;
        if app.memory_view.expanded[section] {
            if (start..end).contains(&address) {
                return Some(index + usize::from((address - start) / 4));
            }
            index += usize::from((end - start) / 4);
        }
    }
    None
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
    let active = app
        .vm
        .find_user(USER_ID)
        .map_or(0, |user| user.proc.bank1_select);
    if matches!(target.region, CodeRegion::Bank(bank) if bank != app.memory_view.bank(active)) {
        return None;
    }
    let index = row_index(app, target.address)?;
    let offset = usize::from(target.address % 4);
    let group = grouping(&app.vm, target.address & !3);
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
    Some(address + word_at_x(grouping(&app.vm, address), x)? as u16)
}

pub(super) fn render(
    app: &mut WaveApp,
    palette: &Palette,
    cx: &mut Context<WaveApp>,
) -> impl IntoElement {
    let rows = app.memory_view.rows();
    let scroll = app.memory_view.scroll.clone();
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
    let bank = app.memory_view.bank(
        app.vm
            .find_user(USER_ID)
            .map_or(0, |user| user.proc.bank1_select),
    );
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
            let info = memory::word_info(&app.vm, address)?;
            format!("{}: {}", info.name, info.description)
        };
        let row = row_index(app, address)?;
        let offset = usize::from(address % 4);
        let group = grouping(&app.vm, address & !3);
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
    let palette = *palette;
    let entity = cx.entity();
    let paint_rows = rows.clone();
    let hover_rows = rows.clone();
    let click_rows = rows.clone();
    let content_height = px(rows.len() as f32 * ROW_HEIGHT);

    let mut row_index = 0;
    let headers = SECTIONS
        .iter()
        .enumerate()
        .map(|(section, &(_, start, end))| {
            let element = header(app, section, row_index, &palette, cx);
            row_index += 1;
            if app.memory_view.expanded[section] {
                row_index += usize::from((end - start) / 4);
            }
            element
        })
        .collect::<Vec<_>>();

    let viewport = div()
        .id("memory-scroll")
        .debug_selector(|| "memory-scroll-viewport".into())
        .size_full()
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
                        .vm
                        .find_user(USER_ID)
                        .map_or(0, |user| user.proc.bank1_select);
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
                                            value: memory::value(&app.vm, address, bank),
                                            selected: app.memory_view.selected.contains(&location),
                                            link,
                                            info: memory::word_info(&app.vm, address),
                                        }
                                    });
                                    Some(PaintedRow {
                                        index,
                                        address,
                                        grouping: grouping(&app.vm, address),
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
                            rows
                        },
                        move |bounds, rows, window, cx| {
                            for row in rows {
                                paint_row(bounds, &row, &palette, window, cx);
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
        .overflow_hidden()
        .child(viewport)
        .vertical_scrollbar(&scroll)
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
            .vm
            .find_user(USER_ID)
            .map_or(0, |user| user.proc.bank1_select);
        let bank = app.memory_view.bank(active);
        let label = if (MEM_BLOCK_START..MEM_BLOCK_END).contains(&usize::from(bank)) {
            format!(
                "Bank {}{}",
                bank - MEM_BLOCK_START as u16,
                if app.memory_view.bank_override.is_none() {
                    " active"
                } else {
                    " viewed"
                }
            )
        } else {
            format!("Bank {bank:04X} unmapped")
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
                            .vm
                            .find_user(USER_ID)
                            .map_or(0, |user| user.proc.bank1_select);
                        this.memory_view.bank_override = Some(
                            this.memory_view
                                .bank(active)
                                .saturating_sub(1)
                                .clamp(MEM_BLOCK_START as u16, (MEM_BLOCK_END - 1) as u16),
                        );
                        cx.notify();
                    })),
            )
            .child(div().child(label))
            .child(
                div()
                    .id("bank-next")
                    .debug_selector(|| "memory-bank-next".into())
                    .cursor_pointer()
                    .px_1()
                    .child("▶")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let active = this
                            .vm
                            .find_user(USER_ID)
                            .map_or(0, |user| user.proc.bank1_select);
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
                    .text_color(palette.accent_foreground)
                    .child("Follow Active")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.memory_view.bank_override = None;
                        cx.notify();
                    })),
            );
    }
    row
}

fn paint_text(text: String, origin: Point<Pixels>, color: Hsla, window: &mut Window, cx: &mut App) {
    let text: SharedString = text.into();
    let mut font = window.text_style().font();
    font.family = "monospace".into();
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(text, px(11.), &[run], None);
    if let Err(error) = line.paint(origin, px(ROW_HEIGHT), TextAlign::Left, None, window, cx) {
        eprintln!("Could not paint memory text: {error}");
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

fn paint_row(
    bounds: Bounds<Pixels>,
    row: &PaintedRow,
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
            let (text, color) = word_presentation(word.value, palette);
            paint_text(text, point(word_left + px(3.), y), color, window, cx);
            if let Some(color) = underline_color(word.selected, word.link, palette) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(word_left, y + px(ROW_HEIGHT - 4.)),
                        size(px(WORD_WIDTH), px(2.)),
                    ),
                    color,
                ));
            }
            if let Some(info) = &word.info {
                paint_text(
                    info.name.clone(),
                    point(
                        bounds.left() + px(ROW_WIDTH + 8. + index as f32 * WORD_WIDTH),
                        y,
                    ),
                    palette.muted_foreground,
                    window,
                    cx,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut vm = SimulationVM::new();
        vm.make_user(USER_ID);
        assert_eq!(grouping(&vm, 0x304), VectorGrouping::TripleLast);
        assert_eq!(grouping(&vm, 0x328), VectorGrouping::Words);
        vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4040;
        assert_eq!(grouping(&vm, 0x328), VectorGrouping::TripleLast);
        vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4050;
        assert_eq!(grouping(&vm, 0x328), VectorGrouping::Words);
        assert_eq!(grouping(&vm, 0x32c), VectorGrouping::TripleLast);
    }
}
