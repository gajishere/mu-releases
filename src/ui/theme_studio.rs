use gpui_kit::{Rgba, rgb};

use crate::config::{AppearanceSettings, Surface, SurfaceTheme};
pub use crate::ui::palette::{WCAG_AA_NORMAL_TEXT, best_contrast_ink};
use crate::ui::palette::{
    ACCENT_PRESETS, OledPalette, accent_label_ink, blend_over, wcag_contrast,
};

pub const PAPER_MONOCHROME_SOURCE_RGB: u32 = 0xF3F2EE;
pub const PAPER_MONOCHROME_REMAPPED_HEX: &str = "#18181B";
pub const PAPER_MONOCHROME_REMAP_NOTICE: &str =
    "Monochrome #F3F2EE remaps to #18181B on Paper for legibility.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_u32(raw: u32) -> Self {
        Self {
            r: ((raw >> 16) & 0xFF) as u8,
            g: ((raw >> 8) & 0xFF) as u8,
            b: (raw & 0xFF) as u8,
        }
    }

    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn to_rgba(self) -> Rgba {
        rgb(self.to_u32())
    }

    pub fn channel(self, ch: RgbChannel) -> u8 {
        match ch {
            RgbChannel::Red => self.r,
            RgbChannel::Green => self.g,
            RgbChannel::Blue => self.b,
        }
    }

    pub fn with_channel(mut self, ch: RgbChannel, value: u8) -> Self {
        match ch {
            RgbChannel::Red => self.r = value,
            RgbChannel::Green => self.g = value,
            RgbChannel::Blue => self.b = value,
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RgbChannel {
    Red,
    Green,
    Blue,
}

impl RgbChannel {
    pub const ALL: [RgbChannel; 3] = [RgbChannel::Red, RgbChannel::Green, RgbChannel::Blue];

    pub const fn index(self) -> usize {
        match self {
            RgbChannel::Red => 0,
            RgbChannel::Green => 1,
            RgbChannel::Blue => 2,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            RgbChannel::Red => "R",
            RgbChannel::Green => "G",
            RgbChannel::Blue => "B",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            RgbChannel::Red => "Red",
            RgbChannel::Green => "Green",
            RgbChannel::Blue => "Blue",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexParseError {
    Empty,
    ExtraHash,
    InvalidChars,
    Incomplete(usize),
    TooLong(usize),
}

impl HexParseError {
    pub fn message(self) -> String {
        match self {
            HexParseError::Empty => {
                "Enter 6 hex digits (for example #F75275). Preview keeps the last valid color."
                    .into()
            }
            HexParseError::ExtraHash => {
                "Use at most one leading #. Preview keeps the last valid color.".into()
            }
            HexParseError::InvalidChars => {
                "Use only 0-9 and A-F hex digits. Preview keeps the last valid color.".into()
            }
            HexParseError::Incomplete(n) => {
                format!("Need 6 hex digits ({n}/6). Preview keeps the last valid color.")
            }
            HexParseError::TooLong(n) => {
                format!("Use exactly 6 hex digits (got {n}). Preview keeps the last valid color.")
            }
        }
    }
}

/// Strictly parses a 6-digit ASCII RGB hex color with at most one optional leading `#`.
pub fn parse_strict_hex_rgb(input: &str) -> Result<RgbColor, HexParseError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(HexParseError::Empty);
    }
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if digits.starts_with('#') {
        return Err(HexParseError::ExtraHash);
    }
    if digits.is_empty() {
        return Err(HexParseError::Incomplete(0));
    }
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HexParseError::InvalidChars);
    }
    if digits.len() < 6 {
        return Err(HexParseError::Incomplete(digits.len()));
    }
    if digits.len() > 6 {
        return Err(HexParseError::TooLong(digits.len()));
    }
    let r = u8::from_str_radix(&digits[0..2], 16).map_err(|_| HexParseError::InvalidChars)?;
    let g = u8::from_str_radix(&digits[2..4], 16).map_err(|_| HexParseError::InvalidChars)?;
    let b = u8::from_str_radix(&digits[4..6], 16).map_err(|_| HexParseError::InvalidChars)?;
    Ok(RgbColor::new(r, g, b))
}

pub fn accent_name_for_hex(hex: &str) -> &'static str {
    ACCENT_PRESETS
        .iter()
        .find(|(_, preset_hex)| preset_hex.eq_ignore_ascii_case(hex))
        .map(|(name, _)| *name)
        .unwrap_or("Custom")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RgbTrackBounds {
    pub left_px: f32,
    pub width_px: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveRgbSliderDrag {
    pub channel: RgbChannel,
    pub track: RgbTrackBounds,
}

/// Maps a horizontal pointer coordinate `x_px` against a laid-out slider track
/// `[left_px, left_px + width_px]` to a linear `0..=255` channel value (nearest
/// integer value, clamped to endpoints).
pub fn rgb_value_from_track_x(x_px: f32, track: RgbTrackBounds) -> u8 {
    if !x_px.is_finite() || !track.left_px.is_finite() || !track.width_px.is_finite() {
        return 0;
    }
    if track.width_px <= 0.0 {
        return if x_px <= track.left_px { 0 } else { 255 };
    }
    let t = ((x_px - track.left_px) / track.width_px).clamp(0.0, 1.0);
    (t * 255.0).round().clamp(0.0, 255.0) as u8
}

pub fn is_paper_monochrome_remapped(theme: Surface, accent: RgbColor) -> bool {
    theme.is_light() && accent.to_u32() == PAPER_MONOCHROME_SOURCE_RGB
}

#[derive(Debug, Clone)]
pub struct SurfaceContrastReport {
    pub theme: Surface,
    pub palette: OledPalette,
    pub paper_monochrome_remapped: bool,
    pub effective_accent_hex: String,
    /// Raw effective accent (`p.signal`) rendered as text directly on `p.bg_0`.
    pub accent_on_base_ratio: f32,
    pub accent_on_base_passes: bool,
    /// Actual selected label ink (`accent_label_ink(&p)`) rendered over `blend_over(p.signal_soft, p.bg_0)`.
    pub selected_label_ink: Rgba,
    #[allow(dead_code)]
    pub selected_fill_blended: Rgba,
    pub selected_label_ratio: f32,
    pub selected_label_passes: bool,
    pub selected_label_uses_accent: bool,
    /// Primary body text (`p.ink_1`) over `p.bg_0`.
    pub primary_text_ratio: f32,
    pub primary_text_passes: bool,
}

impl SurfaceContrastReport {
    pub fn compute(theme: impl Into<Surface>, accent: RgbColor) -> Self {
        let theme = theme.into();
        let accent_hex = accent.to_hex();
        let mut app = AppearanceSettings {
            accent_hex: accent_hex.clone(),
            ..AppearanceSettings::default()
        };
        app.set_surface(theme);
        let palette = OledPalette::from_appearance(&app);
        let paper_monochrome_remapped = is_paper_monochrome_remapped(theme, accent);
        let effective_accent_hex = if paper_monochrome_remapped {
            PAPER_MONOCHROME_REMAPPED_HEX.to_string()
        } else {
            accent_hex
        };

        let accent_on_base_ratio = wcag_contrast(palette.signal, palette.bg_0);
        let accent_on_base_passes = accent_on_base_ratio >= WCAG_AA_NORMAL_TEXT;

        let selected_label_ink = accent_label_ink(&palette);
        let selected_fill_blended = blend_over(palette.signal_soft, palette.bg_0);
        let selected_label_ratio = wcag_contrast(selected_label_ink, selected_fill_blended);
        let selected_label_passes = selected_label_ratio >= WCAG_AA_NORMAL_TEXT;
        let selected_label_uses_accent = selected_label_ink == palette.signal;

        let primary_text_ratio = wcag_contrast(palette.ink_1, palette.bg_0);
        let primary_text_passes = primary_text_ratio >= WCAG_AA_NORMAL_TEXT;

        Self {
            theme,
            palette,
            paper_monochrome_remapped,
            effective_accent_hex,
            accent_on_base_ratio,
            accent_on_base_passes,
            selected_label_ink,
            selected_fill_blended,
            selected_label_ratio,
            selected_label_passes,
            selected_label_uses_accent,
            primary_text_ratio,
            primary_text_passes,
        }
    }

    /// Pure deduplicated list of notices applicable to this surface report.
    pub fn notices(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.paper_monochrome_remapped {
            push_unique_notice(&mut out, PAPER_MONOCHROME_REMAP_NOTICE);
        }
        out
    }
}

fn push_unique_notice(out: &mut Vec<&'static str>, notice: &'static str) {
    if !out.contains(&notice) {
        out.push(notice);
    }
}

#[derive(Debug, Clone)]
pub struct ThemeStudioState {
    pub draft_theme: Surface,
    /// The user's own background color, compared next to the ready-made themes.
    pub own_color: Option<u32>,
    pub hex_input: String,
    pub last_valid_rgb: RgbColor,
    pub input_error: Option<HexParseError>,
    pub active_rgb_drag: Option<ActiveRgbSliderDrag>,
    pub has_unsaved_draft: bool,
}

impl ThemeStudioState {
    pub fn from_appearance(app: &AppearanceSettings) -> Self {
        let rgb = parse_strict_hex_rgb(&app.accent_hex)
            .unwrap_or_else(|_| RgbColor::from_u32(0xF75275));
        Self {
            draft_theme: app.surface(),
            own_color: app.own_color(),
            hex_input: rgb.to_hex(),
            last_valid_rgb: rgb,
            input_error: None,
            active_rgb_drag: None,
            has_unsaved_draft: false,
        }
    }

    /// Synchronizes the draft to the active app appearance, clearing stale errors
    /// and marking the draft as clean.
    pub fn sync_from_appearance(&mut self, app: &AppearanceSettings) {
        let rgb = parse_strict_hex_rgb(&app.accent_hex)
            .unwrap_or_else(|_| RgbColor::from_u32(0xF75275));
        self.draft_theme = app.surface();
        self.own_color = app.own_color();
        self.last_valid_rgb = rgb;
        self.hex_input = rgb.to_hex();
        self.input_error = None;
        self.active_rgb_drag = None;
        self.has_unsaved_draft = false;
    }

    /// Synchronizes from active appearance only when the user does not have an
    /// unsaved draft in Studio, preventing Settings edits from silently clobbering
    /// unapplied Theme Studio work.
    pub fn sync_from_appearance_if_clean(&mut self, app: &AppearanceSettings) -> bool {
        if self.has_unsaved_draft {
            return false;
        }
        self.sync_from_appearance(app);
        true
    }

    /// Clears `has_unsaved_draft` if the user's Studio edits now match `active`.
    /// Never flips a clean state to dirty just because `active` changed externally.
    pub fn refresh_unsaved_draft(&mut self, active: &AppearanceSettings) {
        self.own_color = active.own_color();
        if self.has_unsaved_draft {
            self.has_unsaved_draft = self.is_dirty(active);
        }
    }

    pub fn draft_accent_hex(&self) -> String {
        self.last_valid_rgb.to_hex()
    }

    pub fn draft_accent_label(&self) -> &'static str {
        accent_name_for_hex(&self.draft_accent_hex())
    }

    pub fn select_surface(&mut self, theme: impl Into<Surface>) -> bool {
        let theme = theme.into();
        self.active_rgb_drag = None;
        if self.draft_theme == theme {
            return false;
        }
        self.draft_theme = theme;
        self.has_unsaved_draft = true;
        true
    }

    pub fn select_preset(&mut self, hex: &str) -> bool {
        self.active_rgb_drag = None;
        let Ok(rgb) = parse_strict_hex_rgb(hex) else {
            return false;
        };
        self.last_valid_rgb = rgb;
        self.hex_input = rgb.to_hex();
        self.input_error = None;
        self.has_unsaved_draft = true;
        true
    }

    pub fn set_hex_input(&mut self, raw: &str) {
        self.active_rgb_drag = None;
        self.hex_input = raw.to_string();
        self.has_unsaved_draft = true;
        match parse_strict_hex_rgb(raw) {
            Ok(rgb) => {
                self.last_valid_rgb = rgb;
                self.input_error = None;
            }
            Err(err) => {
                self.input_error = Some(err);
            }
        }
    }

    pub fn normalize_hex_input_if_valid(&mut self) -> bool {
        if self.input_error.is_none() {
            let normalized = self.last_valid_rgb.to_hex();
            if self.hex_input != normalized {
                self.hex_input = normalized;
                return true;
            }
        }
        false
    }

    pub fn set_rgb_channel(&mut self, ch: RgbChannel, value: u8) -> bool {
        let next = self.last_valid_rgb.with_channel(ch, value);
        let changed = next != self.last_valid_rgb || self.input_error.is_some();
        self.last_valid_rgb = next;
        self.hex_input = next.to_hex();
        self.input_error = None;
        if changed {
            self.has_unsaved_draft = true;
        }
        changed
    }

    pub fn step_rgb_channel(&mut self, ch: RgbChannel, delta: i16) -> bool {
        self.active_rgb_drag = None;
        let current = self.last_valid_rgb.channel(ch) as i16;
        let next_val = (current + delta).clamp(0, 255) as u8;
        self.set_rgb_channel(ch, next_val)
    }

    pub fn begin_rgb_drag(
        &mut self,
        channel: RgbChannel,
        track: RgbTrackBounds,
        x_px: f32,
    ) -> bool {
        self.active_rgb_drag = Some(ActiveRgbSliderDrag { channel, track });
        let value = rgb_value_from_track_x(x_px, track);
        self.set_rgb_channel(channel, value)
    }

    pub fn update_rgb_drag(&mut self, x_px: f32, latest_track: Option<RgbTrackBounds>) -> bool {
        let Some(mut drag) = self.active_rgb_drag else {
            return false;
        };
        if let Some(track) = latest_track {
            drag.track = track;
            self.active_rgb_drag = Some(drag);
        }
        let value = rgb_value_from_track_x(x_px, drag.track);
        self.set_rgb_channel(drag.channel, value)
    }

    pub fn end_rgb_drag(&mut self) -> bool {
        self.active_rgb_drag.take().is_some()
    }

    pub fn has_unapplied_changes(&self, active: &AppearanceSettings) -> bool {
        let active_hex = parse_strict_hex_rgb(&active.accent_hex)
            .map(|c| c.to_hex())
            .unwrap_or_else(|_| active.accent_hex.to_uppercase());
        self.draft_theme != active.surface() || self.draft_accent_hex() != active_hex
    }

    pub fn is_dirty(&self, active: &AppearanceSettings) -> bool {
        self.input_error.is_some() || self.has_unapplied_changes(active)
    }

    pub fn can_apply(&self, active: &AppearanceSettings) -> bool {
        self.input_error.is_none() && self.has_unapplied_changes(active)
    }

    pub fn revert_to(&mut self, active: &AppearanceSettings) {
        self.sync_from_appearance(active);
    }

    /// Applies ONLY `draft_theme` and normalized `draft_accent_hex` to `active`,
    /// preserving all other `AppearanceSettings` fields.
    pub fn apply_to(&mut self, active: &mut AppearanceSettings) -> bool {
        self.active_rgb_drag = None;
        if !self.can_apply(active) {
            return false;
        }
        let normalized = self.last_valid_rgb.to_hex();
        self.hex_input = normalized.clone();
        active.set_surface(self.draft_theme);
        active.accent_hex = normalized;
        self.has_unsaved_draft = false;
        true
    }

    pub fn contrast_report(&self, theme: impl Into<Surface>) -> SurfaceContrastReport {
        SurfaceContrastReport::compute(theme, self.last_valid_rgb)
    }

    pub fn all_surface_reports(&self) -> [SurfaceContrastReport; 4] {
        [
            self.contrast_report(SurfaceTheme::AmoledPureBlack),
            self.contrast_report(SurfaceTheme::ObsidianCharcoal),
            self.contrast_report(SurfaceTheme::MidnightSlate),
            self.contrast_report(SurfaceTheme::PaperLight),
        ]
    }

    /// Pure deduplicated list of notices across all surface previews in Theme Studio.
    #[allow(dead_code)]
    pub fn deduplicated_notices(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for report in self.all_surface_reports() {
            for notice in report.notices() {
                push_unique_notice(&mut out, notice);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AnimationFeel, CornerStyle, FontScale, UiDensity};

    #[test]
    fn strict_hex_parser_accepts_valid_and_normalizes() {
        let a = parse_strict_hex_rgb("#f75275").expect("lowercase with #");
        assert_eq!(a, RgbColor::new(0xF7, 0x52, 0x75));
        assert_eq!(a.to_hex(), "#F75275");

        let b = parse_strict_hex_rgb("  3b82f6  ").expect("without # with spaces");
        assert_eq!(b, RgbColor::new(0x3B, 0x82, 0xF6));
        assert_eq!(b.to_hex(), "#3B82F6");

        let black = parse_strict_hex_rgb("#000000").expect("pure black");
        assert_eq!(black.to_hex(), "#000000");

        let white = parse_strict_hex_rgb("ffffff").expect("pure white");
        assert_eq!(white.to_hex(), "#FFFFFF");
    }

    #[test]
    fn strict_hex_parser_rejects_invalid_and_incomplete_inputs() {
        assert_eq!(parse_strict_hex_rgb(""), Err(HexParseError::Empty));
        assert_eq!(parse_strict_hex_rgb("   "), Err(HexParseError::Empty));
        assert_eq!(parse_strict_hex_rgb("#"), Err(HexParseError::Incomplete(0)));
        assert_eq!(
            parse_strict_hex_rgb("##F75275"),
            Err(HexParseError::ExtraHash)
        );
        assert_eq!(
            parse_strict_hex_rgb("#F75"),
            Err(HexParseError::Incomplete(3))
        );
        assert_eq!(
            parse_strict_hex_rgb("#F752750"),
            Err(HexParseError::TooLong(7))
        );
        assert_eq!(
            parse_strict_hex_rgb("#F7527G"),
            Err(HexParseError::InvalidChars)
        );
        assert_eq!(
            parse_strict_hex_rgb("+12345"),
            Err(HexParseError::InvalidChars)
        );
        assert_eq!(
            parse_strict_hex_rgb("#12345 "),
            Err(HexParseError::Incomplete(5))
        );
        assert_eq!(
            parse_strict_hex_rgb("#12 456"),
            Err(HexParseError::InvalidChars)
        );
    }

    #[test]
    fn invalid_input_preserves_last_valid_preview_and_disables_apply() {
        let active = AppearanceSettings::default();
        let mut studio = ThemeStudioState::from_appearance(&active);

        studio.set_hex_input("#22AA88");
        assert!(studio.input_error.is_none());
        assert_eq!(studio.draft_accent_hex(), "#22AA88");
        assert!(studio.can_apply(&active));

        // Typing incomplete or invalid hex preserves #22AA88 for live preview
        studio.set_hex_input("#22AA");
        assert_eq!(studio.input_error, Some(HexParseError::Incomplete(4)));
        assert_eq!(studio.draft_accent_hex(), "#22AA88");
        assert!(!studio.can_apply(&active));
        assert!(studio.is_dirty(&active));

        // Tuning an RGB channel recovers from error and syncs hex input
        assert!(studio.step_rgb_channel(RgbChannel::Red, 16));
        assert!(studio.input_error.is_none());
        assert_eq!(studio.draft_accent_hex(), "#32AA88");
        assert_eq!(studio.hex_input, "#32AA88");
        assert!(studio.can_apply(&active));
    }

    #[test]
    fn rgb_channel_tuning_clamps_and_syncs_hex() {
        let active = AppearanceSettings::default();
        let mut studio = ThemeStudioState::from_appearance(&active);

        studio.set_rgb_channel(RgbChannel::Red, 0);
        studio.set_rgb_channel(RgbChannel::Green, 255);
        studio.set_rgb_channel(RgbChannel::Blue, 128);
        assert_eq!(studio.hex_input, "#00FF80");
        assert_eq!(studio.draft_accent_hex(), "#00FF80");

        studio.step_rgb_channel(RgbChannel::Red, -20);
        studio.step_rgb_channel(RgbChannel::Green, 20);
        assert_eq!(studio.last_valid_rgb, RgbColor::new(0, 255, 128));
    }

    #[test]
    fn contrast_report_accounts_for_alpha_blending_and_paper_monochrome_remap() {
        // Paper Light + Monochrome (#F3F2EE) remaps to #18181B inside OledPalette::from_appearance
        let mono = RgbColor::from_u32(0xF3F2EE);
        let paper = SurfaceContrastReport::compute(SurfaceTheme::PaperLight, mono);
        assert!(paper.paper_monochrome_remapped);
        assert_eq!(paper.effective_accent_hex, "#18181B");
        assert!(
            paper.accent_on_base_ratio > 15.0,
            "remapped charcoal accent on Paper should have high contrast, got {}",
            paper.accent_on_base_ratio
        );
        assert!(paper.accent_on_base_passes);
        assert!(paper.selected_label_passes);
        assert!(paper.selected_label_uses_accent);

        // On Void dark, #F3F2EE is NOT remapped
        let void = SurfaceContrastReport::compute(SurfaceTheme::AmoledPureBlack, mono);
        assert!(!void.paper_monochrome_remapped);
        assert_eq!(void.effective_accent_hex, "#F3F2EE");
        assert!(void.accent_on_base_passes);

        // Pure black accent on Void dark: raw accent on base fails (<4.5:1),
        // while selected_label_ink falls back to p.ink_1 so selected pill stays legible (>=4.5:1)
        let black = RgbColor::new(0, 0, 0);
        let void_black = SurfaceContrastReport::compute(SurfaceTheme::AmoledPureBlack, black);
        assert!(!void_black.accent_on_base_passes);
        assert!((void_black.accent_on_base_ratio - 1.0).abs() < 0.01);
        assert!(!void_black.selected_label_uses_accent);
        assert!(void_black.selected_label_passes);

        // Pure white accent on Paper light: raw accent on base fails (<4.5:1),
        // while selected_label_ink falls back to p.ink_1 so selected pill stays legible (>=4.5:1)
        let white = RgbColor::new(255, 255, 255);
        let paper_white = SurfaceContrastReport::compute(SurfaceTheme::PaperLight, white);
        assert!(!paper_white.accent_on_base_passes);
        assert!(paper_white.accent_on_base_ratio < 1.2);
        assert!(!paper_white.selected_label_uses_accent);
        assert!(paper_white.selected_label_passes);

        // Blended fill matches blend_over(signal_soft, bg_0)
        let expected_fill = blend_over(paper_white.palette.signal_soft, paper_white.palette.bg_0);
        assert_eq!(paper_white.selected_fill_blended, expected_fill);
    }

    #[test]
    fn apply_only_mutates_theme_and_accent_and_revert_restores_active() {
        let mut active = AppearanceSettings {
            surface_hex: None,
            custom_surface: false,
            theme: SurfaceTheme::ObsidianCharcoal,
            accent_hex: "#3B82F6".into(),
            panel_bg_hex: Some("#141926".into()),
            font_scale: FontScale::Comfortable,
            density: UiDensity::Relaxed,
            corner_style: CornerStyle::Soft,
            animation_feel: AnimationFeel::Instant,
            show_provider_logos: false,
            code_font: "Fira Code".into(),
            own_fonts: true,
            high_refresh_120hz: false,
        };
        let mut studio = ThemeStudioState::from_appearance(&active);
        assert!(!studio.is_dirty(&active));
        assert!(!studio.can_apply(&active));

        studio.select_surface(SurfaceTheme::PaperLight);
        studio.set_hex_input("14b8a6");
        assert!(studio.is_dirty(&active));
        assert!(studio.can_apply(&active));

        // Revert restores active values
        studio.revert_to(&active);
        assert_eq!(studio.draft_theme, SurfaceTheme::ObsidianCharcoal);
        assert_eq!(studio.hex_input, "#3B82F6");
        assert!(!studio.is_dirty(&active));

        // Now edit and apply
        studio.select_surface(SurfaceTheme::MidnightSlate);
        studio.set_hex_input("e11d48");
        assert!(studio.apply_to(&mut active));
        assert_eq!(active.theme, SurfaceTheme::MidnightSlate);
        assert_eq!(active.accent_hex, "#E11D48");
        assert_eq!(studio.hex_input, "#E11D48");
        assert!(!studio.is_dirty(&active));

        // All other fields remain untouched
        assert_eq!(active.panel_bg_hex.as_deref(), Some("#141926"));
        assert_eq!(active.font_scale, FontScale::Comfortable);
        assert_eq!(active.density, UiDensity::Relaxed);
        assert_eq!(active.corner_style, CornerStyle::Soft);
        assert_eq!(active.animation_feel, AnimationFeel::Instant);
        assert!(!active.show_provider_logos);
        assert_eq!(active.code_font, "Fira Code");
        assert!(!active.high_refresh_120hz);
    }

    #[test]
    fn rgb_slider_track_mapping_is_linear_fine_grained_and_clamps_to_endpoints() {
        let track_255 = RgbTrackBounds {
            left_px: 60.0,
            width_px: 255.0,
        };
        assert_eq!(rgb_value_from_track_x(0.0, track_255), 0);
        assert_eq!(rgb_value_from_track_x(60.0, track_255), 0);
        assert_eq!(rgb_value_from_track_x(61.0, track_255), 1);
        assert_eq!(rgb_value_from_track_x(103.0, track_255), 43);
        assert_eq!(rgb_value_from_track_x(188.0, track_255), 128);
        assert_eq!(rgb_value_from_track_x(314.0, track_255), 254);
        assert_eq!(rgb_value_from_track_x(315.0, track_255), 255);
        assert_eq!(rgb_value_from_track_x(500.0, track_255), 255);

        // Compact track (~140px): nearest-pixel linear mapping reaches non-16-step values
        let track_compact = RgbTrackBounds {
            left_px: 48.0,
            width_px: 140.0,
        };
        assert_eq!(rgb_value_from_track_x(48.0, track_compact), 0);
        assert_eq!(rgb_value_from_track_x(188.0, track_compact), 255);
        assert_eq!(rgb_value_from_track_x(48.0 + 70.0, track_compact), 128);
        let fine = rgb_value_from_track_x(48.0 + 23.0, track_compact);
        assert_eq!(fine, 42);
        assert_ne!(fine % 16, 0, "should not snap to coarse 16-value stops");

        // Degenerate/non-finite safety
        let zero = RgbTrackBounds {
            left_px: 50.0,
            width_px: 0.0,
        };
        assert_eq!(rgb_value_from_track_x(49.0, zero), 0);
        assert_eq!(rgb_value_from_track_x(51.0, zero), 255);
        assert_eq!(rgb_value_from_track_x(f32::NAN, track_compact), 0);
    }

    #[test]
    fn rgb_slider_drag_captures_origin_channel_only_and_cleans_up() {
        let active = AppearanceSettings::default();
        let mut studio = ThemeStudioState::from_appearance(&active);
        let initial = studio.last_valid_rgb;
        let track = RgbTrackBounds {
            left_px: 50.0,
            width_px: 255.0,
        };

        // Drag move without originating press on a track does nothing.
        assert!(!studio.update_rgb_drag(120.0, Some(track)));
        assert_eq!(studio.last_valid_rgb, initial);

        // Begin drag on Red: only Red moves, hex input stays in sync.
        studio.begin_rgb_drag(RgbChannel::Red, track, 50.0 + 17.0);
        assert_eq!(
            studio.active_rgb_drag.map(|d| d.channel),
            Some(RgbChannel::Red)
        );
        assert_eq!(studio.last_valid_rgb.r, 17);
        assert_eq!(studio.last_valid_rgb.g, initial.g);
        assert_eq!(studio.last_valid_rgb.b, initial.b);
        assert_eq!(studio.hex_input, studio.last_valid_rgb.to_hex());

        // Dragging further updates only Red, clamping at endpoints.
        assert!(studio.update_rgb_drag(50.0 + 203.0, Some(track)));
        assert_eq!(studio.last_valid_rgb.r, 203);
        assert_eq!(studio.last_valid_rgb.g, initial.g);
        assert_eq!(studio.last_valid_rgb.b, initial.b);
        assert_eq!(studio.hex_input, studio.last_valid_rgb.to_hex());

        assert!(studio.update_rgb_drag(999.0, Some(track)));
        assert_eq!(studio.last_valid_rgb.r, 255);
        assert!(studio.update_rgb_drag(-40.0, Some(track)));
        assert_eq!(studio.last_valid_rgb.r, 0);

        // Releasing ends the drag; subsequent moves do not mutate any channel.
        assert!(studio.end_rgb_drag());
        assert!(studio.active_rgb_drag.is_none());
        assert!(!studio.update_rgb_drag(50.0 + 100.0, Some(track)));
        assert_eq!(studio.last_valid_rgb.r, 0);

        // Revert / sync / preset / stepper also clear active drag.
        studio.begin_rgb_drag(RgbChannel::Green, track, 50.0 + 99.0);
        assert!(studio.active_rgb_drag.is_some());
        studio.revert_to(&active);
        assert!(studio.active_rgb_drag.is_none());
        assert_eq!(studio.last_valid_rgb, initial);
    }

    #[test]
    fn best_contrast_ink_uses_black_fallback_on_mid_grays_and_always_meets_wcag_aa() {
        let mid_gray = rgb(0x777777);
        assert!(
            wcag_contrast(rgb(0x161618), mid_gray) < WCAG_AA_NORMAL_TEXT,
            "#161618 dips below 4.5:1 on #777777"
        );
        assert!(
            wcag_contrast(rgb(0xFFFFFF), mid_gray) < WCAG_AA_NORMAL_TEXT,
            "#FFFFFF dips below 4.5:1 on #777777"
        );
        let ink = best_contrast_ink(mid_gray);
        assert_eq!(ink, rgb(0x000000));
        assert!(
            wcag_contrast(ink, mid_gray) >= WCAG_AA_NORMAL_TEXT,
            "black fallback on #777777 must meet 4.5:1, got {}",
            wcag_contrast(ink, mid_gray)
        );

        // Dark surfaces choose white; light surfaces choose #161618
        assert_eq!(best_contrast_ink(rgb(0x000000)), rgb(0xFFFFFF));
        assert_eq!(best_contrast_ink(rgb(0x18181B)), rgb(0xFFFFFF));
        assert_eq!(best_contrast_ink(rgb(0xFFFFFF)), rgb(0x161618));
        assert_eq!(best_contrast_ink(rgb(0xF3F2EE)), rgb(0x161618));

        // Every grayscale value 0..=255 and every accent preset achieves >= 4.5:1
        for v in 0u8..=255 {
            let c = RgbColor::new(v, v, v).to_rgba();
            let chosen = best_contrast_ink(c);
            let ratio = wcag_contrast(chosen, c);
            assert!(
                ratio >= WCAG_AA_NORMAL_TEXT,
                "gray #{v:02X}{v:02X}{v:02X} ink contrast {ratio:.2}:1 < 4.5:1"
            );
        }
        for (name, hex) in ACCENT_PRESETS {
            let c = parse_strict_hex_rgb(hex).unwrap().to_rgba();
            let chosen = best_contrast_ink(c);
            let ratio = wcag_contrast(chosen, c);
            assert!(
                ratio >= WCAG_AA_NORMAL_TEXT,
                "preset {name} ({hex}) ink contrast {ratio:.2}:1 < 4.5:1"
            );
        }
    }

    #[test]
    fn external_appearance_change_does_not_overwrite_unsaved_draft() {
        let mut active = AppearanceSettings::default();
        let mut studio = ThemeStudioState::from_appearance(&active);

        // When clean, external Settings/palette change syncs into Studio on next open,
        // even if refresh_unsaved_draft is invoked before syncing.
        active.theme = SurfaceTheme::MidnightSlate;
        active.accent_hex = "#3B82F6".into();
        studio.refresh_unsaved_draft(&active);
        assert!(!studio.has_unsaved_draft);
        assert!(studio.sync_from_appearance_if_clean(&active));
        assert_eq!(studio.draft_theme, SurfaceTheme::MidnightSlate);
        assert_eq!(studio.draft_accent_hex(), "#3B82F6");

        // User edits draft in Studio without applying.
        studio.select_surface(SurfaceTheme::PaperLight);
        studio.set_hex_input("#14B8A6");
        assert!(studio.has_unsaved_draft);

        // External Settings change must NOT overwrite the unsaved draft.
        active.theme = SurfaceTheme::ObsidianCharcoal;
        active.accent_hex = "#EF4444".into();
        assert!(!studio.sync_from_appearance_if_clean(&active));
        assert_eq!(studio.draft_theme, SurfaceTheme::PaperLight);
        assert_eq!(studio.draft_accent_hex(), "#14B8A6");

        // Explicit Revert restores the latest Settings appearance and clears the flag.
        studio.revert_to(&active);
        assert!(!studio.has_unsaved_draft);
        assert_eq!(studio.draft_theme, SurfaceTheme::ObsidianCharcoal);
        assert_eq!(studio.draft_accent_hex(), "#EF4444");
    }

    #[test]
    fn surface_and_studio_notices_are_deduplicated_and_report_paper_remap_once() {
        let mono_app = AppearanceSettings {
            theme: SurfaceTheme::PaperLight,
            accent_hex: "#F3F2EE".into(),
            ..AppearanceSettings::default()
        };
        let studio = ThemeStudioState::from_appearance(&mono_app);
        let reports = studio.all_surface_reports();

        // Only PaperLight emits the #18181B remap notice, and it appears exactly once.
        let mut all_emitted = Vec::new();
        for report in &reports {
            let notices = report.notices();
            if report.theme == SurfaceTheme::PaperLight {
                assert_eq!(notices, vec![PAPER_MONOCHROME_REMAP_NOTICE]);
            } else {
                assert!(notices.is_empty());
            }
            all_emitted.extend(notices);
        }
        assert_eq!(all_emitted.len(), 1);
        assert_eq!(
            all_emitted
                .iter()
                .filter(|n| n.contains("#18181B"))
                .count(),
            1
        );

        // Studio-level deduplicated notice list also reports it once.
        let studio_notices = studio.deduplicated_notices();
        assert_eq!(studio_notices, vec![PAPER_MONOCHROME_REMAP_NOTICE]);

        // Duplicate insertion guard keeps each notice unique.
        let mut manual = Vec::new();
        push_unique_notice(&mut manual, PAPER_MONOCHROME_REMAP_NOTICE);
        push_unique_notice(&mut manual, PAPER_MONOCHROME_REMAP_NOTICE);
        assert_eq!(manual.len(), 1);

        // Non-monochrome presets produce no remap notice on any surface.
        for (_, hex) in ACCENT_PRESETS {
            if hex.eq_ignore_ascii_case("#F3F2EE") {
                continue;
            }
            let app = AppearanceSettings {
                theme: SurfaceTheme::PaperLight,
                accent_hex: hex.into(),
                ..AppearanceSettings::default()
            };
            let s = ThemeStudioState::from_appearance(&app);
            assert!(s.deduplicated_notices().is_empty());
        }
    }
}
