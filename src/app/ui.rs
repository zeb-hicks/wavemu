mod components;
mod debugger;
mod memory;
mod overlay;

use super::theme::Palette;
use super::{CodeView, WaveApp};
use components::{button, label, run_state_indicator, tick_rate_control};
use gpui_kit::base::{Tab, Tabs};
use gpui_kit::component::input::Editor;
use gpui_kit::{Context, Div, IntoElement, Render, Window, div, prelude::*, px, relative};

impl Render for WaveApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::from_global(cx);
        app_layout(self, window, cx, &palette)
    }
}

fn app_layout(
    app: &mut WaveApp,
    window: &mut Window,
    cx: &mut Context<WaveApp>,
    palette: &Palette,
) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .h_full()
        .gap_4()
        .p_4()
        .bg(palette.background)
        .text_color(palette.foreground)
        .child(toolbar(app, window, cx, palette))
        .child(workspace(app, palette, cx))
}

fn toolbar(
    app: &mut WaveApp,
    window: &mut Window,
    cx: &mut Context<WaveApp>,
    palette: &Palette,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(file_controls(cx, palette))
        .child(execution_controls(app, window, cx, palette))
}

fn file_controls(cx: &mut Context<WaveApp>, palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            button("Open", palette)
                .id("open")
                .on_click(cx.listener(|this, _, _, cx| this.open_file(cx))),
        )
        .child(
            button("Save", palette)
                .id("save")
                .on_click(cx.listener(|this, _, _, cx| this.save_file(cx))),
        )
        .child(
            button("Save As", palette)
                .id("save-as")
                .on_click(cx.listener(|this, _, _, cx| this.save_file_as(cx))),
        )
        .child(div().w(px(1.)).h(px(24.)).bg(palette.border))
        .child(button("Auth", palette).id("auth"))
        .child(button("Upload", palette).id("upload"))
}

fn execution_controls(
    app: &mut WaveApp,
    window: &mut Window,
    cx: &mut Context<WaveApp>,
    palette: &Palette,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(run_state_indicator(
            app.run_state,
            app.execution_delay(),
            palette,
        ))
        .child(
            button("Step", palette)
                .id("step")
                .on_click(cx.listener(|this, _, _, cx| this.step(cx))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button("Run", palette)
                        .id("run")
                        .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                )
                .child(tick_rate_control(&app.tick_rate_input, window, cx, palette)),
        )
        .child(
            button("Halt", palette)
                .id("halt")
                .on_click(cx.listener(|this, _, _, cx| this.halt(cx))),
        )
        .child(
            button("Restart", palette)
                .id("restart")
                .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
        )
}

fn workspace(app: &mut WaveApp, palette: &Palette, cx: &mut Context<WaveApp>) -> Div {
    div()
        .flex()
        .flex_1()
        .gap_4()
        .child(editor_column(app, palette, cx))
        .child(debugger::render(app, palette, cx))
}

fn editor_column(app: &mut WaveApp, palette: &Palette, cx: &mut Context<WaveApp>) -> Div {
    let status = app.status.clone();

    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap_2()
        .child(code_view_tabs(app, cx, palette))
        .child(code_view_panel(app, palette, cx))
        .child(label(&status, false, palette))
}

fn code_view_tabs(app: &WaveApp, cx: &mut Context<WaveApp>, palette: &Palette) -> Tabs {
    let code_selected = app.code_view == CodeView::Code;
    let overlay_selected = app.code_view == CodeView::StreamOverlay;
    let memory_selected = app.code_view == CodeView::Memory;

    Tabs::new("code-view-tabs")
        .flex()
        .gap_1()
        .child(code_tab(
            Tab::new("code-view-code").on_click(cx.listener(|this, _, _, cx| {
                this.release_overlay_grab();
                this.hovered_ship = None;
                this.code_view = CodeView::Code;
                cx.notify();
            })),
            "Code",
            code_selected,
            palette,
        ))
        .child(code_tab(
            Tab::new("code-view-memory").on_click(cx.listener(|this, _, _, cx| {
                this.release_overlay_grab();
                this.hovered_ship = None;
                this.code_view = CodeView::Memory;
                cx.notify();
            })),
            "Memory",
            memory_selected,
            palette,
        ))
        .child(code_tab(
            Tab::new("code-view-stream-overlay").on_click(cx.listener(|this, _, _, cx| {
                this.release_overlay_grab();
                this.code_view = CodeView::StreamOverlay;
                cx.notify();
            })),
            "VM Stream Overlay",
            overlay_selected,
            palette,
        ))
}

fn code_tab(tab: Tab, text: &'static str, selected: bool, palette: &Palette) -> Tab {
    tab.selected(selected)
        .px_3()
        .py_2()
        .text_size(px(12.))
        .text_color(if selected {
            palette.button_foreground
        } else {
            palette.muted_foreground
        })
        .bg(if selected {
            palette.button
        } else {
            palette.surface
        })
        .border_1()
        .border_color(palette.border)
        .rounded(palette.radius)
        .cursor_pointer()
        .child(text)
}

fn code_view_panel(app: &mut WaveApp, palette: &Palette, cx: &mut Context<WaveApp>) -> Div {
    let code_view = app.code_view;

    div()
        .flex_1()
        .bg(palette.surface)
        .border_1()
        .border_color(palette.input_border)
        .rounded(palette.radius)
        .when(code_view == CodeView::Code, |this| {
            this.child(Editor::new(&app.editor).h(relative(1.)).bordered(false))
        })
        .when(code_view == CodeView::StreamOverlay, |this| {
            this.child(overlay::render(app, palette, cx))
        })
        .when(code_view == CodeView::Memory, |this| {
            this.child(memory::render(app, palette, cx))
        })
}
