mod components;
mod debugger;
mod dock;
mod dock_limits;
mod gutter;
mod memory;
mod overlay;
mod remote;
mod source_link;
mod waver;

use super::WaveApp;
use super::theme::Palette;
use components::{run_state_indicator, tick_rate_control};
use dock::View;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::{Context, Div, IntoElement, Render, Window, div, prelude::*, px};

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
        .on_modifiers_changed(cx.listener(
            |this, event: &gpui_kit::ModifiersChangedEvent, _, cx| {
                this.set_alt_view(WaveApp::alt_view_modifiers(event.modifiers), cx);
            },
        ))
        .bg(palette.background)
        .text_color(palette.foreground)
        .child(toolbar(app, window, cx, palette))
        .children(remote::challenge(app, palette))
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .child(app.workspace.area.clone())
                .child(dock_limits::watch(cx.entity()))
                .when(app.source_link.is_some(), |this| {
                    this.child(source_link::render(cx.entity()))
                }),
        )
        .when_some(app.layout_error.as_ref(), |this, error| {
            this.child(div().text_color(palette.danger).child(error.clone()))
        })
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
        .child(file_controls(app, cx, palette))
        .child(execution_controls(app, window, cx, palette))
}

fn file_controls(app: &WaveApp, cx: &mut Context<WaveApp>, palette: &Palette) -> Div {
    let document = app.active_document.view().title();
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            Button::new("open")
                .label("Open")
                .on_click(cx.listener(|this, _, _, cx| this.open_file(cx))),
        )
        .child(
            Button::new("save")
                .label("Save")
                .tooltip(format!("Save the {document} view"))
                .on_click(cx.listener(|this, _, _, cx| this.save_file(cx))),
        )
        .child(
            Button::new("save-as")
                .label("Save As")
                .tooltip(format!("Save the {document} view to a new file"))
                .on_click(cx.listener(|this, _, _, cx| this.save_file_as(cx))),
        )
        .child(div().w(px(1.)).h(px(24.)).bg(palette.border))
        .child(remote::auth_button(app, cx))
        .child(remote::upload_button(app, cx))
        .child(remote::menu(app, cx))
        .child(views_menu(cx))
}

fn views_menu(cx: &mut Context<WaveApp>) -> impl IntoElement {
    let app = cx.weak_entity();
    Button::new("views")
        .label("Views")
        .dropdown_menu(move |mut menu, _, cx| {
            for view in View::ALL {
                let checked = app
                    .upgrade()
                    .is_some_and(|app| app.read(cx).workspace.contains(view, cx));
                let target = app.clone();
                menu = menu.item(PopupMenuItem::new(view.title()).checked(checked).on_click(
                    move |_, window, cx| {
                        let _ = target.update(cx, |app, cx| {
                            app.workspace.toggle(view, window, cx);
                            cx.notify();
                        });
                    },
                ));
            }
            let target = app.clone();
            menu.separator()
                .item(
                    PopupMenuItem::new("Reset Layout").on_click(move |_, window, cx| {
                        let _ = target.update(cx, |app, cx| {
                            app.workspace.reset(window, cx);
                            cx.notify();
                        });
                    }),
                )
        })
}

fn execution_controls(
    app: &mut WaveApp,
    window: &mut Window,
    cx: &mut Context<WaveApp>,
    palette: &Palette,
) -> Div {
    let execution_delay = app.execution_delay();
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(run_state_indicator(app.run_state, execution_delay, palette))
        .when(execution_delay > 0, |this| {
            this.child(
                Button::new("skip-delay")
                    .debug_selector(|| "skip-delay".into())
                    .label("Skip")
                    .tooltip("Skip delay ticks; Alt-click to clear only the local CPU delay")
                    .on_click(cx.listener(|this, event: &gpui_kit::ClickEvent, _, cx| {
                        this.skip_execution_delay(event.modifiers().alt, cx);
                    })),
            )
        })
        .child(
            Button::new("step")
                .label("Step")
                .on_click(cx.listener(|this, _, _, cx| this.step(cx))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("run")
                        .label("Run")
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                )
                .child(tick_rate_control(&app.tick_rate_input, window, cx, palette)),
        )
        .child(
            Button::new("halt")
                .label("Halt")
                .on_click(cx.listener(|this, _, _, cx| this.halt(cx))),
        )
        .child(
            Button::new("restart")
                .label("Restart")
                .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
        )
}

pub(super) use dock::{View as DockView, Workspace};
pub(super) use dock_limits::Correction;
pub(super) use gutter::{ExecutionMarker, JumpArrow, RowTints};
#[cfg(test)]
pub(super) use gutter::{GutterLayout, layout as gutter_layout};
pub(super) use source_link::SourceLink;
