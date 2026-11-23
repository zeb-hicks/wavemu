mod components;
mod debugger;

use super::WaveApp;
use components::{button, label, run_state_indicator};
use gpui_kit::component::input::{Editor, NumberInput};
use gpui_kit::{Context, IntoElement, Render, Window, div, prelude::*, px, relative, rgb};

impl Render for WaveApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.clone();
        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .gap_4()
            .p_4()
            .bg(rgb(0x0b1020))
            .text_color(rgb(0xe5e7eb))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                    .child("WAVE2 STUDIO"),
                            )
                            .child(label("Assembly editor | emulator debugger", false)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(run_state_indicator(self.run_state))
                                    .child(
                                        button("Step")
                                            .id("step")
                                            .on_click(cx.listener(|this, _, _, cx| this.step(cx))),
                                    )
                                    .child(
                                        button("Run")
                                            .id("run")
                                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                                    )
                                    .child(
                                        button("Halt")
                                            .id("halt")
                                            .on_click(cx.listener(|this, _, _, cx| this.halt(cx))),
                                    )
                                    .child(
                                        button("Restart").id("restart").on_click(
                                            cx.listener(|this, _, _, cx| this.restart(cx)),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(label("TICKS / SEC", true))
                                    .child(
                                        div()
                                            .w(px(156.))
                                            .child(NumberInput::new(&self.tick_rate_input)),
                                    ),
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
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(label("PROGRAM.S", true))
                                    .child(button("Assemble").id("assemble").on_click(
                                        cx.listener(|this, _, _, cx| this.compile_and_load(cx)),
                                    )),
                            )
                            .child(
                                div().flex_1().bg(rgb(0x111827)).rounded_md().child(
                                    Editor::new(&self.editor).h(relative(1.)).bordered(false),
                                ),
                            )
                            .child(label(&status, false)),
                    )
                    .child(debugger::render(self)),
            )
    }
}
