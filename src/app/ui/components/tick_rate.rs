use gpui_kit::base::NumberInput as BaseNumberInput;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Theme, ThemeStyled};
use gpui_kit::{Context, Entity, Focusable, IntoElement, TextAlign, Window, div, prelude::*, px};

use crate::app::{WaveApp, theme::Palette};

pub fn tick_rate_control(
    input_state: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<WaveApp>,
    palette: &Palette,
) -> impl IntoElement {
    let palette = *palette;
    let tick_rate_focused = input_state.read(cx).focus_handle(cx).is_focused(window);
    let tick_rate_border = if tick_rate_focused {
        Theme::global(cx).ring
    } else {
        palette.border
    };

    div().w(px(144.)).flex_shrink_0().child(
        div()
            .w_full()
            .h(px(37.))
            .bg(palette.surface)
            .text_color(palette.foreground)
            .border_1()
            .border_color(tick_rate_border)
            .rounded(palette.radius)
            .overflow_hidden()
            .hover(move |style| style.bg(palette.background))
            .when(tick_rate_focused, |this| this.focus_ring_style(window, cx))
            .child(
                BaseNumberInput::new(input_state)
                    .size_full()
                    .accessibility_label("Run tick rate in ticks per second")
                    .decrement_button(move |button| {
                        button
                            .w(px(28.))
                            .h_full()
                            .bg(palette.button)
                            .text_color(palette.button_foreground)
                            .border_r_1()
                            .border_color(palette.border)
                            .hover(move |style| style.bg(palette.button_hover))
                            .child("-")
                    })
                    .input(
                        Input::new(input_state)
                            .appearance(false)
                            .focus_bordered(false)
                            .bg(palette.surface)
                            .text_color(palette.foreground)
                            .text_align(TextAlign::Center)
                            .suffix(div().text_color(palette.muted_foreground).child("t/s")),
                    )
                    .increment_button(move |button| {
                        button
                            .w(px(28.))
                            .h_full()
                            .bg(palette.button)
                            .text_color(palette.button_foreground)
                            .border_l_1()
                            .border_color(palette.border)
                            .hover(move |style| style.bg(palette.button_hover))
                            .child("+")
                    }),
            ),
    )
}
