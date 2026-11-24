mod tick_rate;

use gpui_kit::{Div, Hsla, div, prelude::*, px, rgb};

use crate::app::{VmRunState, theme::Palette};

pub(super) use tick_rate::tick_rate_control;

pub(super) fn panel(title: &'static str, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(palette.surface)
        .border_1()
        .border_color(palette.border)
        .rounded(palette.radius)
        .child(label(title, true, palette))
}

pub(super) fn label(text: &str, emphasized: bool, palette: &Palette) -> Div {
    let element = div().text_size(px(12.)).child(text.to_owned());
    if emphasized {
        element
            .text_color(palette.accent_foreground)
            .font_weight(gpui_kit::FontWeight::BOLD)
    } else {
        element.text_color(palette.muted_foreground)
    }
}

pub(super) fn mono_label(text: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_family("monospace")
        .child(text.to_owned())
}

fn rgb565_color(value: u16) -> Hsla {
    let red = u32::from((value >> 11) & 0x1f);
    let green = u32::from((value >> 5) & 0x3f);
    let blue = u32::from(value & 0x1f);
    let red = (red << 3) | (red >> 2);
    let green = (green << 2) | (green >> 4);
    let blue = (blue << 3) | (blue >> 2);
    let scale_channel = |channel| 128 + (channel * 127 / 255);
    let red = scale_channel(red);
    let green = scale_channel(green);
    let blue = scale_channel(blue);

    rgb((red << 16) | (green << 8) | blue).into()
}

pub(super) fn vector_register(name: &str, values: [u16; 4], palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .font_family("monospace")
        .text_size(px(11.))
        .bg(palette.surface)
        .border_1()
        .border_color(palette.border)
        .rounded(palette.radius)
        .h(px(20.))
        .overflow_hidden()
        .child(
            div()
                .w(px(24.))
                .flex_shrink_0()
                .px_1()
                .py_1()
                .text_center()
                .child(name.to_owned()),
        )
        .children(values.into_iter().map(|value| {
            div()
                .flex_1()
                .px_1()
                .py_1()
                .bg(palette.background)
                .border_l_1()
                .border_color(palette.border)
                .text_center()
                .text_color(rgb565_color(value))
                .child(format!("{value:04X}"))
        }))
}

pub(super) fn button(text: &'static str, palette: &Palette) -> Div {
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

pub(super) fn run_state_indicator(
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

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, rgb};

    use super::rgb565_color;

    #[test]
    fn rgb565_color_keeps_each_channel_in_the_visible_range() {
        assert_eq!(rgb565_color(0x0000), Hsla::from(rgb(0x808080)));
        assert_eq!(rgb565_color(0xf800), Hsla::from(rgb(0xff8080)));
        assert_eq!(rgb565_color(0x07e0), Hsla::from(rgb(0x80ff80)));
        assert_eq!(rgb565_color(0x001f), Hsla::from(rgb(0x8080ff)));
    }
}
