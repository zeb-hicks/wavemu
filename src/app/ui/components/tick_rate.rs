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
    let palette = palette.clone();
    let theme = Theme::global(cx);
    let tick_rate_focused = input_state.read(cx).focus_handle(cx).is_focused(window);
    let tick_rate_border = if tick_rate_focused {
        theme.ring
    } else {
        palette.border
    };
    let button_background = theme.tokens.button;
    let button_hover = theme.tokens.button_hover;
    let button_active = theme.tokens.button_active;
    let button_foreground = theme.button_foreground;
    let button_border = theme.input;

    div().w(px(144.)).flex_shrink_0().child(
        div()
            .w_full()
            .h(px(32.))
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
                            .bg(button_background)
                            .text_color(button_foreground)
                            .border_r_1()
                            .border_color(button_border)
                            .active(move |style| style.bg(button_active))
                            .hover(move |style| style.bg(button_hover))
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
                            .bg(button_background)
                            .text_color(button_foreground)
                            .border_l_1()
                            .border_color(button_border)
                            .active(move |style| style.bg(button_active))
                            .hover(move |style| style.bg(button_hover))
                            .child("+")
                    }),
            ),
    )
}
