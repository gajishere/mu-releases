use gpui_kit::{
    App, Hsla, Pixels, Rgba,
    component::theme::{Theme, ThemeMode},
    px, rgb, rgba,
};

use crate::config::{AppearanceSettings, CornerStyle, SurfaceTheme};
use crate::model::{AgentRoleKind, Provider};

pub const ACCENT_PRESETS: [(&str, &str); 7] = [
    ("Cat-Eye Pink", "#F75275"),
    ("Crimson", "#EF4444"),
    ("Violet", "#8B5CF6"),
    ("Cobalt", "#3B82F6"),
    ("Emerald", "#10B981"),
    ("Amber", "#F59E0B"),
    ("Monochrome", "#F3F2EE"),
];

pub fn parse_hex_rgb(hex: &str) -> Option<u32> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        u32::from_str_radix(clean, 16).ok()
    } else {
        None
    }
}

/// Strictly parses a 6-digit ASCII RGB hex color with at most one optional leading `#`.
pub fn parse_strict_hex_u32(hex: &str) -> Option<u32> {
    let trimmed = hex.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(digits, 16).ok()
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OledPalette {
    pub bg_0: Rgba,
    pub bg_1: Rgba,
    pub bg_2: Rgba,
    pub bg_3: Rgba,
    pub panel_bg: Rgba,
    pub hover: Rgba,
    pub line: Rgba,
    pub line_strong: Rgba,
    pub ink_1: Rgba,
    pub ink_2: Rgba,
    pub ink_3: Rgba,
    pub signal: Rgba,
    pub signal_fg: Rgba,
    pub signal_soft: Rgba,
    pub signal_soft_fg: Rgba,
    pub warn_bg: Rgba,
    pub warn_fg: Rgba,
    pub role_lead: Rgba,
    pub role_worker: Rgba,
    pub role_review: Rgba,
    pub diff_add_bg: Rgba,
    pub diff_add_fg: Rgba,
    pub diff_del_bg: Rgba,
    pub diff_del_fg: Rgba,
    pub syn_keyword: Rgba,
    pub syn_type: Rgba,
    pub syn_string: Rgba,
    pub syn_number: Rgba,
    pub syn_comment: Rgba,
    pub syn_macro: Rgba,
    pub backdrop: Rgba,
    pub is_light: bool,
}

impl OledPalette {
    pub fn from_appearance(app: &AppearanceSettings) -> Self {
        let mut raw_accent = parse_hex_rgb(&app.accent_hex).unwrap_or(0xf75275);
        // On Paper Light, flip bone-white Monochrome swatch to crisp charcoal ink so it stays legible
        if app.theme.is_light() && raw_accent == 0xf3f2ee {
            raw_accent = 0x18181b;
        }
        let signal = rgb(raw_accent);
        let signal_fg = best_contrast_ink(signal);
        let signal_soft = rgba((raw_accent << 8) | if app.theme.is_light() { 0x1c } else { 0x24 });

        let mut palette = match app.theme {
            SurfaceTheme::AmoledPureBlack => Self {
                bg_0: rgb(0x000000),
                bg_1: rgb(0x070709),
                bg_2: rgb(0x0e0e11),
                bg_3: rgb(0x17171c),
                panel_bg: rgb(0x000000),
                hover: rgb(0x1c1c22),
                line: rgb(0x1d1d22),
                line_strong: rgb(0x2e2e36),
                ink_1: rgb(0xf3f2ee),
                ink_2: rgb(0xb6b3ac),
                ink_3: rgb(0x8b8881),
                signal,
                signal_fg,
                signal_soft,
                signal_soft_fg: signal,
                warn_bg: rgba(0xf59e0b22),
                warn_fg: rgb(0xfbbf24),
                role_lead: rgb(0xf3f2ee),
                role_worker: rgb(0xc8c5be),
                role_review: signal,
                diff_add_bg: rgba(0x7ee08118),
                diff_add_fg: rgb(0x8ce990),
                diff_del_bg: rgba(0xf7527522),
                diff_del_fg: rgb(0xff7d99),
                syn_keyword: rgb(0xc099ff),
                syn_type: rgb(0x7dc4e4),
                syn_string: rgb(0xe5c07b),
                syn_number: rgb(0xf09a68),
                syn_comment: rgb(0x8b96a8),
                syn_macro: rgb(0x64d2c6),
                backdrop: rgba(0x000000d8),
                is_light: false,
            },
            SurfaceTheme::ObsidianCharcoal => Self {
                bg_0: rgb(0x09090b),
                bg_1: rgb(0x111115),
                bg_2: rgb(0x18181d),
                bg_3: rgb(0x212128),
                panel_bg: rgb(0x09090b),
                hover: rgb(0x272730),
                line: rgb(0x24242b),
                line_strong: rgb(0x363640),
                ink_1: rgb(0xf3f2ee),
                ink_2: rgb(0xbdbab3),
                ink_3: rgb(0x939089),
                signal,
                signal_fg,
                signal_soft,
                signal_soft_fg: signal,
                warn_bg: rgba(0xf59e0b22),
                warn_fg: rgb(0xfbbf24),
                role_lead: rgb(0xf3f2ee),
                role_worker: rgb(0xc8c5be),
                role_review: signal,
                diff_add_bg: rgba(0x7ee08118),
                diff_add_fg: rgb(0x8ce990),
                diff_del_bg: rgba(0xf7527522),
                diff_del_fg: rgb(0xff7d99),
                syn_keyword: rgb(0xc099ff),
                syn_type: rgb(0x7dc4e4),
                syn_string: rgb(0xe5c07b),
                syn_number: rgb(0xf09a68),
                syn_comment: rgb(0x8b96a8),
                syn_macro: rgb(0x64d2c6),
                backdrop: rgba(0x000000d4),
                is_light: false,
            },
            SurfaceTheme::MidnightSlate => Self {
                bg_0: rgb(0x0b0f17),
                bg_1: rgb(0x111824),
                bg_2: rgb(0x172030),
                bg_3: rgb(0x1f2b3f),
                panel_bg: rgb(0x0b0f17),
                hover: rgb(0x25334a),
                line: rgb(0x223047),
                line_strong: rgb(0x334663),
                ink_1: rgb(0xf0f4f8),
                ink_2: rgb(0xb3c0d1),
                ink_3: rgb(0x8394ab),
                signal,
                signal_fg,
                signal_soft,
                signal_soft_fg: signal,
                warn_bg: rgba(0xf59e0b22),
                warn_fg: rgb(0xfbbf24),
                role_lead: rgb(0xf0f4f8),
                role_worker: rgb(0xc2cedd),
                role_review: signal,
                diff_add_bg: rgba(0x7ee08118),
                diff_add_fg: rgb(0x8ce990),
                diff_del_bg: rgba(0xf7527522),
                diff_del_fg: rgb(0xff7d99),
                syn_keyword: rgb(0xc099ff),
                syn_type: rgb(0x7dc4e4),
                syn_string: rgb(0xe5c07b),
                syn_number: rgb(0xf09a68),
                syn_comment: rgb(0x8b96a8),
                syn_macro: rgb(0x64d2c6),
                backdrop: rgba(0x05080fd8),
                is_light: false,
            },
            SurfaceTheme::PaperLight => Self {
                bg_0: rgb(0xf8f7f4),
                bg_1: rgb(0xf0eee9),
                bg_2: rgb(0xe7e4dd),
                bg_3: rgb(0xdcd8cf),
                panel_bg: rgb(0xf8f7f4),
                hover: rgb(0xe4e0d8),
                line: rgb(0xdad6cd),
                line_strong: rgb(0xc2bdb2),
                ink_1: rgb(0x161618),
                ink_2: rgb(0x464549),
                ink_3: rgb(0x636267),
                signal,
                signal_fg,
                signal_soft,
                signal_soft_fg: signal,
                warn_bg: rgba(0xb453091c),
                warn_fg: rgb(0x92400e),
                role_lead: rgb(0x161618),
                role_worker: rgb(0x3a393d),
                role_review: signal,
                diff_add_bg: rgba(0x16a34a1c),
                diff_add_fg: rgb(0x166534),
                diff_del_bg: rgba(0xe11d481a),
                diff_del_fg: rgb(0x9f1239),
                syn_keyword: rgb(0x6d28d9),
                syn_type: rgb(0x0369a1),
                syn_string: rgb(0x8a5200),
                syn_number: rgb(0x9a3412),
                syn_comment: rgb(0x5c5b61),
                syn_macro: rgb(0x0d6861),
                backdrop: rgba(0x16161866),
                is_light: true,
            },
        };
        palette.signal_soft_fg = compute_accent_label_ink(&palette);
        palette.panel_bg = resolve_panel_bg(app.panel_bg_hex.as_deref(), &palette);
        palette
    }

    pub fn role_color(&self, kind: AgentRoleKind) -> Rgba {
        match kind {
            AgentRoleKind::Lead => self.role_lead,
            AgentRoleKind::Worker => self.role_worker,
            AgentRoleKind::Reviewer => self.role_review,
        }
    }

    pub fn provider_color(&self, provider: Provider) -> Rgba {
        if self.is_light {
            match provider {
                Provider::Anthropic => rgb(0xc25d3b),
                Provider::Google => rgb(0x2563eb),
                Provider::OpenAI => rgb(0x27272a),
                Provider::XAi => rgb(0x52525b),
            }
        } else {
            match provider {
                Provider::Anthropic => rgb(0xd97757),
                Provider::Google => rgb(0x7aa7ff),
                Provider::OpenAI => rgb(0xd4d4d8),
                Provider::XAi => rgb(0xa1a1aa),
            }
        }
    }

    /// Primary ink for the Mu vector logo mark (`icons/mu-body.svg`), guaranteeing
    /// high contrast against the active surface background on both dark and light themes.
    pub fn logo_ink(&self) -> Rgba {
        self.ink_1
    }

    /// Accent color for the Mu logo cat-eye dot (`icons/mu-eye.svg`) with >= 3:1
    /// contrast against `bg_0` on every surface.
    pub fn logo_eye_color(&self) -> Rgba {
        if wcag_contrast(self.signal, self.bg_0) >= 3.0 {
            self.signal
        } else if self.is_light {
            rgb(0xc2410c)
        } else {
            rgb(0xfc7345)
        }
    }
}

/// How much rounder or sharper than Balanced everything is (f32 bits), set with the theme.
static CORNERS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1f32.to_bits());

/// A corner drawn at `base` px under Balanced, in the chosen corner style. Real circles use
/// `rounded_full` instead.
pub fn corner(base: f32) -> Pixels {
    px(corner_px(base))
}

pub fn corner_px(base: f32) -> f32 {
    base * f32::from_bits(CORNERS.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn apply_gpui_theme(appearance: &AppearanceSettings, cx: &mut App) {
    let corners = appearance.corner_style.radius_px() / CornerStyle::Balanced.radius_px();
    CORNERS.store(corners.to_bits(), std::sync::atomic::Ordering::Relaxed);
    let mode = if appearance.theme.is_light() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    let p = OledPalette::from_appearance(appearance);
    let theme = Theme::global_mut(cx);
    theme.font_family = crate::config::UI_FONT.into();
    theme.radius = corner(6.);
    theme.radius_lg = corner(8.);
    theme.mono_font_family = appearance.code_font.clone().into();
    theme.colors.background = Hsla::from(p.bg_0);
    theme.colors.title_bar = Hsla::from(p.bg_0);
    theme.colors.title_bar_border = Hsla::from(p.line);
    theme.colors.foreground = Hsla::from(p.ink_1);
    theme.colors.muted = Hsla::from(p.bg_1);
    theme.colors.muted_foreground = Hsla::from(p.ink_2);
    theme.colors.accent = Hsla::from(p.bg_2);
    theme.colors.accent_foreground = Hsla::from(p.ink_1);
    theme.colors.link = Hsla::from(p.signal);
    theme.colors.link_hover = Hsla::from(p.signal);
    theme.colors.selection = Hsla::from(p.signal_soft);
    theme.colors.table_head = Hsla::from(p.bg_1);
    theme.colors.table_head_foreground = Hsla::from(p.ink_1);
    theme.colors.table_hover = Hsla::from(p.hover);
    theme.colors.border = Hsla::from(p.line);
    theme.colors.input = Hsla::from(p.line_strong);
    theme.colors.ring = Hsla::from(p.signal);
    theme.colors.caret = Hsla::from(p.signal);
    theme.colors.primary = Hsla::from(p.signal);
    theme.colors.primary_foreground = Hsla::from(p.signal_fg);
    theme.colors.secondary = Hsla::from(p.bg_2);
    theme.colors.secondary_foreground = Hsla::from(p.ink_1);
    theme.colors.popover = Hsla::from(p.bg_2);
    theme.colors.popover_foreground = Hsla::from(p.ink_1);
    theme.colors.scrollbar = Hsla::from(rgba(0x00000000));
    theme.colors.scrollbar_thumb = Hsla::from(if p.is_light {
        rgb(0xc5c1b8)
    } else {
        rgb(0x23232a)
    });
    theme.colors.scrollbar_thumb_hover = Hsla::from(if p.is_light {
        rgb(0xa8a39a)
    } else {
        rgb(0x353542)
    });
    Theme::sync_base(cx);
}

pub fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(c: Rgba) -> f32 {
    0.2126 * srgb_to_linear(c.r) + 0.7152 * srgb_to_linear(c.g) + 0.0722 * srgb_to_linear(c.b)
}

pub fn blend_over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = fg.a.clamp(0.0, 1.0);
    Rgba {
        r: fg.r * a + bg.r * (1.0 - a),
        g: fg.g * a + bg.g * (1.0 - a),
        b: fg.b * a + bg.b * (1.0 - a),
        a: 1.0,
    }
}

pub fn wcag_contrast(fg: Rgba, bg: Rgba) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

pub const WCAG_AA_NORMAL_TEXT: f32 = 4.5;

/// Minimum WCAG contrast ratio required between a custom panel background and
/// both primary (`ink_1`) and secondary (`ink_2`) panel text in the active theme.
pub const PANEL_BG_MIN_CONTRAST: f32 = WCAG_AA_NORMAL_TEXT;

/// Returns the minimum WCAG contrast ratio of `bg` against `p.ink_1` and `p.ink_2`.
pub fn panel_bg_min_contrast(bg: Rgba, p: &OledPalette) -> f32 {
    wcag_contrast(p.ink_1, bg).min(wcag_contrast(p.ink_2, bg))
}

/// Returns `true` when `bg` meets WCAG AA contrast against both `p.ink_1` and `p.ink_2`.
pub fn panel_bg_passes_contrast(bg: Rgba, p: &OledPalette) -> bool {
    panel_bg_min_contrast(bg, p) >= PANEL_BG_MIN_CONTRAST
}

/// Resolves an optional custom panel background `#RRGGBB` against `p`, falling back
/// to `p.bg_0` when unset, syntactically invalid, or below `PANEL_BG_MIN_CONTRAST`.
pub fn resolve_panel_bg(panel_bg_hex: Option<&str>, p: &OledPalette) -> Rgba {
    panel_bg_hex
        .and_then(parse_strict_hex_u32)
        .map(rgb)
        .filter(|&bg| panel_bg_passes_contrast(bg, p))
        .unwrap_or(p.bg_0)
}

/// Returns high-contrast ink over any solid fill, preferring `#161618` or `#FFFFFF`
/// when the stronger choice meets WCAG AA normal text (4.5:1), and falling back to
/// pure black `#000000` when neither passes (such as mid-grays like `#777777`).
pub fn best_contrast_ink(bg: Rgba) -> Rgba {
    let dark = rgb(0x161618);
    let light = rgb(0xFFFFFF);
    let light_ratio = wcag_contrast(light, bg);
    let dark_ratio = wcag_contrast(dark, bg);

    if light_ratio >= dark_ratio && light_ratio >= WCAG_AA_NORMAL_TEXT {
        light
    } else if dark_ratio >= WCAG_AA_NORMAL_TEXT {
        dark
    } else {
        let black = rgb(0x000000);
        if wcag_contrast(black, bg) >= light_ratio {
            black
        } else {
            light
        }
    }
}

fn compute_accent_label_ink(p: &OledPalette) -> Rgba {
    let surfaces = [
        p.bg_0,
        p.bg_1,
        p.bg_2,
        blend_over(p.signal_soft, p.bg_0),
        blend_over(p.signal_soft, p.bg_1),
        blend_over(p.signal_soft, p.bg_2),
    ];
    if surfaces
        .iter()
        .all(|&bg| wcag_contrast(p.signal, bg) >= WCAG_AA_NORMAL_TEXT)
    {
        p.signal
    } else {
        p.ink_1
    }
}

/// Returns a legible foreground ink (>= 4.5:1) for selected labels on accent-tinted
/// or neutral surfaces, preserving the true accent swatch, border, and soft tint.
pub fn accent_label_ink(p: &OledPalette) -> Rgba {
    p.signal_soft_fg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_mark_colors_reach_at_least_3_to_1_contrast_on_every_surface() {
        let accents = ACCENT_PRESETS
            .iter()
            .map(|(_, hex)| *hex)
            .chain(["#000000", "#FFFFFF"]);

        for theme in SurfaceTheme::all() {
            for hex in accents.clone() {
                let app = AppearanceSettings {
                    theme,
                    accent_hex: hex.to_string(),
                    ..AppearanceSettings::default()
                };
                let p = OledPalette::from_appearance(&app);
                let body_ratio = wcag_contrast(p.logo_ink(), p.bg_0);
                assert!(
                    body_ratio >= 3.0,
                    "logo body on {:?} (accent {}) contrast {:.2}:1 < 3.0:1",
                    theme,
                    hex,
                    body_ratio
                );
                let eye_ratio = wcag_contrast(p.logo_eye_color(), p.bg_0);
                assert!(
                    eye_ratio >= 3.0,
                    "logo eye on {:?} (accent {}) contrast {:.2}:1 < 3.0:1",
                    theme,
                    hex,
                    eye_ratio
                );
            }
        }
    }

    #[test]
    fn solid_soft_accent_and_warning_tokens_meet_wcag_aa_composited_across_all_themes_and_accents() {
        let accents = ACCENT_PRESETS
            .iter()
            .map(|(_, hex)| *hex)
            .chain(["#000000", "#FFFFFF"]);

        for theme in SurfaceTheme::all() {
            for hex in accents.clone() {
                let app = AppearanceSettings {
                    theme,
                    accent_hex: hex.to_string(),
                    ..AppearanceSettings::default()
                };
                let p = OledPalette::from_appearance(&app);

                // 1. Solid signal foreground on solid signal fill
                let solid_ratio = wcag_contrast(p.signal_fg, p.signal);
                assert!(
                    solid_ratio >= WCAG_AA_NORMAL_TEXT,
                    "signal_fg on solid signal for {:?} ({}) = {:.2}:1 < 4.5:1",
                    theme,
                    hex,
                    solid_ratio
                );

                // 2. Soft accent foreground composited over bg_0 / bg_1 / bg_2 and raw surfaces
                for (name, base) in [("bg_0", p.bg_0), ("bg_1", p.bg_1), ("bg_2", p.bg_2)] {
                    let soft_composited = blend_over(p.signal_soft, base);
                    let soft_ratio = wcag_contrast(p.signal_soft_fg, soft_composited);
                    assert!(
                        soft_ratio >= WCAG_AA_NORMAL_TEXT,
                        "signal_soft_fg on signal_soft over {} for {:?} ({}) = {:.2}:1 < 4.5:1",
                        name,
                        theme,
                        hex,
                        soft_ratio
                    );
                    let raw_ratio = wcag_contrast(p.signal_soft_fg, base);
                    assert!(
                        raw_ratio >= WCAG_AA_NORMAL_TEXT,
                        "signal_soft_fg on {} for {:?} ({}) = {:.2}:1 < 4.5:1",
                        name,
                        theme,
                        hex,
                        raw_ratio
                    );

                    // 3. Warning foreground composited over warn_bg on bg_0 / bg_1 / bg_2 and raw surfaces
                    let warn_composited = blend_over(p.warn_bg, base);
                    let warn_ratio = wcag_contrast(p.warn_fg, warn_composited);
                    assert!(
                        warn_ratio >= WCAG_AA_NORMAL_TEXT,
                        "warn_fg on warn_bg over {} for {:?} ({}) = {:.2}:1 < 4.5:1",
                        name,
                        theme,
                        hex,
                        warn_ratio
                    );
                    let warn_raw_ratio = wcag_contrast(p.warn_fg, base);
                    assert!(
                        warn_raw_ratio >= WCAG_AA_NORMAL_TEXT,
                        "warn_fg on {} for {:?} ({}) = {:.2}:1 < 4.5:1",
                        name,
                        theme,
                        hex,
                        warn_raw_ratio
                    );
                }
            }
        }
    }

    #[test]
    fn panel_bg_defaults_to_bg_0_across_all_themes() {
        for theme in SurfaceTheme::all() {
            let app = AppearanceSettings {
                theme,
                ..AppearanceSettings::default()
            };
            let p = OledPalette::from_appearance(&app);
            assert_eq!(p.panel_bg, p.bg_0, "default panel_bg should match bg_0 on {theme:?}");
            assert!(
                panel_bg_passes_contrast(p.panel_bg, &p),
                "default panel_bg should pass contrast on {theme:?}"
            );
        }
    }

    #[test]
    fn panel_bg_applies_legible_custom_hex_and_falls_back_on_low_contrast_or_invalid() {
        // Legible dark custom color applies on dark themes, falls back on Paper Light.
        let dark_app = AppearanceSettings {
            theme: SurfaceTheme::ObsidianCharcoal,
            panel_bg_hex: Some("#141926".into()),
            ..AppearanceSettings::default()
        };
        let dark_p = OledPalette::from_appearance(&dark_app);
        assert_eq!(dark_p.panel_bg, rgb(0x141926));
        assert!(panel_bg_passes_contrast(dark_p.panel_bg, &dark_p));

        let switched_light = AppearanceSettings {
            theme: SurfaceTheme::PaperLight,
            panel_bg_hex: Some("#141926".into()),
            ..AppearanceSettings::default()
        };
        let switched_p = OledPalette::from_appearance(&switched_light);
        assert_eq!(switched_p.panel_bg, switched_p.bg_0);

        // Legible light custom color applies on Paper Light, falls back on dark themes.
        let light_app = AppearanceSettings {
            theme: SurfaceTheme::PaperLight,
            panel_bg_hex: Some("#ECEFF4".into()),
            ..AppearanceSettings::default()
        };
        let light_p = OledPalette::from_appearance(&light_app);
        assert_eq!(light_p.panel_bg, rgb(0xECEFF4));
        assert!(panel_bg_passes_contrast(light_p.panel_bg, &light_p));

        let switched_dark = AppearanceSettings {
            theme: SurfaceTheme::AmoledPureBlack,
            panel_bg_hex: Some("#ECEFF4".into()),
            ..AppearanceSettings::default()
        };
        let switched_dark_p = OledPalette::from_appearance(&switched_dark);
        assert_eq!(switched_dark_p.panel_bg, switched_dark_p.bg_0);

        // Malformed or partial hex values always fall back to p.bg_0.
        for bad in ["", "#", "#123", "##141926", "+14192", "#ZZZZZZ", "#1419267"] {
            let app = AppearanceSettings {
                theme: SurfaceTheme::MidnightSlate,
                panel_bg_hex: Some(bad.into()),
                ..AppearanceSettings::default()
            };
            let p = OledPalette::from_appearance(&app);
            assert_eq!(p.panel_bg, p.bg_0, "bad hex {bad:?} should fall back to bg_0");
        }
    }
}
