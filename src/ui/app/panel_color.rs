use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Rgba, StatefulInteractiveElement as _, Styled, Subscription, Window,
    component::{
        StyledExt as _,
        input::{InputEvent, InputState},
    },
    div, prelude::FluentBuilder as _, px,
};

use super::{MuApp, SettingRow};
use crate::config::AppearanceSettings;
use crate::ui::palette::{
    OledPalette, PANEL_BG_MIN_CONTRAST, panel_bg_min_contrast, panel_bg_passes_contrast,
};
use crate::ui::theme_studio::{HexParseError, RgbColor, parse_strict_hex_rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelColorMode {
    MatchBackground,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum PanelColorFeedback {
    /// Input is valid `#RRGGBB` and meets contrast for both `p.ink_1` and `p.ink_2`.
    Valid { min_contrast: f32 },
    /// Input failed strict `#RRGGBB` parsing.
    InvalidHex(HexParseError),
    /// Input parsed as `#RRGGBB`, but fails contrast against `p.ink_1` or `p.ink_2`.
    LowContrast {
        min_contrast: f32,
        is_light_theme: bool,
        using_theme_fallback: bool,
    },
}

impl PanelColorFeedback {
    pub(super) fn has_error(&self) -> bool {
        !matches!(self, PanelColorFeedback::Valid { .. })
    }

    pub(super) fn message(&self) -> String {
        match *self {
            PanelColorFeedback::Valid { min_contrast } => {
                format!("Sessions & Workspace Inspector · {min_contrast:.1}:1 contrast")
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

pub(super) fn rgba_to_rgb_color(c: Rgba) -> RgbColor {
    RgbColor::new(
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Default initial custom color when switching from `MatchBackground` to `Custom`:
/// uses `p.bg_2`, a subtle elevated surface guaranteed legible on the active theme.
pub(super) fn default_custom_panel_rgb(p: &OledPalette) -> RgbColor {
    rgba_to_rgb_color(p.bg_2)
}

#[derive(Debug, Clone)]
pub(super) struct PanelColorState {
    pub(super) mode: PanelColorMode,
    pub(super) hex_input: String,
    pub(super) last_valid_rgb: Option<RgbColor>,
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
    pub(super) fn from_appearance(app: &AppearanceSettings) -> Self {
        match app.panel_bg_hex.as_deref() {
            Some(raw) => {
                let parsed = parse_strict_hex_rgb(raw).ok();
                let hex_input = parsed
                    .map(RgbColor::to_hex)
                    .unwrap_or_else(|| raw.to_string());
                Self {
                    mode: PanelColorMode::Custom,
                    hex_input,
                    last_valid_rgb: parsed,
                }
            }
            None => Self::default(),
        }
    }

    pub(super) fn is_custom(&self) -> bool {
        self.mode == PanelColorMode::Custom
    }

    /// Resets completely back to default (`MatchBackground`), clearing custom state.
    pub(super) fn reset(&mut self) {
        self.mode = PanelColorMode::MatchBackground;
        self.hex_input.clear();
        self.last_valid_rgb = None;
    }

    /// Switches to `Custom` mode, seeding a theme-safe default when no contrast-safe
    /// color is already active. Returns the normalized `#RRGGBB` to persist.
    pub(super) fn select_custom(&mut self, p: &OledPalette) -> String {
        self.mode = PanelColorMode::Custom;
        let seed = match self.last_valid_rgb {
            Some(rgb) if panel_bg_passes_contrast(rgb.to_rgba(), p) => rgb,
            _ => {
                let default_rgb = default_custom_panel_rgb(p);
                self.last_valid_rgb = Some(default_rgb);
                default_rgb
            }
        };
        let hex = seed.to_hex();
        self.hex_input = hex.clone();
        hex
    }

    /// Updates raw hex text from the input, validating syntax and contrast against `p`.
    /// Returns `Some("#RRGGBB")` only when the input is valid and passes contrast so
    /// callers never persist invalid, partial, or low-contrast values.
    pub(super) fn set_hex_input(&mut self, raw: &str, p: &OledPalette) -> Option<String> {
        self.hex_input = raw.to_string();
        if let Ok(color) = parse_strict_hex_rgb(raw) {
            if panel_bg_passes_contrast(color.to_rgba(), p) {
                self.last_valid_rgb = Some(color);
                return Some(color.to_hex());
            }
        }
        None
    }

    /// Normalizes `hex_input` to uppercase `#RRGGBB` when it parses cleanly and passes contrast.
    /// Returns `Some(normalized)` when `hex_input` changed.
    pub(super) fn normalize_hex_input_if_valid(&mut self, p: &OledPalette) -> Option<String> {
        if let Ok(color) = parse_strict_hex_rgb(&self.hex_input) {
            if panel_bg_passes_contrast(color.to_rgba(), p) {
                self.last_valid_rgb = Some(color);
                let normalized = color.to_hex();
                if self.hex_input != normalized {
                    self.hex_input = normalized.clone();
                    return Some(normalized);
                }
            }
        }
        None
    }

    /// Evaluates the current `hex_input` against `p` for inline validation feedback.
    pub(super) fn evaluate_feedback(&self, p: &OledPalette) -> PanelColorFeedback {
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
}

pub(super) struct PanelColorControl {
    pub(super) state: PanelColorState,
    pub(super) hex_input: Entity<InputState>,
    pub(super) hex_syncing: bool,
}

impl PanelColorControl {
    pub(super) fn new(
        appearance: &AppearanceSettings,
        window: &mut Window,
        cx: &mut Context<MuApp>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Self {
        let state = PanelColorState::from_appearance(appearance);
        let initial_hex = state.hex_input.clone();
        let hex_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("#141926");
            if !initial_hex.is_empty() {
                input.set_value(initial_hex, window, cx);
            }
            input
        });

        subscriptions.push(cx.subscribe_in(
            &hex_input,
            window,
            |this, input_state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if this.panel_color.hex_syncing {
                        return;
                    }
                    let raw = input_state.read(cx).value().to_string();
                    let p = this.palette();
                    if let Some(normalized) = this.panel_color.state.set_hex_input(&raw, &p) {
                        this.config.appearance.panel_bg_hex = Some(normalized);
                        this.save_config_debounced(cx);
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let p = this.palette();
                    if let Some(normalized) =
                        this.panel_color.state.normalize_hex_input_if_valid(&p)
                    {
                        this.config.appearance.panel_bg_hex = Some(normalized);
                        this.sync_panel_color_hex_input(window, cx);
                        this.save_config_debounced(cx);
                    }
                    cx.notify();
                }
                _ => {}
            },
        ));

        Self {
            state,
            hex_input,
            hex_syncing: false,
        }
    }

    pub(super) fn reset(&mut self, window: &mut Window, cx: &mut Context<MuApp>) {
        self.state.reset();
        self.hex_syncing = true;
        self.hex_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.hex_syncing = false;
    }

    /// Follows a colour that was picked somewhere else.
    pub(super) fn show(&mut self, appearance: &AppearanceSettings, window: &mut Window, cx: &mut Context<MuApp>) {
        self.state = PanelColorState::from_appearance(appearance);
        let hex = self.state.hex_input.clone();
        self.hex_syncing = true;
        self.hex_input.update(cx, |input, cx| input.set_value(hex, window, cx));
        self.hex_syncing = false;
    }
}

impl MuApp {
    fn sync_panel_color_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.panel_color.state.hex_input.clone();
        self.panel_color.hex_syncing = true;
        self.panel_color
            .hex_input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        self.panel_color.hex_syncing = false;
    }

    pub(super) fn render_panel_color_setting(
        &self,
        sr: &SettingRow,
        p: &OledPalette,
        settings_interactive: bool,
        input_interactive: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_custom = self.panel_color.state.is_custom();
        let feedback = is_custom.then(|| self.panel_color.state.evaluate_feedback(p));
        let has_error = feedback
            .as_ref()
            .is_some_and(PanelColorFeedback::has_error);
        let selected_ink = p.ink_1;
        let hover_bg = p.hover;

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pb_3()
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.ink_1)
                                    .child(sr.title_el(p)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.ink_3)
                                    .child(sr.desc_el(p)),
                            )
                            .children(sr.hint_el(p)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .rounded(crate::ui::palette::corner(7.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line_strong)
                            .overflow_hidden()
                            .child(
                                crate::ui::a11y::a11y_option(
                                    div().id("set-panel-color-match"),
                                    p.signal,
                                    "Panel color: Match background",
                                    !is_custom,
                                    settings_interactive,
                                )
                                .px(px(10.))
                                .py(px(5.))
                                .bg(if !is_custom { p.bg_3 } else { p.bg_1 })
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if !crate::ui::a11y::settings_controls_interactive(
                                        this.settings_open,
                                        this.theme_studio.open,
                                    ) {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    this.panel_color.reset(window, cx);
                                    this.config.appearance.panel_bg_hex = None;
                                    let _ = this.save_config();
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .when(!is_custom, |el| el.font_medium())
                                        .text_color(if !is_custom { selected_ink } else { p.ink_2 })
                                        .child("Match background"),
                                ),
                            )
                            .child(
                                crate::ui::a11y::a11y_option(
                                    div().id("set-panel-color-custom"),
                                    p.signal,
                                    "Panel color: Custom",
                                    is_custom,
                                    settings_interactive,
                                )
                                .px(px(10.))
                                .py(px(5.))
                                .border_l_1()
                                .border_color(p.line)
                                .bg(if is_custom { p.bg_3 } else { p.bg_1 })
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if !crate::ui::a11y::settings_controls_interactive(
                                        this.settings_open,
                                        this.theme_studio.open,
                                    ) {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    if !this.panel_color.state.is_custom() {
                                        let palette = this.palette();
                                        let seed_hex =
                                            this.panel_color.state.select_custom(&palette);
                                        this.config.appearance.panel_bg_hex = Some(seed_hex);
                                        this.sync_panel_color_hex_input(window, cx);
                                        let _ = this.save_config();
                                    }
                                    this.panel_color
                                        .hex_input
                                        .update(cx, |input, cx| input.focus(window, cx));
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .when(is_custom, |el| el.font_medium())
                                        .text_color(if is_custom { selected_ink } else { p.ink_2 })
                                        .child("Custom"),
                                ),
                            ),
                    ),
            )
            .when(is_custom, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("set-panel-color-swatch")
                                .w(px(24.))
                                .h(px(24.))
                                .flex_shrink_0()
                                .rounded(crate::ui::palette::corner(6.))
                                .bg(p.panel_bg)
                                .border_1()
                                .border_color(p.line_strong),
                        )
                        .child(
                            div()
                                .w(px(130.))
                                .px_2()
                                .rounded(crate::ui::palette::corner(6.))
                                .bg(p.bg_0)
                                .border_1()
                                .border_color(if has_error {
                                    p.diff_del_fg
                                } else {
                                    p.line_strong
                                })
                                .child(self.render_dialog_input(
                                    &self.panel_color.hex_input,
                                    input_interactive,
                                    false,
                                    false,
                                    p,
                                    cx,
                                )),
                        )
                        .child(
                            crate::ui::a11y::a11y_button(
                                div().id("set-panel-color-reset"),
                                p.signal,
                                "Reset panel color to match background",
                                settings_interactive,
                            )
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(crate::ui::palette::corner(6.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line)
                            .text_size(px(11.5))
                            .text_color(p.ink_2)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !crate::ui::a11y::settings_controls_interactive(
                                    this.settings_open,
                                    this.theme_studio.open,
                                ) {
                                    return;
                                }
                                cx.stop_propagation();
                                this.panel_color.reset(window, cx);
                                this.config.appearance.panel_bg_hex = None;
                                let _ = this.save_config();
                                cx.notify();
                            }))
                            .child("Reset"),
                        ),
                )
                .when_some(feedback, |d, fb| match fb {
                    PanelColorFeedback::Valid { .. } => d.child(
                        div()
                            .id("set-panel-color-status")
                            .text_size(px(11.5))
                            .text_color(p.ink_3)
                            .child(fb.message()),
                    ),
                    PanelColorFeedback::InvalidHex(_) => d.child(
                        div()
                            .id("set-panel-color-error")
                            .px_2()
                            .py_1()
                            .rounded(crate::ui::palette::corner(5.))
                            .bg(p.diff_del_bg)
                            .text_size(px(11.5))
                            .text_color(p.diff_del_fg)
                            .child(fb.message()),
                    ),
                    PanelColorFeedback::LowContrast { .. } => d.child(
                        div()
                            .id("set-panel-color-warn")
                            .px_2()
                            .py_1()
                            .rounded(crate::ui::palette::corner(5.))
                            .bg(p.warn_bg)
                            .text_size(px(11.5))
                            .text_color(p.warn_fg)
                            .child(fb.message()),
                    ),
                })
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgb;

    use super::*;
    use crate::config::SurfaceTheme;

    fn palette_for(theme: SurfaceTheme, panel_bg_hex: Option<&str>) -> OledPalette {
        let app = AppearanceSettings {
            theme,
            panel_bg_hex: panel_bg_hex.map(str::to_string),
            ..AppearanceSettings::default()
        };
        OledPalette::from_appearance(&app)
    }

    #[test]
    fn default_state_matches_theme_background_across_all_themes() {
        let state = PanelColorState::from_appearance(&AppearanceSettings::default());
        assert!(!state.is_custom());
        assert!(state.hex_input.is_empty());
        for theme in SurfaceTheme::all() {
            let p = palette_for(theme, None);
            assert_eq!(p.panel_bg, p.bg_0);
        }
    }

    #[test]
    fn default_custom_seed_passes_contrast_for_all_themes() {
        for theme in SurfaceTheme::all() {
            let p = palette_for(theme, None);
            let mut state = PanelColorState::default();
            let seeded = state.select_custom(&p);
            assert!(state.is_custom());
            assert!(matches!(
                state.evaluate_feedback(&p),
                PanelColorFeedback::Valid { .. }
            ));
            let resolved = palette_for(theme, Some(&seeded));
            assert!(
                panel_bg_passes_contrast(resolved.panel_bg, &resolved),
                "seeded custom panel color failed contrast for {theme:?}"
            );
        }
    }

    #[test]
    fn valid_hex_persists_and_invalid_or_low_contrast_does_not_persist() {
        let dark = palette_for(SurfaceTheme::ObsidianCharcoal, None);
        let mut state = PanelColorState::default();
        let initial = state.select_custom(&dark);
        let mut persisted = Some(initial);

        // Valid legible hex returns normalized uppercase for persistence.
        let accepted = state.set_hex_input("141926", &dark);
        assert_eq!(accepted.as_deref(), Some("#141926"));
        if let Some(hex) = accepted {
            persisted = Some(hex);
        }
        assert_eq!(persisted.as_deref(), Some("#141926"));
        assert!(matches!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::Valid { .. }
        ));

        // Partial/invalid hex must not overwrite persisted config.
        assert_eq!(state.set_hex_input("#141", &dark), None);
        assert_eq!(persisted.as_deref(), Some("#141926"));
        assert_eq!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::InvalidHex(HexParseError::Incomplete(3))
        );

        // Low-contrast hex must not overwrite persisted config.
        assert_eq!(state.set_hex_input("#EEEEEE", &dark), None);
        assert_eq!(persisted.as_deref(), Some("#141926"));
        assert!(matches!(
            state.evaluate_feedback(&dark),
            PanelColorFeedback::LowContrast {
                is_light_theme: false,
                using_theme_fallback: false,
                ..
            }
        ));
    }

    #[test]
    fn theme_switch_reports_theme_fallback_when_persisted_custom_is_illegible() {
        let dark_app = AppearanceSettings {
            theme: SurfaceTheme::ObsidianCharcoal,
            panel_bg_hex: Some("#141926".into()),
            ..AppearanceSettings::default()
        };
        let state = PanelColorState::from_appearance(&dark_app);
        let dark_p = OledPalette::from_appearance(&dark_app);
        assert_eq!(dark_p.panel_bg, rgb(0x141926));
        assert!(matches!(
            state.evaluate_feedback(&dark_p),
            PanelColorFeedback::Valid { .. }
        ));

        // Switch to Paper Light with the same persisted dark custom color.
        let light_p = palette_for(SurfaceTheme::PaperLight, Some("#141926"));
        assert_eq!(light_p.panel_bg, light_p.bg_0);
        let fb = state.evaluate_feedback(&light_p);
        assert!(matches!(
            fb,
            PanelColorFeedback::LowContrast {
                is_light_theme: true,
                using_theme_fallback: true,
                ..
            }
        ));
        assert!(fb.message().contains("Using theme background."));
    }

    #[test]
    fn normalize_and_reset_clear_override() {
        let dark = palette_for(SurfaceTheme::MidnightSlate, None);
        let mut state = PanelColorState::default();
        state.select_custom(&dark);
        assert_eq!(state.set_hex_input("141926", &dark).as_deref(), Some("#141926"));
        assert_eq!(
            state.normalize_hex_input_if_valid(&dark).as_deref(),
            Some("#141926")
        );
        assert_eq!(state.hex_input, "#141926");
        assert_eq!(state.normalize_hex_input_if_valid(&dark), None);

        state.reset();
        assert!(!state.is_custom());
        assert!(state.hex_input.is_empty());
        assert_eq!(state.last_valid_rgb, None);
    }
}
