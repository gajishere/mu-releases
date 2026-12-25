use gpui_kit::Rgba;

use crate::theme_studio::{HexParseError, RgbColor, WCAG_AA_NORMAL_TEXT, parse_strict_hex_rgb};
use crate::ui::palette::OledPalette;
use crate::wcag_contrast;

/// Minimum WCAG contrast ratio required between a custom panel background and
/// both primary (`ink_1`) and secondary (`ink_2`) panel text in the active theme.
pub const PANEL_BG_MIN_CONTRAST: f32 = WCAG_AA_NORMAL_TEXT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelColorMode {
    MatchBackground,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PanelColorFeedback {
    /// Input is valid `#RRGGBB` and meets contrast for both `p.ink_1` and `p.ink_2`.
    Valid { min_contrast: f32 },
    /// Input failed `#RRGGBB` parsing.
    InvalidHex(HexParseError),
    /// Input parsed as `#RRGGBB`, but fails contrast against `p.ink_1` or `p.ink_2`.
    LowContrast {
        min_contrast: f32,
        is_light_theme: bool,
        using_theme_fallback: bool,
    },
}

impl PanelColorFeedback {
    pub fn has_error(&self) -> bool {
        !matches!(self, PanelColorFeedback::Valid { .. })
    }

    pub fn message(&self) -> String {
        match *self {
            PanelColorFeedback::Valid { min_contrast } => {
                format!("Sidebar & inspector · {min_contrast:.1}:1 contrast")
            }
            PanelColorFeedback::InvalidHex(err) => match err {
                HexParseError::Empty => "Enter 6 hex digits (e.g. #141926).".into(),
                HexParseError::ExtraHash => "Use at most one leading #.".into(),
                HexParseError::InvalidChars => "Use only 0-9 and A-F hex digits.".into(),
                HexParseError::Incomplete(n) => format!("Need 6 hex digits ({n}/6)."),
                HexParseError::TooLong(n) => format!("Use exactly 6 hex digits (got {n})."),
            },
            PanelColorFeedback::LowContrast {
                min_contrast,
                is_light_theme,
                using_theme_fallback,
            } => {
                let hint = if is_light_theme {
                    "Pick a lighter color."
                } else {
                    "Pick a darker color."
                };
                if using_theme_fallback {
                    format!(
                        "Low contrast ({min_contrast:.1}:1; need {PANEL_BG_MIN_CONTRAST:.1}:1+). {hint} Using theme background."
                    )
                } else {
                    format!(
                        "Low contrast ({min_contrast:.1}:1; need {PANEL_BG_MIN_CONTRAST:.1}:1+). {hint} Keeping last valid color."
                    )
                }
            }
        }
    }
}

pub fn rgba_to_rgb_color(c: Rgba) -> RgbColor {
    RgbColor::new(
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Returns the minimum WCAG contrast ratio of `bg` against `p.ink_1` and `p.ink_2`.
pub fn panel_bg_min_contrast(bg: Rgba, p: &OledPalette) -> f32 {
    let c1 = wcag_contrast(p.ink_1, bg);
    let c2 = wcag_contrast(p.ink_2, bg);
    c1.min(c2)
}

pub fn panel_bg_passes_contrast(bg: Rgba, p: &OledPalette) -> bool {
    panel_bg_min_contrast(bg, p) >= PANEL_BG_MIN_CONTRAST
}

/// Default initial custom color when switching from `MatchBackground` to `Custom`:
/// uses `p.bg_2`, a subtle elevated surface guaranteed legible on the active theme.
pub fn default_custom_panel_rgb(p: &OledPalette) -> RgbColor {
    rgba_to_rgb_color(p.bg_2)
}

/// Local in-memory playground state for the shared Floating sidebar & Inspector
/// panel background color.
#[derive(Debug, Clone)]
pub struct PanelColorState {
    pub mode: PanelColorMode,
    pub hex_input: String,
    pub last_valid_rgb: Option<RgbColor>,
}

impl Default for PanelColorState {
    fn default() -> Self {
        Self {
            mode: PanelColorMode::MatchBackground,
            hex_input: String::new(),
            last_valid_rgb: None,
        }
    }
}

impl PanelColorState {
    pub fn is_custom(&self) -> bool {
        self.mode == PanelColorMode::Custom
    }

    /// Resets completely back to default (`MatchBackground`), clearing custom state.
    pub fn reset(&mut self) {
        self.mode = PanelColorMode::MatchBackground;
        self.hex_input.clear();
        self.last_valid_rgb = None;
    }

    /// Switches to `MatchBackground` so panels follow `p.bg_0`.
    pub fn select_match_background(&mut self) {
        self.mode = PanelColorMode::MatchBackground;
    }

    /// Switches to `Custom` mode. Reuses `last_valid_rgb` if it passes contrast on `p`;
    /// otherwise seeds a theme-safe default (`default_custom_panel_rgb(p)`).
    pub fn select_custom(&mut self, p: &OledPalette) {
        self.mode = PanelColorMode::Custom;
        let seed = match self.last_valid_rgb {
            Some(rgb) if panel_bg_passes_contrast(rgb.to_rgba(), p) => rgb,
            _ => {
                let default_rgb = default_custom_panel_rgb(p);
                self.last_valid_rgb = Some(default_rgb);
                default_rgb
            }
        };
        self.hex_input = seed.to_hex();
    }

    /// Updates raw hex text from the GPUI input, validating syntax and contrast against `p`.
    /// Keeps `last_valid_rgb` unchanged when the input is invalid or low-contrast.
    pub fn set_hex_input(&mut self, raw: &str, p: &OledPalette) {
        self.hex_input = raw.to_string();
        if let Ok(color) = parse_strict_hex_rgb(raw) {
            if panel_bg_passes_contrast(color.to_rgba(), p) {
                self.last_valid_rgb = Some(color);
            }
        }
    }

    /// Normalizes `hex_input` to uppercase `#RRGGBB` when it parses cleanly and passes contrast.
    /// Returns `true` if `hex_input` changed.
    pub fn normalize_hex_input_if_valid(&mut self, p: &OledPalette) -> bool {
        if let Ok(color) = parse_strict_hex_rgb(&self.hex_input) {
            if panel_bg_passes_contrast(color.to_rgba(), p) {
                self.last_valid_rgb = Some(color);
                let normalized = color.to_hex();
                if self.hex_input != normalized {
                    self.hex_input = normalized;
                    return true;
                }
            }
        }
        false
    }

    /// Evaluates the current `hex_input` against `p` for inline validation feedback.
    pub fn evaluate_feedback(&self, p: &OledPalette) -> PanelColorFeedback {
        match parse_strict_hex_rgb(&self.hex_input) {
            Ok(color) => {
                let min_contrast = panel_bg_min_contrast(color.to_rgba(), p);
                if min_contrast >= PANEL_BG_MIN_CONTRAST {
                    PanelColorFeedback::Valid { min_contrast }
                } else {
                    let has_valid_fallback = self
                        .last_valid_rgb
                        .is_some_and(|prev| panel_bg_passes_contrast(prev.to_rgba(), p));
                    PanelColorFeedback::LowContrast {
                        min_contrast,
                        is_light_theme: p.is_light,
                        using_theme_fallback: !has_valid_fallback,
                    }
                }
            }
            Err(err) => PanelColorFeedback::InvalidHex(err),
        }
    }

    /// Resolves the shared panel background for Floating sidebar and Inspector.
    /// Prefers the current parsed `hex_input` when it passes contrast on `p`,
    /// then `last_valid_rgb`, falling back to `p.bg_0` when default
    /// (`MatchBackground`) or when no contrast-safe custom color is available.
    pub fn resolve_bg(&self, p: &OledPalette) -> Rgba {
        if self.mode == PanelColorMode::MatchBackground {
            return p.bg_0;
        }
        if let Ok(color) = parse_strict_hex_rgb(&self.hex_input) {
            let rgba = color.to_rgba();
            if panel_bg_passes_contrast(rgba, p) {
                return rgba;
            }
        }
        match self.last_valid_rgb {
            Some(color) => {
                let rgba = color.to_rgba();
                if panel_bg_passes_contrast(rgba, p) {
                    rgba
                } else {
                    p.bg_0
                }
            }
            None => p.bg_0,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgb;

    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};

    fn palette_for(theme: SurfaceTheme) -> OledPalette {
        let app = AppearanceSettings {
            theme,
            ..AppearanceSettings::default()
        };
        OledPalette::from_appearance(&app)
    }

    #[test]
    fn default_matches_theme_background_across_all_themes() {
        let state = PanelColorState::default();
        assert!(!state.is_custom());
        for theme in SurfaceTheme::all() {
            let p = palette_for(theme);
            assert_eq!(state.resolve_bg(&p), p.bg_0);
        }
    }

    #[test]
    fn default_custom_seed_passes_contrast_for_all_themes() {
        for theme in SurfaceTheme::all() {
            let p = palette_for(theme);
            let mut state = PanelColorState::default();
            state.select_custom(&p);
            assert!(state.is_custom());
            assert!(matches!(
                state.evaluate_feedback(&p),
                PanelColorFeedback::Valid { .. }
            ));
            let bg = state.resolve_bg(&p);
            assert!(
                panel_bg_passes_contrast(bg, &p),
                "seeded custom panel color failed contrast for {theme:?}"
            );
        }
    }

    #[test]
    fn custom_valid_color_applies_on_dark_and_light_themes() {
        let dark = palette_for(SurfaceTheme::ObsidianCharcoal);
        let mut state = PanelColorState::default();
        state.select_custom(&dark);
        state.set_hex_input("#141926", &dark);
        assert_eq!(state.resolve_bg(&dark), rgb(0x141926));
        assert!(matches!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::Valid { .. }
        ));

        let light = palette_for(SurfaceTheme::PaperLight);
        state.set_hex_input("#ECEFF4", &light);
        assert_eq!(state.resolve_bg(&light), rgb(0xECEFF4));
        assert!(matches!(
            state.evaluate_feedback(&light),
            PanelColorFeedback::Valid { .. }
        ));
    }

    #[test]
    fn low_contrast_color_is_rejected_and_preserves_last_valid() {
        let dark = palette_for(SurfaceTheme::ObsidianCharcoal);
        let mut state = PanelColorState::default();
        state.select_custom(&dark);
        state.set_hex_input("#141926", &dark);
        assert_eq!(state.resolve_bg(&dark), rgb(0x141926));

        state.set_hex_input("#EEEEEE", &dark);
        assert_eq!(state.resolve_bg(&dark), rgb(0x141926));
        assert!(matches!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::LowContrast {
                is_light_theme: false,
                using_theme_fallback: false,
                ..
            }
        ));

        let light = palette_for(SurfaceTheme::PaperLight);
        let mut light_state = PanelColorState::default();
        light_state.select_custom(&light);
        light_state.set_hex_input("#ECEFF4", &light);
        light_state.set_hex_input("#121826", &light);
        assert_eq!(light_state.resolve_bg(&light), rgb(0xECEFF4));
        assert!(matches!(
            light_state.evaluate_feedback(&light),
            PanelColorFeedback::LowContrast {
                is_light_theme: true,
                using_theme_fallback: false,
                ..
            }
        ));
    }

    #[test]
    fn theme_switch_falls_back_safely_when_custom_color_fails_new_theme_contrast() {
        let dark = palette_for(SurfaceTheme::ObsidianCharcoal);
        let light = palette_for(SurfaceTheme::PaperLight);
        let mut state = PanelColorState::default();
        state.select_custom(&dark);
        state.set_hex_input("#141926", &dark);
        assert_eq!(state.resolve_bg(&dark), rgb(0x141926));

        // Switching to Paper Light must never return illegible dark panel background.
        assert_eq!(state.resolve_bg(&light), light.bg_0);
        assert!(matches!(
            state.evaluate_feedback(&light),
            PanelColorFeedback::LowContrast {
                is_light_theme: true,
                using_theme_fallback: true,
                ..
            }
        ));
    }

    #[test]
    fn rejected_bright_hex_on_dark_becomes_valid_on_paper() {
        let dark = palette_for(SurfaceTheme::ObsidianCharcoal);
        let light = palette_for(SurfaceTheme::PaperLight);
        let mut state = PanelColorState::default();
        state.select_custom(&dark);
        state.set_hex_input("#141926", &dark);

        state.set_hex_input("#ECEFF4", &dark);
        assert_eq!(state.resolve_bg(&dark), rgb(0x141926));
        assert!(matches!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::LowContrast { .. }
        ));

        assert!(matches!(
            state.evaluate_feedback(&light),
            PanelColorFeedback::Valid { .. }
        ));
        assert_eq!(state.resolve_bg(&light), rgb(0xECEFF4));
    }

    #[test]
    fn invalid_hex_preserves_last_valid_and_reports_error() {
        let dark = palette_for(SurfaceTheme::AmoledPureBlack);
        let mut state = PanelColorState::default();
        state.select_custom(&dark);
        state.set_hex_input("#121620", &dark);

        state.set_hex_input("#123", &dark);
        assert_eq!(state.resolve_bg(&dark), rgb(0x121620));
        assert_eq!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::InvalidHex(HexParseError::Incomplete(3))
        );

        state.set_hex_input("#ZZZZZZ", &dark);
        assert_eq!(state.resolve_bg(&dark), rgb(0x121620));
        assert_eq!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::InvalidHex(HexParseError::InvalidChars)
        );
    }

    #[test]
    fn normalize_and_reset_behave_as_expected() {
        let dark = palette_for(SurfaceTheme::MidnightSlate);
        let mut state = PanelColorState::default();
        state.select_custom(&dark);
        state.set_hex_input("141926", &dark);
        assert!(state.normalize_hex_input_if_valid(&dark));
        assert_eq!(state.hex_input, "#141926");
        assert!(!state.normalize_hex_input_if_valid(&dark));

        state.reset();
        assert!(!state.is_custom());
        assert!(state.hex_input.is_empty());
        assert_eq!(state.resolve_bg(&dark), dark.bg_0);
    }
}
