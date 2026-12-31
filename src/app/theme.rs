use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{App, Hsla, Pixels, SharedString, px, rgb};

const SYNTAX_THEME_NAME: &str = "Wave2 Syntax";
const SYNTAX_THEME_CONFIG: &str = r##"
{
  "themes": [
    {
      "name": "Wave2 Syntax",
      "mode": "dark",
      "highlight": {
        "syntax": {
          "comment": { "color": "#a1a1aa" },
          "keyword": { "color": "#fdba74" },
          "label": { "color": "#f87171" },
          "number": { "color": "#86efac" },
          "operator": { "color": "#f472b6" },
          "property": { "color": "#60a5fa" },
          "type": { "color": "#67e8f9" }
        }
      }
    }
  ]
}
"##;

#[derive(Clone)]
pub(crate) struct Palette {
    pub(super) mono_font: SharedString,
    pub(super) background: Hsla,
    pub(super) surface: Hsla,
    pub(super) foreground: Hsla,
    pub(super) border: Hsla,
    pub(super) input_border: Hsla,
    pub(super) muted_foreground: Hsla,
    pub(super) accent_foreground: Hsla,
    pub(super) success: Hsla,
    pub(super) success_foreground: Hsla,
    pub(super) danger: Hsla,
    pub(super) danger_foreground: Hsla,
    pub(super) warning: Hsla,
    pub(super) warning_foreground: Hsla,
    pub(super) memory_mapping: Hsla,
    pub(super) memory_generated: Hsla,
    pub(super) jump_arrows: JumpArrowColors,
    pub(super) radius: Pixels,
}

#[derive(Clone, Copy)]
pub(super) struct JumpArrowColors {
    conditional: Hsla,
    unconditional: Hsla,
    bank_switch: Hsla,
    dynamic: Hsla,
}

impl JumpArrowColors {
    pub(super) fn dynamic(self) -> Hsla {
        self.dynamic
    }

    pub(super) fn color(self, conditional: bool, switches_bank: bool) -> Hsla {
        if switches_bank {
            self.bank_switch
        } else if conditional {
            self.conditional
        } else {
            self.unconditional
        }
    }
}

impl Palette {
    pub(super) fn from_global(cx: &App) -> Self {
        let theme = Theme::global(cx);
        Self {
            mono_font: theme.mono_font_family.clone(),
            background: theme.background,
            surface: theme.group_box,
            foreground: theme.foreground,
            border: theme.border,
            input_border: theme.input,
            muted_foreground: theme.muted_foreground,
            accent_foreground: theme.accent_foreground,
            success: theme.success,
            success_foreground: theme.success_foreground,
            danger: theme.danger,
            danger_foreground: theme.danger_foreground,
            warning: theme.warning,
            warning_foreground: theme.warning_foreground,
            memory_mapping: rgb(0x60a5fa).into(),
            memory_generated: rgb(0xf44e4e).into(),
            jump_arrows: JumpArrowColors {
                conditional: rgb(0xfdb157).into(),
                unconditional: rgb(0x60a5fa).into(),
                bank_switch: rgb(0xf44e4e).into(),
                dynamic: rgb(0xa78bfa).into(),
            },
            radius: theme.radius,
        }
    }
}

#[cfg(test)]
pub(super) fn memory_link_color(accent: Hsla, dimmed: bool) -> Hsla {
    if !dimmed {
        return accent;
    }
    let mut color = gpui_kit::Rgba::from(accent);
    color.r *= 0.8;
    color.g *= 0.8;
    color.b *= 0.8;
    color.into()
}

pub(crate) fn install(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    ThemeRegistry::global_mut(cx)
        .load_themes_from_str(SYNTAX_THEME_CONFIG)
        .expect("failed to register Wave2 syntax colors");
    let syntax_theme = ThemeRegistry::global(cx)
        .themes()
        .get(SYNTAX_THEME_NAME)
        .cloned()
        .expect("Wave2 syntax theme was not registered");
    Theme::global_mut(cx).dark_theme = syntax_theme;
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
        // theme.button = theme.primary;
        // theme.button_hover = theme.primary_hover;
        // theme.button_active = theme.primary_active;
        // theme.button_foreground = theme.primary_foreground;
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

#[cfg(test)]
mod tests {
    use gpui_kit::base::input::HighlightStyleResolver;

    use super::{JumpArrowColors, SYNTAX_THEME_CONFIG, SYNTAX_THEME_NAME, memory_link_color};
    use gpui_kit::component::{Theme, ThemeRegistry};
    use gpui_kit::{Hsla, Rgba, rgb};

    #[test]
    fn memory_link_dimming_scales_rgb_channels_without_changing_alpha() {
        let accent = Hsla::from(rgb(0xb45309)).alpha(0.7);
        assert_eq!(memory_link_color(accent, false), accent);
        let full = Rgba::from(accent);
        let dimmed = Rgba::from(memory_link_color(accent, true));
        assert!((dimmed.r - full.r * 0.8).abs() < 0.00001);
        assert!((dimmed.g - full.g * 0.8).abs() < 0.00001);
        assert!((dimmed.b - full.b * 0.8).abs() < 0.00001);
        assert!((dimmed.a - full.a).abs() < 0.00001);
    }

    #[test]
    fn jump_arrow_colors_are_selected_independently() {
        let colors = JumpArrowColors {
            conditional: Hsla::from(rgb(0x112233)),
            unconditional: Hsla::from(rgb(0x445566)),
            bank_switch: Hsla::from(rgb(0x778899)),
            dynamic: Hsla::from(rgb(0xaabbcc)),
        };

        assert_eq!(colors.color(true, false), colors.conditional);
        assert_eq!(colors.color(false, false), colors.unconditional);
        assert_eq!(colors.color(true, true), colors.bank_switch);
        assert_eq!(colors.color(false, true), colors.bank_switch);
    }

    #[test]
    fn wave2_styles_resolve_through_the_component_highlight_theme() {
        let mut registry = ThemeRegistry::default();
        registry
            .load_themes_from_str(SYNTAX_THEME_CONFIG)
            .expect("Wave2 syntax theme config should parse");
        let config = registry
            .themes()
            .get(SYNTAX_THEME_NAME)
            .expect("Wave2 syntax theme should be registered");
        let mut theme = Theme::default();
        theme.apply_config(config);

        for token in [
            "comment", "keyword", "label", "number", "operator", "property", "type",
        ] {
            assert!(
                theme.highlight_theme.style(token).is_some(),
                "missing syntax style for {token}"
            );
        }
    }
}

/// Maps a normalised cycle share to a cool-to-hot colour.
pub(super) fn heat_color(fraction: f32) -> Hsla {
    let fraction = fraction.clamp(0., 1.);
    Hsla {
        h: (1. - fraction) * 0.6,
        s: 0.85,
        l: 0.5,
        a: 0.65 + fraction * 0.35,
    }
}
