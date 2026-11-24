use gpui_kit::{Div, div, prelude::*, px};

use crate::app::{VmRunState, theme::Palette};

pub(in crate::app::ui) fn button(text: &'static str, palette: &Palette) -> Div {
    let hover = palette.button_hover;
    div()
        .px_3()
        .py_2()
        .bg(palette.button)
        .text_color(palette.button_foreground)
        .border_1()
        .border_color(palette.border)
        .rounded(palette.radius)
        .cursor_pointer()
        .text_size(px(12.))
        .hover(move |style| style.bg(hover))
        .child(text)
}

pub(in crate::app::ui) fn run_state_indicator(
    state: VmRunState,
    execution_delay: u32,
    palette: &Palette,
) -> Div {
    let (background, foreground, label) = if execution_delay > 0 {
        (
            palette.warning,
            palette.warning_foreground,
            format!("SLEEPING {execution_delay} TICKS"),
        )
    } else {
        let (background, foreground) = match state {
            VmRunState::Halted => (palette.surface, palette.muted_foreground),
            VmRunState::Running => (palette.success, palette.success_foreground),
            VmRunState::Breakpoint(_) => (palette.danger, palette.danger_foreground),
        };
        (background, foreground, state.label())
    };

    div()
        .px_2()
        .py_2()
        .bg(background)
        .text_color(foreground)
        .border_1()
        .border_color(palette.border)
        .rounded(palette.radius)
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .child(label)
}
