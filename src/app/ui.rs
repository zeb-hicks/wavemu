mod components;
mod debugger;
mod overlay;

use super::WaveApp;
use super::theme::Palette;
use components::{button, label, run_state_indicator, tick_rate_control};
use gpui_kit::base::{Tab, Tabs};
use gpui_kit::component::input::Editor;
use gpui_kit::{Context, IntoElement, Render, Window, div, prelude::*, px, relative};

impl Render for WaveApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                            .child(
                                button("Open", &palette)
                                    .id("open")
                                    .on_click(cx.listener(|this, _, _, cx| this.open_file(cx))),
                            )
                            .child(
                                button("Save", &palette)
                                    .id("save")
                                    .on_click(cx.listener(|this, _, _, cx| this.save_file(cx))),
                            )
                            .child(
                                button("Save As", &palette)
                                    .id("save-as")
                                    .on_click(cx.listener(|this, _, _, cx| this.save_file_as(cx))),
                            )
                            .child(div().w(px(1.)).h(px(24.)).bg(palette.border))
                            .child(button("Auth", &palette).id("auth"))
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
                                    .gap_2()
                                    .child(
                                        button("Run", &palette)
                                            .id("run")
                                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                                    )
                                    .child(tick_rate_control(
                                        &self.tick_rate_input,
                                        window,
                                        cx,
                                        &palette,
                                    )),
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
                            .child(
                                Tabs::new("code-view-tabs")
                                    .flex()
                                    .gap_1()
                                    .child(
                                        Tab::new("code-view-code")
                                            .selected(self.code_view == super::CodeView::Code)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.release_overlay_grab();
                                                this.hovered_ship = None;
                                                this.code_view = super::CodeView::Code;
                                                cx.notify();
                                            }))
                                            .px_3()
                                            .py_2()
                                            .text_size(px(12.))
                                            .text_color(
                                                if self.code_view == super::CodeView::Code {
                                                    palette.button_foreground
                                                } else {
                                                    palette.muted_foreground
                                                },
                                            )
                                            .bg(if self.code_view == super::CodeView::Code {
                                                palette.button
                                            } else {
                                                palette.surface
                                            })
                                            .border_1()
                                            .border_color(palette.border)
                                            .rounded(palette.radius)
                                            .cursor_pointer()
                                            .child("Code"),
                                    )
                                    .child(
                                        Tab::new("code-view-stream-overlay")
                                            .selected(
                                                self.code_view == super::CodeView::StreamOverlay,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.release_overlay_grab();
                                                this.code_view = super::CodeView::StreamOverlay;
                                                cx.notify();
                                            }))
                                            .px_3()
                                            .py_2()
                                            .text_size(px(12.))
                                            .text_color(
                                                if self.code_view == super::CodeView::StreamOverlay
                                                {
                                                    palette.button_foreground
                                                } else {
                                                    palette.muted_foreground
                                                },
                                            )
                                            .bg(
                                                if self.code_view == super::CodeView::StreamOverlay
                                                {
                                                    palette.button
                                                } else {
                                                    palette.surface
                                                },
                                            )
                                            .border_1()
                                            .border_color(palette.border)
                                            .rounded(palette.radius)
                                            .cursor_pointer()
                                            .child("VM Stream Overlay"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .bg(palette.surface)
                                    .border_1()
                                    .border_color(palette.input_border)
                                    .rounded(palette.radius)
                                    .when(self.code_view == super::CodeView::Code, |this| {
                                        this.child(
                                            Editor::new(&self.editor)
                                                .h(relative(1.))
                                                .bordered(false),
                                        )
                                    })
                                    .when(
                                        self.code_view == super::CodeView::StreamOverlay,
                                        |this| this.child(overlay::render(self, &palette, cx)),
                                    ),
                            )
                            .child(label(&status, false, &palette)),
                    )
                    .child(debugger::render(self, &palette)),
            )
    }
}
