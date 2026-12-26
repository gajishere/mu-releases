//! Turns a theme into what gets drawn. From weakest to strongest: foundation, generated palette,
//! saved values (of the theme that is on: the draft in the Studio, the project's, or the user's),
//! and last the readable-text rule, which no theme can switch off by itself.

use std::collections::{BTreeMap, HashMap};

use gpui_kit::{Rgba, linear_color_stop, linear_gradient, rgb};

use super::document::{Generated, Paint, Place, ThemeDocument, Variant};
use super::tokens::{Area, Color, Role, Token, Value};
use crate::config::{AnimationFeel, AppearanceSettings, CornerStyle, Surface, UiDensity};
use crate::ui::palette::{
    OledPalette, at_lightness, best_contrast_ink, blend_over, compute_accent_label_ink, from_oklab, mix, oklab, readable, resolve_panel_bg, wants_light_text,
    wcag_contrast,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Material {
    #[default]
    Solid,
    Transparent,
    Tinted,
    Frosted,
    Acrylic,
    Invisible,
}

impl Material {
    fn of(key: &str) -> Self {
        match key {
            "transparent" => Self::Transparent,
            "tinted" => Self::Tinted,
            "frosted" => Self::Frosted,
            "acrylic" => Self::Acrylic,
            "invisible" => Self::Invisible,
            _ => Self::Solid,
        }
    }

    /// Opacity while none is set.
    fn opacity(self) -> f32 {
        match self {
            Self::Solid => 1.,
            Self::Transparent => 0.55,
            Self::Tinted => 0.72,
            Self::Frosted => 0.5,
            Self::Acrylic => 0.62,
            Self::Invisible => 0.,
        }
    }
}

/// How much of the materials is drawn. The theme keeps what was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    #[default]
    Full,
    Balanced,
    Efficient,
    Off,
}

impl Quality {
    pub const ALL: [Self; 4] = [Self::Full, Self::Balanced, Self::Efficient, Self::Off];
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Balanced => "Balanced",
            Self::Efficient => "Efficient",
            Self::Off => "Off",
        }
    }
}

/// The box of one area, only where the theme says something.
#[derive(Debug, Clone, Default)]
pub struct Skin {
    pub fill: Option<gpui_kit::Background>,
    /// Drawn from the blurred background behind the fill.
    pub frosted: bool,
    pub grain: bool,
    pub border: Option<Rgba>,
    pub border_width: Option<f32>,
    pub radius: Option<f32>,
    pub shadow: Option<f32>,
    pub pad_x: Option<f32>,
    pub pad_y: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct AreaStyle {
    pub palette: OledPalette,
    pub skin: Skin,
    /// The nearest value of every inherited role, and the area's own boxes.
    pub values: HashMap<Role, Value>,
    /// Text the readable rule had to move.
    pub moved: Vec<Role>,
}

impl AreaStyle {
    pub fn number(&self, role: Role) -> Option<f32> {
        self.values.get(&role)?.number()
    }
    pub fn text(&self, role: Role) -> Option<&str> {
        self.values.get(&role)?.text()
    }
    pub fn flag(&self, role: Role) -> Option<bool> {
        self.values.get(&role)?.flag()
    }
}

/// Darkest and lightest color of a drawn background, once it is known.
pub type Spots = BTreeMap<Place, (Rgba, Rgba)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rules {
    /// Text that would be hard to read is moved until it can be read.
    pub readable: bool,
    pub quality: Quality,
}

/// Everything needed to draw, for one state of theme, settings and rules.
pub struct Resolved {
    pub areas: Vec<AreaStyle>,
    pub corners: f32,
    /// A background picture covers the window.
    pub glass: bool,
}

impl Resolved {
    pub fn area(&self, area: Area) -> &AreaStyle {
        &self.areas[area as usize]
    }

    pub fn new(doc: &ThemeDocument, look: &AppearanceSettings, rules: Rules, spots: &Spots) -> Self {
        let mut values: BTreeMap<Token, Value> = doc.generated.map(|g| generate(&g)).unwrap_or_default();
        values.extend(doc.tokens.iter().map(|(k, v)| (*k, v.clone())));
        let base = OledPalette::from_appearance(look);
        let whole = shows(doc, Place::App);
        let areas = Area::ALL.iter().map(|&a| area_style(a, &values, doc, look, base, rules, spots)).collect();
        let balanced = CornerStyle::Balanced.radius_px();
        let corners = values
            .get(&Token(Area::App, Role::Radius))
            .and_then(Value::number)
            .unwrap_or(look.corner_style.radius_px())
            / balanced;
        Self { areas, corners, glass: whole }
    }
}

/// A place whose background is more than the theme's own color.
pub fn shows(doc: &ThemeDocument, place: Place) -> bool {
    doc.backgrounds.contains_key(&place)
}

/// Which background is behind an area: its own, or the one of the whole window.
pub fn place_of(doc: &ThemeDocument, area: Area) -> Option<Place> {
    let own = match area {
        Area::Sidebar => Some(Place::Sidebar),
        Area::NewSession => Some(Place::NewSession),
        Area::App | Area::TopBar | Area::Inspector | Area::Menus | Area::Dialogs | Area::Notices | Area::Buttons | Area::Scrollbars => None,
        // Below the conversation, not on it: they stand on whatever the whole window has.
        Area::Composer | Area::Questions | Area::Workers => None,
        _ => Some(Place::Chat),
    };
    own.filter(|p| shows(doc, *p)).or(shows(doc, Place::App).then_some(Place::App))
}

/// The text colors of a palette for another background, keeping the accent.
fn onto(p: &OledPalette, bg: Rgba, look: &AppearanceSettings) -> OledPalette {
    let light = !wants_light_text(bg);
    let mut start = *p;
    if light != p.is_light {
        let mut other = look.clone();
        other.set_surface(Surface::Theme(if light { crate::config::SurfaceTheme::PaperLight } else { crate::config::SurfaceTheme::ObsidianCharcoal }));
        other.panel_bg_hex = None;
        start = OledPalette::from_appearance(&other);
        start.signal_soft.a = if light { 0.11 } else { 0.14 };
    }
    let mut moved = start.moved_onto(bg);
    moved.signal_soft_fg = compute_accent_label_ink(&moved);
    moved.follow();
    moved
}

const FAR: fn(bool) -> Rgba = |light| rgb(if light { 0x000000 } else { 0xffffff });

fn area_style(
    area: Area,
    values: &BTreeMap<Token, Value>,
    doc: &ThemeDocument,
    look: &AppearanceSettings,
    base: OledPalette,
    rules: Rules,
    spots: &Spots,
) -> AreaStyle {
    // The nearest value of each role on the way up.
    let mut near: HashMap<Role, Value> = HashMap::new();
    let mut from: HashMap<Role, Area> = HashMap::new();
    for &role in Role::ALL {
        let mut token = Some(Token(area, role));
        while let Some(t) = token {
            if let Some(v) = values.get(&t) {
                near.insert(role, v.clone());
                from.insert(role, t.0);
                break;
            }
            token = t.parent();
        }
    }
    let color = |role: Role| near.get(&role).and_then(Value::color);
    let own = |role: Role| values.get(&Token(area, role));
    let own_color = |role: Role| own(role).and_then(Value::color).map(Color::rgba);

    let mut p = base;
    let panel = matches!(area, Area::Sidebar | Area::Inspector);
    let bg = color(Role::Background).filter(|_| area != Area::Buttons);
    if let Some(bg) = bg {
        p = onto(&p, blend_over(bg.rgba(), p.bg_0), look);
        // A panel color of the settings still holds until the theme gives the panel its own.
        if from[&Role::Background] == Area::App {
            p.panel_bg = resolve_panel_bg(look.panel_bg_hex.as_deref(), &p);
        }
    } else if let Some(place) = place_of(doc, area).filter(|_| !matches!(area, Area::Menus | Area::Dialogs))
        && let Some((dark, light)) = spots.get(&place)
    {
        // No color was chosen for the background itself: text follows the picture.
        let middle = mix(*dark, *light, 0.5);
        if wants_light_text(middle) == p.is_light {
            p = onto(&p, middle, look);
        }
    }

    // ---- colors
    let mut set = |role: Role, target: &mut Rgba| {
        if let Some(c) = color(role) {
            *target = if c.alpha() < 1. { blend_over(c.rgba(), p.bg_0) } else { c.rgba() };
            true
        } else {
            false
        }
    };
    let mut q = p;
    if set(Role::Raised, &mut q.bg_1) {
        let [l1, l2, l3, lh] = [p.bg_1, p.bg_2, p.bg_3, p.hover].map(|c| oklab(c)[0]);
        let l = oklab(q.bg_1)[0];
        (q.bg_2, q.bg_3, q.hover) = (at_lightness(q.bg_1, l + l2 - l1), at_lightness(q.bg_1, l + l3 - l1), at_lightness(q.bg_1, l + lh - l1));
    }
    if set(Role::Text, &mut q.ink_1) {
        // Quieter text follows the chosen color as far as it followed the old one.
        q.ink_2 = mix(q.ink_1, p.bg_0, 0.26);
        q.ink_3 = mix(q.ink_1, p.bg_0, 0.44);
        (q.role_lead, q.role_worker) = (q.ink_1, mix(q.ink_1, p.bg_0, 0.18));
    }
    set(Role::TextSecondary, &mut q.ink_2);
    set(Role::TextMuted, &mut q.ink_3);
    if set(Role::Accent, &mut q.signal) {
        q.signal_fg = best_contrast_ink(q.signal);
        q.signal_soft = Rgba { a: p.signal_soft.a, ..q.signal };
        q.signal_soft_fg = q.signal;
        q.role_review = q.signal;
    }
    set(Role::AccentText, &mut q.signal_fg);
    if set(Role::Border, &mut q.line) {
        q.line_strong = mix(q.line, q.ink_1, 0.14);
    }
    set(Role::BorderStrong, &mut q.line_strong);
    set(Role::Hover, &mut q.hover);
    let status = |fg: &mut Rgba, bg: &mut Rgba, role: Role| {
        if let Some(c) = color(role) {
            *fg = Rgba { a: 1., ..c.rgba() };
            *bg = Rgba { a: 0.14, ..c.rgba() };
        }
    };
    status(&mut q.diff_add_fg, &mut q.diff_add_bg, Role::Success);
    status(&mut q.warn_fg, &mut q.warn_bg, Role::Warning);
    status(&mut q.diff_del_fg, &mut q.diff_del_bg, Role::Error);
    for (role, target) in [
        (Role::Lead, &mut q.role_lead),
        (Role::Worker, &mut q.role_worker),
        (Role::Reviewer, &mut q.role_review),
        (Role::Keyword, &mut q.syn_keyword),
        (Role::Type, &mut q.syn_type),
        (Role::Str, &mut q.syn_string),
        (Role::Number, &mut q.syn_number),
        (Role::Comment, &mut q.syn_comment),
        (Role::Macro, &mut q.syn_macro),
    ] {
        if let Some(c) = color(role) {
            *target = Rgba { a: 1., ..c.rgba() };
        }
    }

    // ---- the readable rule
    let place = place_of(doc, area);
    let material = own(Role::Material).and_then(Value::text).map(Material::of);
    let see_through = matches!(material, Some(m) if m != Material::Solid) || own(Role::Opacity).and_then(Value::number).is_some_and(|o| o < 100.);
    let bare = matches!(area, Area::Chat | Area::TopBar | Area::AgentMessage | Area::Thinking | Area::Headings) || (panel && !see_through && shows(doc, Place::Sidebar) && area == Area::Sidebar);
    let glass = place.is_some() && (see_through || bare);
    let mut moved = Vec::new();
    let mut backs = vec![q.bg_0, q.bg_1, q.bg_2];
    if glass && let Some((dark, light)) = place.and_then(|pl| spots.get(&pl)) {
        let o = if see_through { opacity_of(material.unwrap_or_default(), own(Role::Opacity), rules.quality) } else { 0. };
        backs.extend([*dark, *light].map(|c| blend_over(Rgba { a: o, ..q.bg_0 }, c)));
    }
    if rules.readable {
        let far = FAR(q.is_light);
        for (role, c, need) in [
            (Role::Text, &mut q.ink_1, 4.5),
            (Role::TextSecondary, &mut q.ink_2, 4.5),
            (Role::TextMuted, &mut q.ink_3, 4.5),
            (Role::Accent, &mut q.signal, 3.),
            (Role::Success, &mut q.diff_add_fg, 4.5),
            (Role::Warning, &mut q.warn_fg, 4.5),
            (Role::Error, &mut q.diff_del_fg, 4.5),
            (Role::Lead, &mut q.role_lead, 4.5),
            (Role::Worker, &mut q.role_worker, 4.5),
            (Role::Reviewer, &mut q.role_review, 3.),
            (Role::Keyword, &mut q.syn_keyword, 4.5),
            (Role::Type, &mut q.syn_type, 4.5),
            (Role::Str, &mut q.syn_string, 4.5),
            (Role::Number, &mut q.syn_number, 4.5),
            (Role::Comment, &mut q.syn_comment, 4.5),
            (Role::Macro, &mut q.syn_macro, 4.5),
        ] {
            let better = readable(*c, far, &backs, need);
            if better != *c {
                *c = better;
                moved.push(role);
            }
        }
        let fg = readable(q.signal_fg, best_contrast_ink(q.signal), &[q.signal], 4.5);
        if fg != q.signal_fg {
            q.signal_fg = fg;
            moved.push(Role::AccentText);
        }
        // Tinted label text stands on the accent's own tint.
        let tints: Vec<Rgba> = backs.iter().map(|&b| blend_over(q.signal_soft, b)).collect();
        q.signal_soft_fg = readable(q.signal, far, &tints, 4.5);
    }

    // ---- fills of controls
    q.follow();
    q.ui.base.a = 1.;
    let solid = |role: Role| color(role).map(Color::rgba);
    q.ui.pressed = solid(Role::Pressed);
    q.ui.selected = solid(Role::Selected);
    q.ui.focus = solid(Role::Focus).unwrap_or(q.signal);
    if rules.readable {
        let ring = readable(q.ui.focus, FAR(q.is_light), &backs, 3.);
        if ring != q.ui.focus {
            q.ui.focus = ring;
            moved.push(Role::Focus);
        }
    }
    q.ui.disabled = solid(Role::Disabled);
    q.ui.header = own_color(Role::Header);
    q.ui.active = own_color(Role::Active);
    q.ui.line_numbers = own_color(Role::LineNumbers);
    let button = |role: Role| values.get(&Token(Area::Buttons, role)).and_then(Value::color).map(Color::rgba);
    if let Some(fill) = button(Role::Background) {
        q.ui.accent_fg = best_contrast_ink(fill);
        q.ui.accent = fill.into();
    }
    if let Some(second) = button(Role::Background2) {
        let first = button(Role::Background).unwrap_or(q.signal);
        let angle = values.get(&Token(Area::Buttons, Role::Angle)).and_then(Value::number).unwrap_or(135.);
        q.ui.accent = linear_gradient(angle, linear_color_stop(first, 0.), linear_color_stop(second, 1.));
        let ink = best_contrast_ink(first);
        q.ui.accent_fg = readable(ink, FAR(!wants_light_text(mix(first, second, 0.5))), &[first, second], 4.5);
    }
    if button(Role::Background).is_some() || button(Role::Background2).is_some() {
        q.ui.main = Some(q.ui.accent);
    }
    if let Some(c) = button(Role::AccentText) {
        let first = button(Role::Background).unwrap_or(q.signal);
        let second = button(Role::Background2).unwrap_or(first);
        q.ui.accent_fg = if rules.readable { readable(c, best_contrast_ink(first), &[first, second], 4.5) } else { c };
    }
    q.ui.accent_hover = button(Role::Hover);
    q.ui.quiet = button(Role::Fill2);
    q.ui.outline = button(Role::Border);
    q.ui.quiet_fg = button(Role::FillText2).or_else(|| q.ui.quiet.filter(|c| c.a > 0.9 && wcag_contrast(q.ink_1, *c) < 4.5).map(best_contrast_ink));

    // ---- the box
    let mut skin = Skin {
        border: own_color(Role::Border).filter(|_| area != Area::Buttons),
        border_width: own(Role::BorderWidth).and_then(Value::number),
        radius: own(Role::Radius).and_then(Value::number).filter(|_| area != Area::App),
        shadow: own(Role::Shadow).and_then(Value::number),
        pad_x: own(Role::PadX).and_then(Value::number),
        pad_y: own(Role::PadY).and_then(Value::number),
        ..Skin::default()
    };
    let has_box = Token(area, Role::Material).kind().is_some();
    let second = own_color(Role::Background2);
    if has_box && (own(Role::Background).is_some() || second.is_some() || material.is_some() || own(Role::Opacity).is_some()) {
        let material = material.unwrap_or_default();
        let first = own_color(Role::Background).unwrap_or(if panel { p.panel_bg } else if matches!(area, Area::TopBar | Area::Terminal | Area::Review | Area::Dialogs | Area::NewSession) { q.bg_0 } else { q.bg_1 });
        let a = opacity_of(material, own(Role::Opacity), rules.quality);
        let color = |c: Rgba| {
            let c = if matches!(material, Material::Tinted | Material::Acrylic) { Rgba { a: c.a, ..mix(Rgba { a: 1., ..c }, q.signal, 0.12) } } else { c };
            Rgba { a: c.a * a, ..c }
        };
        skin.fill = Some(match second {
            Some(second) => {
                let angle = own(Role::Angle).and_then(Value::number).unwrap_or(180.);
                linear_gradient(angle, linear_color_stop(color(first), 0.), linear_color_stop(color(second), 1.))
            }
            None => color(first).into(),
        });
        let frost = matches!(material, Material::Frosted | Material::Acrylic) && matches!(rules.quality, Quality::Full | Quality::Balanced);
        skin.frosted = frost && place.is_some();
        skin.grain = frost && material == Material::Acrylic && rules.quality == Quality::Full;
        if material == Material::Invisible && rules.quality != Quality::Off {
            skin.border.get_or_insert(Rgba { a: 0., ..q.line });
            skin.shadow.get_or_insert(0.);
        }
        // Inner parts in the background's color must not cover it again.
        if a < 0.999 || second.is_some() {
            q.bg_0.a = 0.;
            let left = 0.35 + 0.65 * a * a;
            (q.bg_1.a, q.bg_2.a, q.bg_3.a) = (q.bg_1.a * left, q.bg_2.a * left, q.bg_3.a * left);
            q.hover.a *= 0.5 + 0.5 * a;
        }
    }
    if bare && place.is_some() {
        q.bg_0.a = 0.;
    }
    if panel {
        if skin.fill.is_some() || bg.is_some_and(|_| from[&Role::Background] == area) {
            q.panel_bg = q.bg_0;
        }
        if bare && place.is_some() {
            q.panel_bg.a = 0.;
        }
    }
    AreaStyle { palette: q, skin, values: near, moved }
}

fn opacity_of(material: Material, set: Option<&Value>, quality: Quality) -> f32 {
    let asked = set.and_then(Value::number).map_or(material.opacity(), |o| o / 100.);
    match (quality, material) {
        (Quality::Off, _) => 1.,
        (_, Material::Invisible) => 0.,
        // No blur behind it any more, so more of the color.
        (Quality::Efficient, Material::Frosted | Material::Acrylic) => asked.max(0.86),
        _ => asked,
    }
}

pub fn density_of(doc: &ThemeDocument, fallback: UiDensity) -> UiDensity {
    match doc.tokens.get(&Token(Area::App, Role::Density)).and_then(Value::text) {
        Some("ultra") => UiDensity::Ultra,
        Some("compact") => UiDensity::Compact,
        Some("default") => UiDensity::Default,
        Some("comfortable") => UiDensity::Relaxed,
        Some("spacious") => UiDensity::Spacious,
        _ => fallback,
    }
}

/// `(feel, duration, distance, easing)` of the motion a theme asks for.
pub fn motion_of(doc: &ThemeDocument, fallback: AnimationFeel) -> (AnimationFeel, f32, f32, &str) {
    let get = |r: Role| doc.tokens.get(&Token(Area::App, r));
    let (feel, speed, travel, easing) = match get(Role::Motion).and_then(Value::text) {
        Some("instant") => (AnimationFeel::Instant, 1., 1., "soft"),
        Some("snappy") => (AnimationFeel::Fluid, 0.5, 0.6, "crisp"),
        Some("balanced") => (AnimationFeel::Fluid, 0.75, 1., "soft"),
        Some("fluid") => (AnimationFeel::Fluid, 1., 1., "soft"),
        Some("expressive") => (AnimationFeel::Fluid, 1.35, 2., "gentle"),
        Some("custom") => {
            let n = |r, or: f32| get(r).and_then(Value::number).map_or(or, |v| v / 100.);
            (AnimationFeel::Fluid, n(Role::Speed, 1.), n(Role::Travel, 1.), get(Role::Easing).and_then(Value::text).unwrap_or("soft"))
        }
        _ => (fallback, 1., 1., "soft"),
    };
    (feel, speed, travel, easing)
}

/// The values five colors lead to. Every tone is made in OKLCH, where equal steps look equal.
pub fn generate(g: &Generated) -> BTreeMap<Token, Value> {
    let c = |c: Color| oklab(Rgba { a: 1., ..c.rgba() });
    let (mut bg, mut surface, mut text, mut accent, mut second) = (c(g.background), c(g.surface), c(g.text), c(g.accent), c(g.accent_2));
    let chroma = |v: &mut [f32; 3], k: f32| (v[1], v[2]) = (v[1] * k, v[2] * k);
    let all = |f: f32, list: [&mut [f32; 3]; 5]| list.into_iter().for_each(|v| (v[1], v[2]) = (v[1] * f, v[2] * f));
    let dark = bg[0] < 0.6;
    let flip = |bg: &mut [f32; 3], surface: &mut [f32; 3], text: &mut [f32; 3], light: bool| {
        (bg[0], surface[0], text[0]) = if light { (0.965, 0.935, 0.26) } else { (0.165, 0.215, 0.94) };
        for v in [bg, surface] {
            let k = (0.03 / v[1].hypot(v[2]).max(0.0001)).min(1.);
            (v[1], v[2]) = (v[1] * k, v[2] * k);
        }
        let k = (0.02 / text[1].hypot(text[2]).max(0.0001)).min(1.);
        (text[1], text[2]) = (text[1] * k, text[2] * k);
    };
    match g.variant {
        Variant::Faithful => {}
        Variant::Muted => all(0.45, [&mut bg, &mut surface, &mut text, &mut accent, &mut second]),
        Variant::Vibrant => {
            chroma(&mut accent, 1.45);
            chroma(&mut second, 1.45);
            chroma(&mut bg, 1.3);
            chroma(&mut surface, 1.3);
        }
        Variant::Dark if dark => {}
        Variant::Light if !dark => {}
        Variant::Dark => flip(&mut bg, &mut surface, &mut text, false),
        Variant::Light => flip(&mut bg, &mut surface, &mut text, true),
        Variant::HighContrast => {
            let light = !dark;
            (bg, surface, text) = if light { ([1., 0., 0.], [0.955, 0., 0.], [0., 0., 0.]) } else { ([0., 0., 0.], [0.15, 0., 0.], [1., 0., 0.]) };
        }
    }
    let [bg, surface, text, accent, second] = [bg, surface, text, accent, second].map(from_oklab);
    let far = FAR(!wants_light_text(bg));
    let backs = [bg, surface];
    let need = if g.variant == Variant::HighContrast { 7. } else { 4.5 };
    let text = readable(text, far, &backs, 7.);
    let accent = readable(accent, far, &backs, need);
    let second = readable(second, far, &backs, need);
    let line = mix(surface, text, if g.variant == Variant::HighContrast { 0.5 } else { 0.12 });
    let quiet = |t: f32| {
        let t = if g.variant == Variant::HighContrast { t * 0.4 } else { t };
        readable(mix(text, bg, t), far, &backs, 4.6)
    };
    [
        (Role::Background, bg),
        (Role::Raised, surface),
        (Role::Text, text),
        (Role::TextSecondary, quiet(0.24)),
        (Role::TextMuted, quiet(0.4)),
        (Role::Accent, accent),
        (Role::Border, line),
        (Role::Worker, second),
        (Role::Reviewer, second),
    ]
    .into_iter()
    .map(|(r, c)| (Token(Area::App, r), Value::Color(Color::of(c))))
    .chain([(Token(Area::Code, Role::Keyword), Value::Color(Color::of(second)))])
    .collect()
}

/// Five colors from a picture, on this computer: the calmest large tone as background, the
/// strongest as accents.
pub fn colors_of(img: &image::RgbaImage) -> Generated {
    let small = image::imageops::thumbnail(img, img.width().clamp(1, 96), img.height().clamp(1, 96));
    // Buckets of similar color: lightness in 8 steps, each hue axis in 14.
    let mut buckets: HashMap<(i32, i32, i32), ([f32; 3], f32)> = HashMap::new();
    let mut count = 0f32;
    for p in small.pixels().filter(|p| p.0[3] > 128) {
        let lab = oklab(rgb(u32::from_be_bytes([0, p.0[0], p.0[1], p.0[2]])));
        let key = ((lab[0] * 8.) as i32, (lab[1] * 28.).round() as i32, (lab[2] * 28.).round() as i32);
        let b = buckets.entry(key).or_default();
        (0..3).for_each(|i| b.0[i] += lab[i]);
        b.1 += 1.;
        count += 1.;
    }
    let mut tones: Vec<([f32; 3], f32)> = buckets.into_values().map(|(sum, n)| (sum.map(|v| v / n), n / f32::max(count, 1.))).collect();
    tones.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0[0].total_cmp(&b.0[0])));
    if tones.is_empty() {
        tones.push(([0.2, 0., 0.], 1.));
    }
    let mean: f32 = tones.iter().map(|(c, n)| c[0] * n).sum::<f32>() / tones.iter().map(|t| t.1).sum::<f32>();
    let dark = mean < 0.62;
    let main = tones[0].0;
    let toned = |c: [f32; 3], l: f32, most: f32| {
        let k = (most / c[1].hypot(c[2]).max(0.0001)).min(1.);
        from_oklab([l, c[1] * k, c[2] * k])
    };
    let mut vivid: Vec<([f32; 3], f32)> = tones.iter().map(|&(c, n)| (c, c[1].hypot(c[2]) * (0.25 + n.sqrt()))).collect();
    vivid.sort_by(|a, b| b.1.total_cmp(&a.1));
    let strong = |c: [f32; 3]| {
        let k = (0.13 / c[1].hypot(c[2]).max(0.02)).clamp(1., 2.);
        from_oklab([if dark { c[0].clamp(0.7, 0.85) } else { c[0].clamp(0.4, 0.55) }, c[1] * k, c[2] * k])
    };
    let first = vivid[0].0;
    // The second accent has another hue, or is the same one turned by a third.
    let hue = |c: [f32; 3]| c[2].atan2(c[1]);
    let apart = |a: f32, b: f32| {
        let d = (a - b).abs() % std::f32::consts::TAU;
        d.min(std::f32::consts::TAU - d)
    };
    let other = vivid
        .iter()
        .find(|(c, _)| c[1].hypot(c[2]) > 0.03 && apart(hue(*c), hue(first)) > 0.7)
        .map(|t| t.0)
        .unwrap_or_else(|| {
            let (h, r) = (hue(first) + 1.05, first[1].hypot(first[2]));
            [first[0], r * h.cos(), r * h.sin()]
        });
    let (l_bg, l_surface, l_text) = if dark { (0.17, 0.225, 0.95) } else { (0.965, 0.93, 0.25) };
    Generated {
        background: Color::of(toned(main, l_bg, 0.035)),
        surface: Color::of(toned(main, l_surface, 0.04)),
        text: Color::of(toned(main, l_text, 0.015)),
        accent: Color::of(strong(first)),
        accent_2: Color::of(strong(other)),
        variant: Variant::Faithful,
    }
}

/// A place where text and background are too close, for the Studio's list.
#[derive(Debug, Clone, PartialEq)]
pub struct Weak {
    pub token: Token,
    pub ratio: f32,
    pub need: f32,
    pub better: Color,
}

/// Every text color of the theme that can't be read well, with the nearest one that can.
pub fn weak_spots(doc: &ThemeDocument, look: &AppearanceSettings, spots: &Spots) -> Vec<Weak> {
    let loose = Resolved::new(doc, look, Rules { readable: false, quality: Quality::Full }, spots);
    let mut list: Vec<Weak> = Vec::new();
    for &area in Area::ALL {
        let style = loose.area(area);
        let p = &style.palette;
        let solid = |c: Rgba| Rgba { a: 1., ..c };
        let mut backs = vec![solid(p.bg_0), solid(p.bg_1)];
        if p.bg_0.a < 0.5 && let Some((d, l)) = place_of(doc, area).and_then(|pl| spots.get(&pl)) {
            backs.extend([*d, *l]);
        }
        for (role, c, need) in
            [(Role::Text, p.ink_1, 4.5), (Role::TextSecondary, p.ink_2, 4.5), (Role::TextMuted, p.ink_3, 4.5), (Role::Accent, p.signal, 3.), (Role::AccentText, p.signal_fg, 4.5)]
        {
            let token = Token(area, role);
            if token.kind().is_none() {
                continue;
            }
            let on = if role == Role::AccentText { vec![p.signal] } else { backs.clone() };
            let ratio = on.iter().map(|&b| wcag_contrast(c, b)).fold(f32::MAX, f32::min);
            if ratio + 0.01 < need {
                let better = readable(c, if role == Role::AccentText { best_contrast_ink(p.signal) } else { FAR(p.is_light) }, &on, need);
                // Told once, at the part the color comes from.
                let owner = std::iter::successors(Some(token), |t| t.parent()).find(|t| doc.tokens.contains_key(t)).unwrap_or(token);
                if !list.iter().any(|w| w.token == owner) {
                    list.push(Weak { token: owner, ratio, need, better: Color::of(better) });
                }
            }
        }
    }
    list
}

/// The layer of the background color a picture needs so that text on it can be read, 0 to 100.
pub fn scrim_for(base: Rgba, text: Rgba, (dark, light): (Rgba, Rgba)) -> f32 {
    (0..=20)
        .map(|i| i as f32 * 5.)
        .find(|a| [dark, light].iter().all(|&c| wcag_contrast(text, blend_over(Rgba { a: a / 100., ..base }, c)) >= 5.5))
        .unwrap_or(100.)
}

/// The calm layer a drawn background should have instead of its present one, if text needs more.
pub fn calm_for(base: Rgba, text: Rgba, spots: (Rgba, Rgba), now: f32) -> Option<f32> {
    let need = scrim_for(base, text, spots);
    let to = (100. * (1. - (1. - now / 100.) * (1. - need / 100.)) / 5.).ceil() * 5.;
    (need >= 10. && to > now).then_some(to)
}

/// Whether a backdrop is more than a flat color.
pub fn is_busy(b: &super::document::Backdrop) -> bool {
    b.paint != Paint::Solid || b.vignette > 0. || b.grain > 0.
}

#[cfg(test)]
mod tests {
    use super::super::document::Backdrop;
    use super::*;

    fn doc(tokens: &[(Area, Role, &str)]) -> ThemeDocument {
        let mut d = ThemeDocument::default();
        for (a, r, v) in tokens {
            let t = Token(*a, *r);
            let v = Color::parse(v).map(Value::Color).or_else(|| v.parse().ok().map(Value::Number)).unwrap_or(Value::Text((*v).into()));
            d.tokens.insert(t, v.checked(t.kind().unwrap()).unwrap());
        }
        d
    }

    fn resolved(d: &ThemeDocument) -> Resolved {
        let mut look = AppearanceSettings::default();
        d.foundation.apply_to(&mut look);
        Resolved::new(d, &look, Rules { readable: true, quality: Quality::Full }, &Spots::new())
    }

    fn same(a: &OledPalette, b: &OledPalette) -> bool {
        format!("{a:?}") == format!("{b:?}")
    }

    #[test]
    fn an_empty_theme_is_exactly_the_old_look() {
        for theme in crate::config::SurfaceTheme::all() {
            let look = AppearanceSettings { theme, ..Default::default() };
            let r = Resolved::new(&ThemeDocument::of(&look), &look, Rules::default(), &Spots::new());
            for &a in Area::ALL {
                assert!(same(&r.area(a).palette, &OledPalette::from_appearance(&look)), "{a:?}");
                assert!(r.area(a).skin.fill.is_none() && r.area(a).values.is_empty());
            }
            assert_eq!(r.corners, 1.);
        }
    }

    #[test]
    fn a_shared_value_reaches_every_part_but_the_one_with_its_own() {
        let mut d = doc(&[(Area::App, Role::Text, "#EEDDCC"), (Area::Composer, Role::Text, "#AABBFF")]);
        let r = resolved(&d);
        assert_eq!(Color::of(r.area(Area::Sidebar).palette.ink_1), Color::rgb(0xEEDDCC));
        assert_eq!(Color::of(r.area(Area::Tools).palette.ink_1), Color::rgb(0xEEDDCC));
        assert_eq!(Color::of(r.area(Area::Composer).palette.ink_1), Color::rgb(0xAABBFF));
        d.tokens.remove(&Token(Area::Composer, Role::Text));
        assert_eq!(Color::of(resolved(&d).area(Area::Composer).palette.ink_1), Color::rgb(0xEEDDCC));
    }

    #[test]
    fn text_can_be_read_whatever_somebody_picks() {
        for (bg, text) in [("#FFFFFF", "#FFFFF0"), ("#101010", "#000000"), ("#808080", "#7F7F7F"), ("#FFD400", "#FFFFFF")] {
            for area in [Area::App, Area::Composer, Area::UserMessage, Area::Sidebar, Area::Menus] {
                let d = doc(&[(area, Role::Background, bg), (area, Role::Text, text), (area, Role::Accent, bg)]);
                let r = resolved(&d);
                let p = r.area(area).palette;
                for c in [p.ink_1, p.ink_2, p.ink_3] {
                    assert!(wcag_contrast(c, p.ui.base) >= 4.5, "{area:?} {bg} {text}");
                }
                assert!(wcag_contrast(p.signal, p.ui.base) >= 3.);
                assert!(wcag_contrast(p.signal_fg, p.signal) >= 4.5);
                assert!(!r.area(area).moved.is_empty());
            }
        }
    }

    #[test]
    fn weak_text_is_found_once_and_the_fix_works() {
        let mut d = doc(&[(Area::App, Role::Background, "#202020"), (Area::App, Role::Text, "#303030")]);
        let look = AppearanceSettings::default();
        let weak = weak_spots(&d, &look, &Spots::new());
        let w = weak.iter().find(|w| w.token == Token(Area::App, Role::Text)).unwrap();
        assert!(w.ratio < 2.);
        d.tokens.insert(w.token, Value::Color(w.better));
        assert!(!weak_spots(&d, &look, &Spots::new()).iter().any(|w| w.token == Token(Area::App, Role::Text)));
        assert!(weak_spots(&ThemeDocument::default(), &look, &Spots::new()).is_empty());
    }

    #[test]
    fn quality_changes_what_is_drawn_and_nothing_else() {
        let mut d = doc(&[(Area::Composer, Role::Material, "frosted")]);
        d.backgrounds.insert(Place::App, Backdrop { paint: Paint::Linear, ..Default::default() });
        let look = AppearanceSettings::default();
        let at = |quality| Resolved::new(&d, &look, Rules { readable: true, quality }, &Spots::new());
        let alpha = |r: &Resolved| r.area(Area::Composer).palette.bg_0.a;
        assert!(at(Quality::Full).area(Area::Composer).skin.frosted && at(Quality::Balanced).area(Area::Composer).skin.frosted);
        assert!(!at(Quality::Efficient).area(Area::Composer).skin.frosted && alpha(&at(Quality::Efficient)) == 0.);
        assert!(alpha(&at(Quality::Off)) == 1.);
    }

    #[test]
    fn every_variant_of_every_palette_can_be_read() {
        for base in [0x0b1020u32, 0xfaf6ee, 0x553311, 0xffffff, 0x000000] {
            for variant in Variant::ALL {
                let g = Generated {
                    background: Color::rgb(base),
                    surface: Color::rgb(base ^ 0x101010),
                    text: Color::rgb(0x888888),
                    accent: Color::rgb(0x33aaff),
                    accent_2: Color::rgb(0xff8844),
                    variant,
                };
                let v = generate(&g);
                let c = |r| v[&Token(Area::App, r)].color().unwrap().rgba();
                for r in [Role::Text, Role::TextSecondary, Role::TextMuted, Role::Accent, Role::Worker] {
                    let ratio = wcag_contrast(c(r), c(Role::Background));
                    assert!(ratio >= 4.45, "{variant:?} {base:06x} {r:?} {ratio}");
                }
                if variant == Variant::Light || variant == Variant::Dark {
                    assert_eq!(wants_light_text(c(Role::Background)), variant == Variant::Dark, "{base:06x}");
                }
            }
        }
    }

    #[test]
    fn a_picture_gives_its_own_colors() {
        let img = image::RgbaImage::from_fn(60, 40, |x, _| if x < 48 { image::Rgba([14, 22, 48, 255]) } else { image::Rgba([240, 120, 30, 255]) });
        let g = colors_of(&img);
        let bg = oklab(g.background.rgba());
        assert!(bg[0] < 0.25 && bg[2] < 0., "a dark blue background: {bg:?}");
        let accent = oklab(g.accent.rgba());
        assert!(accent[1] > 0.03 && accent[2] > 0.03, "an orange accent: {accent:?}");
        assert_eq!(colors_of(&img), g, "the same every time");
    }

    #[test]
    fn a_bright_picture_gets_a_layer_under_the_text() {
        assert_eq!(scrim_for(rgb(0x101010), rgb(0xffffff), (rgb(0x000000), rgb(0x202020))), 0.);
        let a = scrim_for(rgb(0x101010), rgb(0xffffff), (rgb(0x000000), rgb(0xffffff)));
        assert_eq!(calm_for(rgb(0x101010), rgb(0xffffff), (rgb(0x000000), rgb(0x202020)), 40.), None);
        let calm = calm_for(rgb(0x101010), rgb(0xffffff), (rgb(0x808080), rgb(0xf0f0f0)), 40.).unwrap();
        assert!(calm > 40. && calm < 100., "{calm}");
        assert!(a > 40. && a < 90., "{a}");
    }
}
