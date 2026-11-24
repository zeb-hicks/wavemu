mod components;
mod debugger;

use super::WaveApp;
use super::theme::Palette;
use components::{button, label, run_state_indicator};
use gpui_kit::component::input::{Editor, NumberInput};
use gpui_kit::{Context, IntoElement, Render, Window, div, prelude::*, px, relative};

impl Render for WaveApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.clone();
        let palette = Palette::from_global(cx);
        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .gap_4()
            .p_4()
            .bg(palette.background)
            .text_color(palette.foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(button("Open", &palette).id("open"))
                            .child(button("Save", &palette).id("save"))
                            .child(button("Save As", &palette).id("save-as"))
                            .child(div().w(px(1.)).h(px(24.)).bg(palette.border))
                            .child(button("Authenticate", &palette).id("authenticate"))
                            .child(button("Upload", &palette).id("upload")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(run_state_indicator(
                                self.run_state,
                                self.execution_delay(),
                                &palette,
                            ))
                            .child(
                                button("Step", &palette)
                                    .id("step")
                                    .on_click(cx.listener(|this, _, _, cx| this.step(cx))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_0()
                                    .child(
                                        button("Run", &palette)
                                            .id("run")
                                            .rounded_tr(px(0.))
                                            .rounded_br(px(0.))
                                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                                    )
                                    .child(
                                        div().w(px(144.)).flex_shrink_0().child(
                                            NumberInput::new(&self.tick_rate_input)
                                                .w_full()
                                                .rounded_tl(px(0.))
                                                .rounded_bl(px(0.))
                                                .suffix(label("t/s", false, &palette))
                                                .accessibility_label(
                                                    "Run tick rate in ticks per second",
                                                ),
                                        ),
                                    ),
                            )
                            .child(
                                button("Halt", &palette)
                                    .id("halt")
                                    .on_click(cx.listener(|this, _, _, cx| this.halt(cx))),
                            )
                            .child(
                                button("Restart", &palette)
                                    .id("restart")
                                    .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap_2()
                            .child(label("PROGRAM.S", true, &palette))
                            .child(
                                div()
                                    .flex_1()
                                    .bg(palette.surface)
                                    .border_1()
                                    .border_color(palette.input_border)
                                    .rounded(palette.radius)
                                    .child(
                                        Editor::new(&self.editor).h(relative(1.)).bordered(false),
                                    ),
                            )
                            .child(label(&status, false, &palette)),
                    )
                    .child(debugger::render(self, &palette)),
            )
    }
}
