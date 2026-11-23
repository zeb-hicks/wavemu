use gpui_kit::{Div, div, prelude::*, px, rgb};

use crate::app::VmRunState;

pub(super) fn panel(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(rgb(0x111827))
        .rounded_md()
        .child(label(title, true))
}

pub(super) fn label(text: &str, emphasized: bool) -> Div {
    let element = div().text_size(px(12.)).child(text.to_owned());
    if emphasized {
        element
            .text_color(rgb(0x93c5fd))
            .font_weight(gpui_kit::FontWeight::BOLD)
    } else {
        element.text_color(rgb(0x9ca3af))
    }
}

pub(super) fn mono_label(text: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_family("monospace")
        .child(text.to_owned())
}

pub(super) fn button(text: &'static str) -> Div {
    div()
        .px_3()
        .py_2()
        .bg(rgb(0x1d4ed8))
        .rounded_md()
        .cursor_pointer()
        .text_size(px(12.))
        .child(text)
}

pub(super) fn run_state_indicator(state: VmRunState) -> Div {
    let (background, foreground) = match state {
        VmRunState::Halted => (0x374151, 0xd1d5db),
        VmRunState::Running => (0x14532d, 0x86efac),
        VmRunState::Breakpoint(_) => (0x7f1d1d, 0xfca5a5),
    };

    div()
        .px_2()
        .py_2()
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .rounded_md()
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .child(state.label())
}
