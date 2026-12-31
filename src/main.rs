mod app;

use app::WaveApp;
use gpui_kit::{App, WindowOptions, prelude::*, px, size};

const MIN_WINDOW_WIDTH: f32 = 1100.;
const MIN_WINDOW_HEIGHT: f32 = 800.;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit_assets::AllAssets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            app::install_theme(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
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

#[cfg(test)]
mod tests {
    use gpui_kit::{AssetSource, component::IconName};
    use gpui_kit_assets::IconNamed;

    #[test]
    fn dock_icons_resolve_from_registered_assets() {
        for (icon, expected_path) in [
            (IconName::Close, "icons/close.svg"),
            (IconName::Maximize, "icons/maximize.svg"),
            (IconName::Minimize, "icons/minimize.svg"),
        ] {
            let path = icon.path();
            assert_eq!(path.as_ref(), expected_path);
            let asset = gpui_kit_assets::Assets
                .load(&path)
                .expect("icon asset must load")
                .expect("icon asset must exist");
            assert!(!asset.is_empty(), "{path} must not be empty");
        }
    }
}
