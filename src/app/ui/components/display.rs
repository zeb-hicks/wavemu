use std::ops::Range;

use gpui_kit::{Div, Hsla, IntoElement, div, prelude::*, px, relative, rgb};

use crate::app::theme::Palette;

pub(in crate::app::ui) fn panel(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(palette.surface)
        .border_1()
        .border_color(palette.border)
        .rounded(palette.radius)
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
/// Ordered partitions of the four source components.
pub(in crate::app::ui) enum VectorGrouping {
    #[default]
    Words,
    PairFirst,
    PairMiddle,
    PairLast,
    Pairs,
    TripleFirst,
    TripleLast,
    Quad,
}

impl VectorGrouping {
    pub(in crate::app::ui) fn ranges(self) -> &'static [(usize, usize)] {
        match self {
            Self::Words => &[(0, 1), (1, 2), (2, 3), (3, 4)],
            Self::PairFirst => &[(0, 2), (2, 3), (3, 4)],
            Self::PairMiddle => &[(0, 1), (1, 3), (3, 4)],
            Self::PairLast => &[(0, 1), (1, 2), (2, 4)],
            Self::Pairs => &[(0, 2), (2, 4)],
            Self::TripleFirst => &[(0, 3), (3, 4)],
            Self::TripleLast => &[(0, 1), (1, 4)],
            Self::Quad => &[(0, 4)],
        }
    }

    #[cfg(test)]
    fn split_on_difference<T: PartialEq>(self, values: &[T; 4]) -> Self {
        let joined = std::array::from_fn::<_, 3, _>(|index| {
            values[index] == values[index + 1]
                && self
                    .ranges()
                    .iter()
                    .any(|&(start, end)| start <= index && index + 1 < end)
        });
        match joined {
            [false, false, false] => Self::Words,
            [true, false, false] => Self::PairFirst,
            [false, true, false] => Self::PairMiddle,
            [false, false, true] => Self::PairLast,
            [true, false, true] => Self::Pairs,
            [true, true, false] => Self::TripleFirst,
            [false, true, true] => Self::TripleLast,
            [true, true, true] => Self::Quad,
        }
    }
}

pub(in crate::app::ui) fn vector_register(
    name: Option<&str>,
    values: [u16; 4],
    grouping: VectorGrouping,
    palette: &Palette,
) -> Div {
    vector_register_with(
        name.map(|name| register_name(name, px(24.))),
        values.map(Some),
        grouping,
        palette,
        |_, cell| cell,
    )
}

/// The callback receives the original component range, before display order is reversed.
pub(in crate::app::ui) fn vector_register_with<N, F, E>(
    name: Option<N>,
    values: [Option<u16>; 4],
    grouping: VectorGrouping,
    palette: &Palette,
    mut customize_cell: F,
) -> Div
where
    N: IntoElement,
    F: FnMut(Range<usize>, Div) -> E,
    E: IntoElement,
{
    vector_register_cells(name, grouping, palette, |range, cell| {
        let cell = cell.children(
            cell_words(&values, range.clone(), palette)
                .map(|(text, color)| div().text_color(color).child(text)),
        );
        customize_cell(range, cell)
    })
}

pub(in crate::app::ui) fn vector_register_cells<N, F, E>(
    name: Option<N>,
    grouping: VectorGrouping,
    palette: &Palette,
    mut customize_cell: F,
) -> Div
where
    N: IntoElement,
    F: FnMut(Range<usize>, Div) -> E,
    E: IntoElement,
{
    register_frame(palette)
        .children(name)
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .children(grouping.ranges().iter().map(|&(start, end)| {
                    let cell = div()
                        .flex()
                        .justify_center()
                        .items_center()
                        .w(relative((end - start) as f32 / 4.))
                        .px_1()
                        .py_1()
                        .bg(palette.background)
                        .border_l_1()
                        .border_color(palette.border);
                    customize_cell(start..end, cell)
                })),
        )
}

fn cell_words<'a>(
    values: &'a [Option<u16>; 4],
    range: Range<usize>,
    palette: &'a Palette,
) -> impl Iterator<Item = (String, Hsla)> + 'a {
    range
        .rev()
        .map(|index| word_presentation(values[index], palette))
}

pub(in crate::app::ui) fn word_presentation(
    value: Option<u16>,
    palette: &Palette,
) -> (String, Hsla) {
    (
        value.map_or_else(|| "----".to_owned(), |value| format!("{value:04X}")),
        value.map_or(palette.foreground, rgb565_color),
    )
}

fn register_frame(palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .font_family(palette.mono_font.clone())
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
    use gpui_kit::{Hsla, Styled, TestAppContext, div, rgb};

    use super::{
        VectorGrouping, cell_words, register_frame, rgb565_color, vector_register_with,
        word_presentation,
    };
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
            gpui_kit::component::Theme::update(cx, |theme| {
                theme.mono_font_family = "Test Mono".into();
            });
            let palette = Palette::from_global(cx);
            assert_eq!(
                register_frame(&palette).style().text.font_family.as_ref(),
                Some(&gpui_kit::SharedString::from("Test Mono"))
            );
            let mut ranges = Vec::new();
            let _row = vector_register_with(
                None::<gpui_kit::Div>,
                [Some(0xf800), None, Some(0x001f), Some(0)],
                VectorGrouping::TripleLast,
                &palette,
                |range, cell| {
                    ranges.push(range);
                    cell
                },
            );
            assert_eq!(ranges, [0..1, 1..4]);
            assert_eq!(
                word_presentation(Some(0xf800), &palette),
                ("F800".into(), rgb565_color(0xf800))
            );
            assert_eq!(
                word_presentation(None, &palette),
                ("----".into(), palette.foreground)
            );
            assert_eq!(
                cell_words(&[Some(0x1234), None, Some(0xabcd), Some(0)], 0..4, &palette)
                    .collect::<Vec<_>>(),
                [
                    ("0000".into(), rgb565_color(0)),
                    ("ABCD".into(), rgb565_color(0xabcd)),
                    ("----".into(), palette.foreground),
                    ("1234".into(), rgb565_color(0x1234)),
                ]
            );
            let _named = vector_register_with(
                Some(div()),
                [None; 4],
                VectorGrouping::Words,
                &palette,
                |_, cell| cell,
            );
            for grouping in [
                VectorGrouping::Words,
                VectorGrouping::PairFirst,
                VectorGrouping::PairMiddle,
                VectorGrouping::PairLast,
                VectorGrouping::Pairs,
                VectorGrouping::TripleFirst,
                VectorGrouping::TripleLast,
                VectorGrouping::Quad,
            ] {
                let mut actual = Vec::new();
                let _row = vector_register_with(
                    None::<gpui_kit::Div>,
                    [None; 4],
                    grouping,
                    &palette,
                    |range, cell| {
                        actual.push(range);
                        cell
                    },
                );
                let expected: Vec<_> = grouping
                    .ranges()
                    .iter()
                    .map(|&(start, end)| start..end)
                    .collect();
                assert_eq!(actual, expected);
            }
        });
    }

    #[test]
    fn groupings_cover_exactly_the_contiguous_partitions() {
        use VectorGrouping::*;
        for (grouping, expected) in [
            (Words, vec![1, 1, 1, 1]),
            (PairFirst, vec![2, 1, 1]),
            (PairMiddle, vec![1, 2, 1]),
            (PairLast, vec![1, 1, 2]),
            (Pairs, vec![2, 2]),
            (TripleFirst, vec![3, 1]),
            (TripleLast, vec![1, 3]),
            (Quad, vec![4]),
        ] {
            let ranges = grouping.ranges();
            assert_eq!(
                ranges
                    .iter()
                    .map(|&(start, end)| end - start)
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(ranges.first().unwrap().0, 0);
            assert_eq!(ranges.last().unwrap().1, 4);
            assert!(ranges.windows(2).all(|pair| pair[0].1 == pair[1].0));
        }
    }

    #[test]
    fn grouping_splits_differing_values_without_joining_across_boundaries() {
        use VectorGrouping::*;
        assert_eq!(
            TripleLast.split_on_difference(&["a", "b", "b", "b"]),
            TripleLast
        );
        assert_eq!(
            TripleLast.split_on_difference(&["a", "b", "c", "c"]),
            PairLast
        );
        assert_eq!(
            TripleLast.split_on_difference(&["a", "b", "b", "c"]),
            PairMiddle
        );
        assert_eq!(TripleLast.split_on_difference(&["a", "b", "c", "d"]), Words);
        assert_eq!(Words.split_on_difference(&["a"; 4]), Words);
        assert_eq!(Pairs.split_on_difference(&["a"; 4]), Pairs);
    }
}
