use std::{fmt::Display, ops::Range, rc::Rc};

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Context, Div, IntoElement, MouseButton, MouseDownEvent, div, prelude::*, px, uniform_list,
};
use meivm2::{MEM_BLOCK_END, MEM_BLOCK_START, SimulationVM};

use crate::app::{
    CodeAddress, CodeRegion, USER_ID, WaveApp,
    memory::{self, Row, SECTIONS},
    theme::{Palette, memory_link_color},
};

use super::components::{VectorGrouping, register_name, vector_register_with};

pub(super) fn render(
    app: &mut WaveApp,
    palette: &Palette,
    cx: &mut Context<WaveApp>,
) -> impl IntoElement {
    let rows = Rc::new(app.memory_view.rows());
    let count = rows.len();
    let palette = *palette;
    let current = app
        .loaded_source
        .as_ref()
        .is_some_and(|source| app.editor.read(cx).text().to_string() == *source);
    let list = uniform_list(
        "memory-list",
        count,
        cx.processor(move |app, range: Range<usize>, _, cx| {
            range
                .map(|index| match rows[index] {
                    Row::Header(section) => header(app, section, &palette, cx),
                    Row::Words(address) => words(app, address, current, &palette, cx),
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.memory_view.scroll)
    .h_full()
    .w_full();

    // The virtual list owns its scroll handle, which source navigation also uses.
    div().size_full().overflow_scrollbar().child(
        div()
            .relative()
            .size_full()
            .min_w(px(220.))
            .debug_selector(|| "memory-scroll-viewport".into())
            .child(list)
            .vertical_scrollbar(&app.memory_view.scroll),
    )
}

fn header(app: &WaveApp, section: usize, palette: &Palette, cx: &mut Context<WaveApp>) -> Div {
    let expanded = app.memory_view.expanded[section];
    let (name, start, end) = SECTIONS[section];
    let mut row = div()
        .h(px(24.))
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
                    "{} {name}  {start:04X}–{:04X}",
                    if expanded { "▾" } else { "▸" },
                    end - 1
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.memory_view.expanded[section] = !this.memory_view.expanded[section];
                    cx.notify();
                })),
        );
    if section == 2 {
        let active = app
            .vm
            .find_user(USER_ID)
            .map_or(0, |user| user.proc.bank1_select);
        let bank = app.memory_view.bank(active);
        let valid = (MEM_BLOCK_START..MEM_BLOCK_END).contains(&usize::from(bank));
        let bank_text = if valid {
            let allocated = app
                .vm
                .find_user(USER_ID)
                .is_some_and(|user| usize::from(bank) - MEM_BLOCK_START < user.mem_blocks.len());
            format!(
                "Bank {} (ID {bank:04X}){}{}",
                bank - MEM_BLOCK_START as u16,
                if app.memory_view.bank_override.is_none() {
                    " active"
                } else {
                    " viewed"
                },
                if allocated {
                    ""
                } else {
                    " · unallocated, zero-filled"
                }
            )
        } else {
            format!("Active bank {bank:04X} unmapped")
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
                        let current = this.memory_view.bank(active);
                        this.memory_view.bank_override = Some(
                            current
                                .saturating_sub(1)
                                .clamp(MEM_BLOCK_START as u16, (MEM_BLOCK_END - 1) as u16),
                        );
                        cx.notify();
                    })),
            )
            .child(div().child(bank_text))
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
                        let current = this.memory_view.bank(active);
                        this.memory_view.bank_override = Some(
                            current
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

fn words(
    app: &WaveApp,
    address: u16,
    current: bool,
    palette: &Palette,
    cx: &mut Context<WaveApp>,
) -> Div {
    let active = app
        .vm
        .find_user(USER_ID)
        .map_or(0, |user| user.proc.bank1_select);
    let bank = app.memory_view.bank(active);
    let words = std::array::from_fn::<_, 4, _>(|offset| {
        let word_address = address + offset as u16;
        let location = CodeAddress {
            region: if (0x0100..0x0300).contains(&word_address) {
                CodeRegion::Bank(bank)
            } else {
                CodeRegion::Private
            },
            address: word_address,
        };
        let value = memory::value(&app.vm, word_address, bank);
        let name = memory::word_name(&app.vm, word_address);
        let mapping = current
            .then(|| {
                app.loaded_word_map
                    .iter()
                    .find(|word| word.location == location)
            })
            .flatten();
        let link = mapping.map(|word| word.dim_link);
        let line = mapping.and_then(|word| {
            app.loaded_source.as_ref().map(|source| {
                source.as_bytes()[..word.source.start]
                    .iter()
                    .filter(|&&byte| byte == b'\n')
                    .count()
                    + 1
            })
        });
        (location, value, name, link, line)
    });
    let names = std::array::from_fn(|i| words[i].2.clone());
    let lines = std::array::from_fn(|i| words[i].4);
    let details = row_details(&names, &lines);
    let name = register_name(&format!("{address:04X}"), px(55.));
    let values = std::array::from_fn(|i| words[i].1);
    let row = vector_register_with(
        Some(name),
        values,
        grouping(&app.vm, address),
        palette,
        |range, cell| {
            let (location, _, _, link, _) = &words[range.start];
            let location = *location;
            let word_address = location.address;
            let selected = cell_is_selected(
                &app.memory_view.selected,
                words[range].iter().map(|word| word.0),
            );
            cell.id(("memory-word", usize::from(word_address)))
                .debug_selector(move || format!("memory-word-{word_address:04x}"))
                .relative()
                .when(selected, |cell| {
                    cell.border_1().border_color(palette.accent_foreground)
                })
                .when_some(*link, |cell, dimmed| {
                    cell.child(
                        div()
                            .debug_selector(move || format!("memory-link-{word_address:04x}"))
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(2.))
                            .bg(memory_link_color(palette.accent, dimmed)),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        if event.modifiers.control && !event.modifiers.alt && !event.modifiers.shift
                        {
                            this.navigate_from_memory(location, window, cx);
                        }
                    }),
                )
        },
    )
    .w(px(220.))
    .min_w(px(220.))
    .debug_selector(move || format!("memory-vector-{address:04x}"));
    let mut layout = div()
        .h(px(24.))
        .w_full()
        .min_w(px(220.))
        .grid()
        .grid_cols_max_content(2)
        .gap_2()
        .child(row);
    if let Some(details) = details {
        let tooltip = details.clone();
        layout = layout.child(
            div()
                .id(("memory-info", usize::from(address)))
                .debug_selector(move || format!("memory-info-{address:04x}"))
                .min_w_0()
                .text_size(px(11.))
                .text_color(palette.muted_foreground)
                .truncate()
                .child(details)
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx)),
        );
    }
    layout
}

fn grouping(vm: &SimulationVM, address: u16) -> VectorGrouping {
    match memory::module_word(vm, address) {
        Some((1 | 2, 4)) | Some((0x4050, 12)) => VectorGrouping::TripleLast,
        Some((0x4040, word @ 8..=28)) if word % 4 == 0 => VectorGrouping::TripleLast,
        _ => VectorGrouping::Words,
    }
}

fn cell_is_selected(
    selected: &[CodeAddress],
    locations: impl Iterator<Item = CodeAddress>,
) -> bool {
    locations
        .into_iter()
        .any(|location| selected.contains(&location))
}

fn row_details(names: &[Option<String>; 4], lines: &[Option<usize>; 4]) -> Option<String> {
    let register = names[0].as_deref().and_then(|name| name.strip_suffix(".X"));
    let register = register.filter(|prefix| {
        ["X", "Y", "Z", "W"]
            .iter()
            .enumerate()
            .all(|(i, lane)| names[i].as_deref() == Some(format!("{prefix}.{lane}").as_str()))
    });
    let name = register.map(str::to_owned).or_else(|| lane_labels(names));
    let line_names = lines.map(|line| line.map(|line| format!("L{line}")));
    match (name, lane_labels(&line_names)) {
        (Some(name), Some(lines)) => Some(format!("{name}  {lines}")),
        (Some(name), None) => Some(name),
        (None, Some(lines)) => Some(lines),
        (None, None) => None,
    }
}

fn lane_labels<T: PartialEq + Display>(values: &[Option<T>; 4]) -> Option<String> {
    let lanes = ['X', 'Y', 'Z', 'W'];
    let mut labels = Vec::new();
    for (index, value) in values.iter().enumerate() {
        let Some(value) = value else { continue };
        if values[..index]
            .iter()
            .any(|previous| previous.as_ref() == Some(value))
        {
            continue;
        }
        let matching: String = values
            .iter()
            .enumerate()
            .filter_map(|(i, other)| (other.as_ref() == Some(value)).then_some(lanes[i]))
            .collect();
        labels.push(if matching.len() == 4 {
            value.to_string()
        } else {
            format!("{matching}:{value}")
        });
    }
    (!labels.is_empty()).then(|| labels.join(" "))
}

#[cfg(test)]
mod tests {
    use meivm2::SimulationVM;

    use super::{VectorGrouping, cell_is_selected, grouping, row_details};
    use crate::app::{CodeAddress, CodeRegion, USER_ID};

    #[test]
    fn joined_cell_is_selected_for_any_constituent() {
        let locations = [0x32d, 0x32e, 0x32f].map(|address| CodeAddress {
            region: CodeRegion::Private,
            address,
        });
        for location in locations {
            assert!(cell_is_selected(&[location], locations.into_iter()));
        }
        assert!(!cell_is_selected(&[], locations.into_iter()));
        assert!(!cell_is_selected(
            &[CodeAddress {
                region: CodeRegion::Bank(1),
                address: 0x32e
            }],
            locations.into_iter()
        ));
    }

    #[test]
    fn groups_only_known_multiword_module_values() {
        let mut vm = SimulationVM::new();
        assert_eq!(grouping(&vm, 0x304), VectorGrouping::Words);
        vm.make_user(USER_ID);
        assert_eq!(grouping(&vm, 0x304), VectorGrouping::TripleLast);
        assert_eq!(grouping(&vm, 0x308), VectorGrouping::Words);
        vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4040;
        for offset in (8..=28).step_by(4) {
            assert_eq!(grouping(&vm, 0x320 + offset), VectorGrouping::TripleLast);
        }
        assert_eq!(grouping(&vm, 0x324), VectorGrouping::Words);
        vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4050;
        assert_eq!(grouping(&vm, 0x32c), VectorGrouping::TripleLast);
        assert_eq!(grouping(&vm, 0x328), VectorGrouping::Words);
        vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 2;
        assert_eq!(grouping(&vm, 0x324), VectorGrouping::TripleLast);
        assert_eq!(grouping(&vm, 0x104), VectorGrouping::Words);
    }

    #[test]
    fn row_details_describe_registers_and_linked_source_lines() {
        let names = ["C0.X", "C0.Y", "C0.Z", "C0.W"].map(|name| Some(name.to_owned()));
        assert_eq!(row_details(&names, &[None; 4]).as_deref(), Some("C0"));
        let names = [Some("CSTA".to_owned()), Some("CID".to_owned()), None, None];
        assert_eq!(
            row_details(&names, &[Some(4), Some(4), None, Some(5)]).as_deref(),
            Some("X:CSTA Y:CID  XY:L4 W:L5")
        );
        assert_eq!(row_details(&[None, None, None, None], &[None; 4]), None);
        assert_eq!(
            row_details(&[None, None, None, None], &[Some(42); 4]).as_deref(),
            Some("L42")
        );
    }
}
