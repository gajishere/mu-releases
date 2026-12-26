use gpui_kit::{
    App, Hsla, Pixels, Rgba,
    component::theme::{Theme, ThemeMode},
    px, rgb, rgba,
};

use crate::config::{AppearanceSettings, CornerStyle, Surface, SurfaceTheme};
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
    pub ui: Fills,
}

/// What a theme may set apart from the colors above; without one it follows them.
#[derive(Debug, Clone, Copy)]
pub struct Fills {
    /// `bg_0` as a solid color, for text on ink. `bg_0` itself is see-through over a picture.
    pub base: Rgba,
    pub accent: gpui_kit::Background,
    /// The main button, where the theme gives it a color; it is the text color otherwise.
    pub main: Option<gpui_kit::Background>,
    pub accent_fg: Rgba,
    pub accent_hover: Option<Rgba>,
    pub quiet: Option<Rgba>,
    pub quiet_fg: Option<Rgba>,
    pub outline: Option<Rgba>,
    pub pressed: Option<Rgba>,
    pub selected: Option<Rgba>,
    pub focus: Rgba,
    pub disabled: Option<Rgba>,
    pub header: Option<Rgba>,
    pub active: Option<Rgba>,
    pub line_numbers: Option<Rgba>,
}

impl Fills {
    fn none() -> Self {
        let c = Rgba { r: 0., g: 0., b: 0., a: 0. };
        Self {
            base: c,
            accent: gpui_kit::Background::default(),
            main: None,
            accent_fg: c,
            accent_hover: None,
            quiet: None,
            quiet_fg: None,
            outline: None,
            pressed: None,
            selected: None,
            focus: c,
            disabled: None,
            header: None,
            active: None,
            line_numbers: None,
        }
    }
}

impl OledPalette {
    pub fn from_appearance(app: &AppearanceSettings) -> Self {
        let mut raw_accent = parse_hex_rgb(&app.accent_hex).unwrap_or(0xf75275);
        // On Paper Light, flip bone-white Monochrome swatch to crisp charcoal ink so it stays legible
        let light = app.surface().is_light();
        if light && raw_accent == 0xf3f2ee {
            raw_accent = 0x18181b;
        }
        let signal = rgb(raw_accent);
        let signal_fg = best_contrast_ink(signal);
        let signal_soft = rgba((raw_accent << 8) | if light { 0x1c } else { 0x24 });

        // A color of the user's own takes its text colors from the ready-made theme nearest to it.
        let theme = match app.surface() {
            Surface::Theme(t) => t,
            Surface::Custom(_) if light => SurfaceTheme::PaperLight,
            Surface::Custom(_) => SurfaceTheme::ObsidianCharcoal,
        };
        let mut palette = match theme {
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
                ui: Fills::none(),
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
                ui: Fills::none(),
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
                ui: Fills::none(),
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
                ui: Fills::none(),
            },
        };
        if let Surface::Custom(color) = app.surface() {
            palette = palette.on(color, raw_accent);
        }
        palette.signal_soft_fg = compute_accent_label_ink(&palette);
        palette.panel_bg = resolve_panel_bg(app.panel_bg_hex.as_deref(), &palette);
        palette.follow();
        palette
    }

    /// Fills that follow the other colors.
    pub(crate) fn follow(&mut self) {
        (self.ui.base, self.ui.focus) = (self.bg_0, self.signal);
        (self.ui.accent, self.ui.accent_fg) = (self.signal.into(), self.signal_fg);
    }

    /// This palette moved onto a background of any color. Panels and lines are steps of that color,
    /// and every text color is shifted until it can be read on all of them.
    fn on(self, color: u32, accent: u32) -> Self {
        thread_local! {
            // Asked for many times per frame.
            static LAST: std::cell::Cell<Option<((u32, u32), OledPalette)>> = const { std::cell::Cell::new(None) };
        }
        if let Some((key, p)) = LAST.get()
            && key == (color, accent)
        {
            return p;
        }
        let p = self.moved_onto(rgb(color));
        LAST.set(Some(((color, accent), p)));
        p
    }

    pub(crate) fn moved_onto(mut self, bg: Rgba) -> Self {
        let (far, near) = if self.is_light { (rgb(0x000000), rgb(0xffffff)) } else { (rgb(0xffffff), rgb(0x000000)) };
        // Lightness steps of Paper and of the dark themes.
        let [s1, s2, s3, hover, line, strong] =
            if self.is_light { [0.027, 0.056, 0.093, 0.07, 0.10, 0.176] } else { [0.037, 0.07, 0.11, 0.135, 0.12, 0.195] };
        let start = if self.is_light { oklab(bg)[0] } else { oklab(bg)[0].max(0.095) };
        let toward = if self.is_light { -1. } else { 1. };
        // Panels step toward the text color, as in the ready-made themes. A medium color has no
        // contrast to spare for that, so there they step away from it.
        let way = if wcag_contrast(far, at_lightness(bg, start + toward * 0.135)) >= 7. { toward } else { -toward };
        let step = |by: f32| at_lightness(bg, start + way * by);
        (self.bg_0, self.bg_1, self.bg_2, self.bg_3) = (bg, step(s1), step(s2), step(s3));
        (self.panel_bg, self.hover, self.line, self.line_strong) = (bg, step(hover), step(line), step(strong));
        let plain = [self.bg_0, self.bg_1, self.bg_2, self.bg_3, self.hover];

        // The accent is text too: links in tables, the chosen tab.
        self.signal = readable(self.signal, far, &plain[..4], 4.5);
        self.signal_fg = best_contrast_ink(self.signal);
        self.role_review = self.signal;
        // A tint that would eat the contrast of the text on it goes the other way instead.
        let tint = |c: Rgba| {
            let fits = plain.iter().all(|&b| wcag_contrast(far, blend_over(c, b)) >= 4.6);
            if fits { c } else { Rgba { a: c.a, ..near } }
        };
        self.signal_soft = tint(Rgba { a: self.signal_soft.a, ..self.signal });
        (self.warn_bg, self.diff_add_bg, self.diff_del_bg) = (tint(self.warn_bg), tint(self.diff_add_bg), tint(self.diff_del_bg));
        let on = |tints: &[Rgba]| -> Vec<Rgba> {
            plain.iter().copied().chain(tints.iter().flat_map(|&t| plain.map(|b| blend_over(t, b)))).collect()
        };

        let [_, a, b] = oklab(bg);
        let grey = (0.012 / a.hypot(b).max(0.0001)).min(0.25);
        let soft = from_oklab([if self.is_light { 0.2 } else { 0.965 }, a * grey, b * grey]);
        self.ink_1 = readable(soft, far, &on(&[self.signal_soft]), 7.);
        let top = wcag_contrast(self.ink_1, bg);
        // As far toward the background as this share of the full contrast allows.
        let ink = |share: f32| {
            (0..=60)
                .rev()
                .map(|t| mix(self.ink_1, bg, t as f32 / 80.))
                .find(|&c| wcag_contrast(c, bg) >= top * share && plain.iter().all(|&b| wcag_contrast(c, b) >= 4.6))
                .unwrap_or(self.ink_1)
        };
        (self.ink_2, self.ink_3) = (ink(0.55), ink(0.33));
        (self.role_lead, self.role_worker) = (self.ink_1, ink(0.65));
        self.warn_fg = readable(self.warn_fg, far, &on(&[self.warn_bg]), 4.6);
        let changed = on(&[self.diff_add_bg, self.diff_del_bg]);
        for c in [
            &mut self.diff_add_fg,
            &mut self.diff_del_fg,
            &mut self.syn_keyword,
            &mut self.syn_type,
            &mut self.syn_string,
            &mut self.syn_number,
            &mut self.syn_comment,
            &mut self.syn_macro,
        ] {
            *c = readable(*c, far, &changed, 4.6);
        }
        self
    }

    pub fn role_color(&self, kind: AgentRoleKind) -> Rgba {
        match kind {
            AgentRoleKind::Lead => self.role_lead,
            AgentRoleKind::Worker => self.role_worker,
            AgentRoleKind::Reviewer => self.role_review,
        }
    }

    pub fn provider_color(&self, provider: Provider) -> Rgba {
        let color = if self.is_light {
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
        };
        readable(color, rgb(if self.is_light { 0x000000 } else { 0xffffff }), &[self.bg_0, self.bg_2], 3.)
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
    let share = crate::ui::theme::corner_share();
    base * if share.is_nan() { f32::from_bits(CORNERS.load(std::sync::atomic::Ordering::Relaxed)) } else { share }
}

pub fn apply_gpui_theme(appearance: &AppearanceSettings, cx: &mut App) {
    use crate::ui::theme::{self, tokens::{Area, Role}};
    let themed = theme::active().then(|| theme::style_now(Area::App));
    let corners = match themed.as_ref().and_then(|s| s.skin.radius) {
        Some(r) => r / Area::App.base_radius(),
        None => appearance.corner_style.radius_px() / CornerStyle::Balanced.radius_px(),
    };
    CORNERS.store(corners.to_bits(), std::sync::atomic::Ordering::Relaxed);
    let p = themed.as_ref().map_or_else(|| OledPalette::from_appearance(appearance), |s| s.palette);
    let mode = if p.is_light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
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
    if matches!(appearance.surface(), Surface::Custom(_)) {
        theme.colors.scrollbar_thumb = Hsla::from(p.line_strong);
    }
    theme.colors.scrollbar_thumb_hover = Hsla::from(if p.is_light {
        rgb(0xa8a39a)
    } else {
        rgb(0x353542)
    });
    if matches!(appearance.surface(), Surface::Custom(_)) {
        theme.colors.scrollbar_thumb_hover = Hsla::from(mix(p.line_strong, p.ink_3, 0.4));
    }
    if let Some(s) = &themed {
        theme.colors.background = Hsla::from(p.ui.base);
        // Its corners are square: over a picture they would stick out of the table's round ones.
        theme.colors.table_head.a = 0.;
        theme.colors.ring = Hsla::from(p.ui.focus);
        theme.colors.primary = s.values.get(&Role::Accent).and_then(theme::tokens::Value::color).map_or(p.signal, |c| c.rgba()).into();
        theme.colors.primary_foreground = Hsla::from(p.ui.accent_fg);
        if let Some(font) = s.text(Role::Font) {
            theme.font_family = theme::fonts(font).0.into();
        }
        let bars = theme::style_now(Area::Scrollbars);
        let c = |r: Role| bars.values.get(&r).and_then(theme::tokens::Value::color);
        let bars_hover = theme::document().tokens.get(&theme::tokens::Token(Area::Scrollbars, Role::Hover)).and_then(theme::tokens::Value::color).map(|c| c.rgba());
        let thumb = c(Role::Thumb).map_or(p.line_strong, |c| c.rgba());
        theme.colors.scrollbar_thumb = Hsla::from(thumb);
        theme.colors.scrollbar_thumb_hover = Hsla::from(bars_hover.unwrap_or_else(|| mix(thumb, p.ink_1, 0.25)));
        if let Some(c) = c(Role::Track) {
            theme.colors.scrollbar = Hsla::from(c.rgba());
        }
    }
    Theme::sync_base(cx);
    if let Some(s) = &themed {
        style_headings(&s.palette, cx);
        // Tables lay this under their round corners, where it shows on anything but itself.
        gpui_kit::base::Theme::global_mut(cx).tokens.colors.background.a = 0.;
        if let Some(w) = theme::number(Area::Scrollbars, Role::Width).map(px) {
            let bars = Theme::global(cx);
            let (rest, over, track) = (bars.colors.scrollbar_thumb, bars.colors.scrollbar_thumb_hover, bars.colors.scrollbar);
            let base = gpui_kit::base::Theme::global_mut(cx);
            // The widget keeps a lane of 16 px; the handle sits in its middle.
            let inset = ((px(16.) - w) / 2.).max(px(0.));
            base.scrollbar = base.scrollbar.clone().with_styles(
                gpui_kit::base::ScrollbarStyles::default()
                    .track(|t| t.bg(track))
                    .track_hover(|t| t.bg(track))
                    .track_active(|t| t.bg(track))
                    .thumb(|t| t.bg(rest).width(w).inset(inset).radius(w / 2.))
                    .thumb_hover(|t| t.bg(over).width(w).inset(inset).radius(w / 2.))
                    .thumb_active(|t| t.bg(over).width(w).inset(inset).radius(w / 2.)),
            );
        }
    }
}

pub fn clear(c: Rgba) -> Rgba {
    Rgba { a: 0., ..c }
}

/// The main button's fill: the text color, unless the theme gives buttons a color of their own.
pub fn main_fill<E: gpui_kit::Styled>(el: E, p: impl std::borrow::Borrow<OledPalette>) -> E {
    let p = p.borrow();
    match p.ui.main {
        Some(b) => el.bg(b),
        None => el.bg(p.ink_1),
    }
}

/// Headings in answers. Text views without a style of their own take them from here.
fn style_headings(p: &OledPalette, cx: &mut App) {
    use crate::ui::theme::{self, tokens::{Area, Role}};
    use gpui_kit::{StyleRefinement, Styled as _};
    if !headings_styled() {
        return;
    }
    let head = theme::style_now(Area::Headings);
    let size = head.number(Role::TextSize).unwrap_or(100.) / 100.;
    let ink = head.palette.ink_1;
    let theme = Theme::global(cx);
    let rounded = |mut s: StyleRefinement| {
        let r = Some(theme.radius.into());
        (s.corner_radii.top_left, s.corner_radii.top_right, s.corner_radii.bottom_left, s.corner_radii.bottom_right) = (r, r, r, r);
        s
    };
    let mut table = rounded(StyleRefinement::default());
    table.overflow.x = Some(gpui_kit::Overflow::Scroll);
    table.background = table_wash();
    let style = gpui_kit::base::TextViewStyle::default()
        .with_foreground(theme.foreground)
        .with_muted_foreground(theme.muted_foreground)
        .with_link(theme.link)
        .with_link_hover(theme.link_hover)
        .with_selection(theme.selection)
        .with_code_background(theme.muted)
        .with_border(theme.border)
        .with_code_block(rounded(StyleRefinement::default()))
        .with_table(table)
        .with_table_head(StyleRefinement::default().bg(theme.table_head).text_color(theme.table_head_foreground))
        .with_table_row_hover(theme.table_hover)
        .with_inline_code(gpui_kit::HighlightStyle { background_color: Some(theme.accent), ..Default::default() })
        .with_dark(!p.is_light)
        .with_heading(move |level| {
            let em = [2., 1.5, 1.25, 1.125, 1., 1.][(level.clamp(1, 6) - 1) as usize];
            let s = StyleRefinement::default().text_color(ink).text_size(gpui_kit::px(14. * em * size));
            theme::letters_of(s, &head)
        });
    gpui_kit::base::TextViewDefaults::global(cx).with_style(style).install(cx);
}

/// Tables in a theme: a breath of the text color, on any background. mu's own look keeps its panel.
pub fn table_wash() -> Option<gpui_kit::Fill> {
    use crate::ui::theme;
    theme::active().then(|| Rgba { a: 0.045, ..theme::style_now(theme::tokens::Area::AgentMessage).palette.ink_1 }.into())
}

/// The theme says something about headings.
pub fn headings_styled() -> bool {
    use crate::ui::theme::{self, tokens::Area};
    theme::active() && theme::document().tokens.keys().any(|t| t.0 == Area::Headings)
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

/// Whether white text reads better on `bg` than black.
pub fn wants_light_text(bg: Rgba) -> bool {
    wcag_contrast(rgb(0xffffff), bg) > wcag_contrast(rgb(0x000000), bg)
}

pub(crate) fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    blend_over(Rgba { a: t, ..b }, a)
}

/// `c`, made darker or lighter toward `far` (black or white), in its own hue, only as much as `need` asks for on all of `backs`.
pub(crate) fn readable(c: Rgba, far: Rgba, backs: &[Rgba], need: f32) -> Rgba {
    let fits = |c: &Rgba| backs.iter().all(|&b| wcag_contrast(*c, b) >= need);
    if fits(&c) {
        return c;
    }
    let (from, to) = (oklab(c)[0], oklab(far)[0]);
    (1..40).map(|t| at_lightness(c, from + (to - from) * t as f32 / 40.)).find(fits).unwrap_or(far)
}

/// Lightness (0 to 1) and the two hue axes of OKLab, where equal steps look equal.
pub(crate) fn oklab(c: Rgba) -> [f32; 3] {
    let [r, g, b] = [c.r, c.g, c.b].map(srgb_to_linear);
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_84 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// The closest color a screen can show, with less color rather than another hue.
pub(crate) fn from_oklab([l, a, b]: [f32; 3]) -> Rgba {
    let l = l.clamp(0., 1.);
    let linear = |k: f32| {
        let (a, b) = (a * k, b * k);
        let [x, y, z] = [
            l + 0.396_337_78 * a + 0.215_803_76 * b,
            l - 0.105_561_346 * a - 0.063_854_17 * b,
            l - 0.089_484_18 * a - 1.291_485_5 * b,
        ]
        .map(|v| v * v * v);
        [
            4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
            -1.268_438 * x + 2.609_757_4 * y - 0.341_319_38 * z,
            -0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z,
        ]
    };
    let k = (0..=20).map(|t| 1. - t as f32 / 20.).find(|&k| linear(k).iter().all(|v| (-0.0005..=1.0005).contains(v))).unwrap_or(0.);
    let [r, g, b] = linear(k).map(|v| {
        let v = v.clamp(0., 1.);
        let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 };
        (s * 255.).round() / 255.
    });
    Rgba { r, g, b, a: 1. }
}

/// How strong a shadow may be here: black on a colored background soon looks like dirt.
pub fn shadow_strength(p: &OledPalette) -> f32 {
    if p.is_light { 1. } else { (1. - 2.5 * (oklab(p.bg_0)[0] - 0.2).max(0.)).max(0.3) }
}

pub(crate) fn at_lightness(c: Rgba, l: f32) -> Rgba {
    let [_, a, b] = oklab(c);
    from_oklab([l, a, b])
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
pub(crate) fn best_contrast_ink(bg: Rgba) -> Rgba {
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

pub(crate) fn compute_accent_label_ink(p: &OledPalette) -> Rgba {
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
    fn everything_is_readable_on_any_background_color() {
        let steps = [0u32, 36, 73, 109, 119, 146, 182, 219, 255];
        let mut colors: Vec<u32> = Vec::new();
        for r in steps {
            for g in steps {
                colors.extend(steps.map(|b| r << 16 | g << 8 | b));
            }
        }
        for color in colors {
            for accent in ["#F75275", "#3B82F6", "#F3F2EE", "#000000"] {
                let mut app = AppearanceSettings { accent_hex: accent.into(), ..AppearanceSettings::default() };
                app.set_surface(Surface::Custom(color));
                let p = OledPalette::from_appearance(&app);
                let what = |name: &str| format!("{name} on #{color:06X} with {accent}");
                assert_eq!((p.bg_0, p.panel_bg, p.is_light), (rgb(color), rgb(color), app.surface().is_light()));
                let plain = [p.bg_0, p.bg_1, p.bg_2, p.bg_3, p.hover];
                for (name, ink) in [
                    ("ink_1", p.ink_1),
                    ("ink_2", p.ink_2),
                    ("ink_3", p.ink_3),
                    ("role_lead", p.role_lead),
                    ("role_worker", p.role_worker),
                    ("signal_soft_fg", p.signal_soft_fg),
                    ("warn_fg", p.warn_fg),
                    ("diff_add_fg", p.diff_add_fg),
                    ("diff_del_fg", p.diff_del_fg),
                    ("syn_keyword", p.syn_keyword),
                    ("syn_type", p.syn_type),
                    ("syn_string", p.syn_string),
                    ("syn_number", p.syn_number),
                    ("syn_comment", p.syn_comment),
                    ("syn_macro", p.syn_macro),
                ] {
                    let on = &plain[..if name == "signal_soft_fg" { 3 } else { 5 }];
                    assert!(on.iter().all(|&b| wcag_contrast(ink, b) >= 4.5), "{}", what(name));
                }
                for (name, ink, tint) in [
                    ("accent label", p.signal_soft_fg, p.signal_soft),
                    ("warning", p.warn_fg, p.warn_bg),
                    ("added", p.diff_add_fg, p.diff_add_bg),
                    ("removed", p.diff_del_fg, p.diff_del_bg),
                ] {
                    assert!([p.bg_0, p.bg_1, p.bg_2].iter().all(|&b| wcag_contrast(ink, blend_over(tint, b)) >= 4.5), "{}", what(name));
                }
                assert!(wcag_contrast(p.signal_fg, p.signal) >= 4.5, "{}", what("button text"));
                assert!(plain[..4].iter().all(|&b| wcag_contrast(p.signal, b) >= 4.5) && wcag_contrast(p.logo_eye_color(), p.bg_0) >= 3.0, "{}", what("accent"));
                for provider in [Provider::Anthropic, Provider::Google, Provider::OpenAI, Provider::XAi] {
                    assert!(wcag_contrast(p.provider_color(provider), p.bg_0) >= 3.0, "{}", what("provider"));
                }
                assert!(p.bg_1 != p.bg_0 && p.bg_2 != p.bg_1 && p.bg_3 != p.bg_2 && p.line != p.bg_0, "{}", what("steps"));
            }
        }
    }

    #[test]
    fn a_ready_made_theme_stays_as_it_is_and_keeps_the_own_color_for_later() {
        for theme in SurfaceTheme::all() {
            let mut app = AppearanceSettings::default();
            app.set_surface(Surface::Custom(0x336699));
            app.set_surface(theme);
            let plain = OledPalette::from_appearance(&AppearanceSettings { theme, ..AppearanceSettings::default() });
            assert_eq!(format!("{:?}", OledPalette::from_appearance(&app)), format!("{plain:?}"));
            assert_eq!((app.surface(), app.own_color()), (Surface::Theme(theme), Some(0x336699)));
        }
        // A color that can't be read falls back to the theme.
        let app = AppearanceSettings { surface_hex: Some("#12".into()), custom_surface: true, ..AppearanceSettings::default() };
        assert_eq!(app.surface(), SurfaceTheme::AmoledPureBlack);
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
