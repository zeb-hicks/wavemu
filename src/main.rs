mod app;

use app::WaveApp;
use gpui_kit::{App, WindowOptions, prelude::*};

fn main() {
    gpui_kit::application().run(|cx: &mut App| {
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| WaveApp::new(window, cx))
        })
        .expect("failed to open Wave2 Studio window");
    });
}
