mod app;

use app::WaveApp;
use gpui_kit::{App, WindowOptions, prelude::*};

fn main() {
    gpui_kit::application().run(|cx: &mut App| {
        gpui_kit::init(cx);
        app::install_theme(cx);
        gpui_kit::open_window(
            WindowOptions {
                titlebar: Some(gpui_kit::TitlebarOptions {
                    title: Some("Wave2 Emulator".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| WaveApp::new(window, cx)),
        )
        .expect("failed to open Wave2 Emulator window");
    });
}
