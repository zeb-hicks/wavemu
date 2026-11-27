use gpui_kit::{Div, Hsla, IntoElement, div, prelude::*, px, rgb};

use crate::app::theme::Palette;

pub(in crate::app::ui) fn panel(title: &'static str, palette: &Palette) -> Div {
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

pub(in crate::app::ui) fn label(text: &str, emphasized: bool, palette: &Palette) -> Div {
    let element = div().text_size(px(12.)).child(text.to_owned());
    if emphasized {
        element
            .text_color(palette.accent_foreground)
            .font_weight(gpui_kit::FontWeight::BOLD)
    } else {
        element.text_color(palette.muted_foreground)
    }
}

fn rgb565_color(value: u16) -> Hsla {
    if value == 0 {
        return rgb(0x404040).into();
    }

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

pub(in crate::app::ui) fn vector_register(name: &str, values: [u16; 4], palette: &Palette) -> Div {
    vector_register_with(
        register_name(name, px(24.)),
        values.map(Some),
        palette,
        |_, cell| cell,
    )
}

pub(in crate::app::ui) fn vector_register_with<N, F, E>(
    name: N,
    values: [Option<u16>; 4],
    palette: &Palette,
    mut customize_cell: F,
) -> Div
where
    N: IntoElement,
    F: FnMut(usize, Div) -> E,
    E: IntoElement,
{
    register_frame(palette)
        .child(name)
        .children(values.into_iter().enumerate().map(|(index, value)| {
            let cell = div()
                .flex_1()
                .px_1()
                .py_1()
                .bg(palette.background)
                .border_l_1()
                .border_color(palette.border)
                .text_center()
                .text_color(value.map_or(palette.foreground, rgb565_color))
                .child(value.map_or_else(|| "----".to_owned(), |value| format!("{value:04X}")));
            customize_cell(index, cell)
        }))
}

fn register_frame(palette: &Palette) -> Div {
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
}

pub(in crate::app::ui) fn register_name(name: &str, width: gpui_kit::Pixels) -> Div {
    div()
        .w(width)
        .flex_shrink_0()
        .px_1()
        .py_1()
        .text_center()
        .child(name.to_owned())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, TestAppContext, div, prelude::*, rgb};

    use super::{rgb565_color, vector_register_with};
    use crate::app::{install_theme, theme::Palette};

    #[test]
    fn rgb565_color_keeps_nonzero_channels_in_the_visible_range() {
        assert_eq!(rgb565_color(0x0001), Hsla::from(rgb(0x808083)));
        assert_eq!(rgb565_color(0xf800), Hsla::from(rgb(0xff8080)));
        assert_eq!(rgb565_color(0x07e0), Hsla::from(rgb(0x80ff80)));
        assert_eq!(rgb565_color(0x001f), Hsla::from(rgb(0x8080ff)));
    }

    #[test]
    fn zero_value_is_half_as_bright() {
        assert_eq!(rgb565_color(0), Hsla::from(rgb(0x404040)));
    }

    #[gpui_kit::test]
    fn vector_cells_color_values_and_keep_unavailable_values_neutral(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            install_theme(cx);
            let palette = Palette::from_global(cx);
            let mut colors = Vec::new();
            let _row = vector_register_with(
                div(),
                [Some(0xf800), None, Some(0x001f), Some(0)],
                &palette,
                |_, mut cell| {
                    colors.push(cell.style().text.color);
                    cell
                },
            );
            assert_eq!(
                colors,
                [
                    Some(Hsla::from(rgb(0xff8080))),
                    Some(palette.foreground),
                    Some(Hsla::from(rgb(0x8080ff))),
                    Some(Hsla::from(rgb(0x404040))),
                ]
            );
        });
    }
}
