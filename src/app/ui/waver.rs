//! The Waver editor, and the button which compiles it into the Assembly view.

use gpui_kit::component::Theme;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, Enter};
use gpui_kit::{Context, IntoElement, div, prelude::*, px, relative};

use crate::app::WaveApp;

pub(super) fn render(app: &WaveApp, cx: &mut Context<WaveApp>) -> impl IntoElement {
    let theme = Theme::global(cx);
    div()
        .id("waver-editor")
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .p_1()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    Button::new("compile-waver")
                        .debug_selector(|| "compile-waver".into())
                        .label("Compile")
                        .primary()
                        .tooltip("Replace the assembly with this program and load it (Ctrl+Enter)")
                        .on_click(cx.listener(|app, _, _, cx| app.compile_waver(cx))),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .bg(theme
                    .highlight_theme
                    .style
                    .editor_background
                    .unwrap_or(theme.background))
                .font_family(theme.mono_font_family.clone())
                .text_size(theme.mono_font_size)
                // The editor would also insert a line.
                .capture_action(cx.listener(|app, action: &Enter, _, cx| {
                    if action.secondary {
                        cx.stop_propagation();
                        app.compile_waver(cx);
                    }
                }))
                .child(
                    Editor::new(&app.waver.editor)
                        .h(relative(1.))
                        .bordered(false),
                ),
        )
}
