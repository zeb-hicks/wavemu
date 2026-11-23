use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Pixels, px, rgb};

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(super) background: Hsla,
    pub(super) surface: Hsla,
    pub(super) foreground: Hsla,
    pub(super) border: Hsla,
    pub(super) input_border: Hsla,
    pub(super) muted_foreground: Hsla,
    pub(super) accent_foreground: Hsla,
    pub(super) button: Hsla,
    pub(super) button_foreground: Hsla,
    pub(super) button_hover: Hsla,
    pub(super) success: Hsla,
    pub(super) success_foreground: Hsla,
    pub(super) danger: Hsla,
    pub(super) danger_foreground: Hsla,
    pub(super) warning: Hsla,
    pub(super) warning_foreground: Hsla,
    pub(super) radius: Pixels,
}

impl Palette {
    pub(super) fn from_global(cx: &App) -> Self {
        let theme = Theme::global(cx);
        Self {
            background: theme.background,
            surface: theme.group_box,
            foreground: theme.foreground,
            border: theme.border,
            input_border: theme.input,
            muted_foreground: theme.muted_foreground,
            accent_foreground: theme.accent_foreground,
            button: theme.button_primary,
            button_foreground: theme.button_primary_foreground,
            button_hover: theme.button_primary_hover,
            success: theme.success,
            success_foreground: theme.success_foreground,
            danger: theme.danger,
            danger_foreground: theme.danger_foreground,
            warning: theme.warning,
            warning_foreground: theme.warning_foreground,
            radius: theme.radius,
        }
    }
}

pub(crate) fn install(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.background = rgb(0x0b0b0d).into();
        theme.foreground = rgb(0xe4e4e7).into();
        theme.group_box = rgb(0x161719).into();
        theme.group_box_foreground = theme.foreground;
        theme.border = rgb(0x2b2d31).into();
        theme.input = rgb(0x3a3d42).into();
        theme.accent = rgb(0xb45309).into();
        theme.accent_foreground = rgb(0xfdba74).into();
        theme.muted = rgb(0x252629).into();
        theme.muted_foreground = rgb(0xa1a1aa).into();
        theme.primary = rgb(0xb45309).into();
        theme.primary_hover = rgb(0xc2410c).into();
        theme.primary_active = rgb(0x92400e).into();
        theme.primary_foreground = rgb(0xfff7ed).into();
        theme.button = theme.primary;
        theme.button_hover = theme.primary_hover;
        theme.button_active = theme.primary_active;
        theme.button_foreground = theme.primary_foreground;
        theme.button_primary = theme.primary;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.success = rgb(0x14532d).into();
        theme.success_foreground = rgb(0x86efac).into();
        theme.danger = rgb(0x7f1d1d).into();
        theme.danger_foreground = rgb(0xfca5a5).into();
        theme.warning = rgb(0x78350f).into();
        theme.warning_foreground = rgb(0xfdba74).into();
        theme.caret = rgb(0xf59e0b).into();
        theme.selection = Hsla::from(rgb(0xb45309)).alpha(0.3);
        theme.link = rgb(0xfdba74).into();
        theme.link_hover = rgb(0xf59e0b).into();
        theme.link_active = rgb(0xd97706).into();
        theme.ring = rgb(0xf59e0b).into();
        theme.radius = px(4.);
        theme.radius_lg = px(6.);
        theme.window_radius = px(4.);
    });
}
