//! What a theme is on disk: the foundation (what mu 0.5 had), the inputs of a generated palette,
//! only the values somebody set, and backgrounds. Nothing computed is ever saved.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::tokens::{Area, Color, Token, Value};
use crate::config::{AnimationFeel, AppearanceSettings, CornerStyle, FontScale, SurfaceTheme, UiDensity};

pub const SCHEMA: u32 = 1;

/// The appearance settings a theme carries. Refresh rate and provider logos stay the user's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Foundation {
    pub theme: SurfaceTheme,
    pub surface_hex: Option<String>,
    pub custom_surface: bool,
    pub accent_hex: String,
    pub panel_bg_hex: Option<String>,
    pub font_scale: FontScale,
    pub density: UiDensity,
    pub corner_style: CornerStyle,
    pub animation_feel: AnimationFeel,
    pub code_font: String,
}

impl Default for Foundation {
    fn default() -> Self {
        Self::of(&AppearanceSettings::default())
    }
}

impl Foundation {
    pub fn of(a: &AppearanceSettings) -> Self {
        Self {
            theme: a.theme,
            surface_hex: a.surface_hex.clone(),
            custom_surface: a.custom_surface,
            accent_hex: a.accent_hex.clone(),
            panel_bg_hex: a.panel_bg_hex.clone(),
            font_scale: a.font_scale,
            density: a.density,
            corner_style: a.corner_style,
            animation_feel: a.animation_feel,
            code_font: a.code_font.clone(),
        }
    }

    pub fn apply_to(&self, a: &mut AppearanceSettings) {
        let f = self.clone();
        (a.theme, a.surface_hex, a.custom_surface) = (f.theme, f.surface_hex, f.custom_surface);
        (a.accent_hex, a.panel_bg_hex) = (f.accent_hex, f.panel_bg_hex);
        (a.font_scale, a.density, a.corner_style, a.animation_feel) = (f.font_scale, f.density, f.corner_style, f.animation_feel);
        a.code_font = f.code_font;
    }

    /// Colors that are no colors and fonts that are paths are put back to the default.
    fn checked(mut self) -> Self {
        let hex = |h: &str| crate::ui::palette::parse_strict_hex_u32(h).is_some();
        let plain = Self::default();
        self.surface_hex = self.surface_hex.filter(|h| hex(h));
        self.panel_bg_hex = self.panel_bg_hex.filter(|h| hex(h));
        if !hex(&self.accent_hex) {
            self.accent_hex = plain.accent_hex;
        }
        if Value::Text(self.code_font.clone()).checked(super::tokens::Kind::Font).is_none() {
            self.code_font = plain.code_font;
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Variant {
    #[default]
    Faithful,
    Muted,
    Vibrant,
    Dark,
    Light,
    HighContrast,
}

impl Variant {
    pub const ALL: [Self; 6] = [Self::Faithful, Self::Muted, Self::Vibrant, Self::Dark, Self::Light, Self::HighContrast];
    pub fn label(self) -> &'static str {
        match self {
            Self::Faithful => "Faithful",
            Self::Muted => "Muted",
            Self::Vibrant => "Vibrant",
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::HighContrast => "High contrast",
        }
    }
}

/// The five colors of Quick Style, before a variant changes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generated {
    pub background: Color,
    pub surface: Color,
    pub text: Color,
    pub accent: Color,
    pub accent_2: Color,
    #[serde(default)]
    pub variant: Variant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    App,
    Chat,
    Sidebar,
    NewSession,
}

impl Place {
    /// The part of the window whose colors the background goes with.
    pub fn area(self) -> Area {
        match self {
            Self::App => Area::App,
            Self::Chat => Area::Chat,
            Self::Sidebar => Area::Sidebar,
            Self::NewSession => Area::NewSession,
        }
    }

    pub const ALL: [Self; 4] = [Self::App, Self::Chat, Self::Sidebar, Self::NewSession];
    pub fn label(self) -> &'static str {
        match self {
            Self::App => "Everywhere",
            Self::Chat => "Conversation",
            Self::Sidebar => "Sidebar",
            Self::NewSession => "New session",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Paint {
    #[default]
    Solid,
    Linear,
    Radial,
    Grid,
    Dots,
    Noise,
    Picture,
}

impl Paint {
    pub const ALL: [Self; 7] = [Self::Solid, Self::Linear, Self::Radial, Self::Grid, Self::Dots, Self::Noise, Self::Picture];
    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Color",
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Grid => "Grid",
            Self::Dots => "Dots",
            Self::Noise => "Noise",
            Self::Picture => "Picture",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    #[default]
    Cover,
    Contain,
    Stretch,
    Tile,
    Original,
}

impl Fit {
    pub const ALL: [Self; 5] = [Self::Cover, Self::Contain, Self::Stretch, Self::Tile, Self::Original];
    pub fn label(self) -> &'static str {
        match self {
            Self::Cover => "Cover",
            Self::Contain => "Contain",
            Self::Stretch => "Stretch",
            Self::Tile => "Tile",
            Self::Original => "Original",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    /// 0 to 1 along the gradient.
    pub at: f32,
    pub color: Color,
}

pub const MIN_STOPS: usize = 2;
pub const MAX_STOPS: usize = 8;

/// One background. Percentages are 0 to 100, except where noted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Backdrop {
    pub paint: Paint,
    pub color: Color,
    /// Lines, dots and grains.
    pub ink: Color,
    pub stops: Vec<Stop>,
    pub angle: f32,
    pub center_x: f32,
    pub center_y: f32,
    pub reach: f32,
    /// Distance between lines or dots, px.
    pub size: f32,
    /// Width of a line or a dot, px.
    pub thickness: f32,
    /// Name in the asset store (`<hash>.<ext>`), never a path.
    pub picture: Option<String>,
    pub fit: Fit,
    pub focus_x: f32,
    pub focus_y: f32,
    /// 100 to 300.
    pub zoom: f32,
    pub opacity: f32,
    /// 0 to 64 px.
    pub blur: f32,
    /// -100 to 100.
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub tint: Color,
    pub tint_strength: f32,
    pub vignette: f32,
    pub grain: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    /// Layer of the background color between the picture and the text.
    pub scrim: f32,
}

impl Default for Backdrop {
    fn default() -> Self {
        Self {
            paint: Paint::Solid,
            color: Color::rgb(0x101216),
            ink: Color(0xffffff18),
            stops: vec![Stop { at: 0., color: Color::rgb(0x1b2a4a) }, Stop { at: 1., color: Color::rgb(0x0b0d14) }],
            angle: 160.,
            center_x: 50.,
            center_y: 30.,
            reach: 80.,
            size: 28.,
            thickness: 1.,
            picture: None,
            fit: Fit::Cover,
            focus_x: 50.,
            focus_y: 50.,
            zoom: 100.,
            opacity: 100.,
            blur: 0.,
            brightness: 0.,
            contrast: 0.,
            saturation: 0.,
            tint: Color::rgb(0x000000),
            tint_strength: 0.,
            vignette: 0.,
            grain: 0.,
            flip_x: false,
            flip_y: false,
            scrim: 0.,
        }
    }
}

impl Backdrop {
    pub fn checked(mut self) -> Self {
        let plain = Self::default();
        for (v, low, high, or) in [
            (&mut self.angle, 0., 360., plain.angle),
            (&mut self.center_x, 0., 100., plain.center_x),
            (&mut self.center_y, 0., 100., plain.center_y),
            (&mut self.reach, 5., 200., plain.reach),
            (&mut self.size, 6., 200., plain.size),
            (&mut self.thickness, 0.5, 20., plain.thickness),
            (&mut self.focus_x, 0., 100., plain.focus_x),
            (&mut self.focus_y, 0., 100., plain.focus_y),
            (&mut self.zoom, 100., 300., plain.zoom),
            (&mut self.opacity, 0., 100., plain.opacity),
            (&mut self.blur, 0., 64., plain.blur),
            (&mut self.brightness, -100., 100., 0.),
            (&mut self.contrast, -100., 100., 0.),
            (&mut self.saturation, -100., 100., 0.),
            (&mut self.tint_strength, 0., 100., 0.),
            (&mut self.vignette, 0., 100., 0.),
            (&mut self.grain, 0., 100., 0.),
            (&mut self.scrim, 0., 100., 0.),
        ] {
            *v = if v.is_finite() { v.clamp(low, high) } else { or };
        }
        self.stops.retain(|s| s.at.is_finite());
        self.stops.truncate(MAX_STOPS);
        self.stops.iter_mut().for_each(|s| s.at = s.at.clamp(0., 1.));
        if self.stops.len() < MIN_STOPS {
            self.stops = plain.stops;
        }
        self.picture = self.picture.filter(|name| super::assets::is_name(name));
        self
    }

    /// The stops in order.
    pub fn ordered(&self) -> Vec<Stop> {
        let mut stops = self.stops.clone();
        stops.sort_by(|a, b| a.at.total_cmp(&b.at));
        stops
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ThemeDocument {
    pub name: String,
    pub author: String,
    pub license: String,
    pub foundation: Foundation,
    pub generated: Option<Generated>,
    pub tokens: BTreeMap<Token, Value>,
    /// Values generating and contrast fixes leave alone.
    pub locked: BTreeSet<Token>,
    pub backgrounds: BTreeMap<Place, Backdrop>,
}

/// The same with plain keys, so that one unknown value is dropped instead of refusing the file.
#[derive(Serialize, Deserialize)]
struct Raw {
    schema: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    license: String,
    #[serde(default)]
    foundation: Foundation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generated: Option<Generated>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tokens: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    locked: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    backgrounds: BTreeMap<Place, Backdrop>,
}

impl ThemeDocument {
    pub fn of(a: &AppearanceSettings) -> Self {
        Self { foundation: Foundation::of(a), ..Self::default() }
    }

    /// Nothing beyond what mu 0.5 had.
    pub fn is_plain(&self) -> bool {
        self.generated.is_none() && self.tokens.is_empty() && self.backgrounds.is_empty()
    }

    pub fn to_json(&self) -> String {
        let raw = Raw {
            schema: SCHEMA,
            name: self.name.clone(),
            author: self.author.clone(),
            license: self.license.clone(),
            foundation: self.foundation.clone(),
            generated: self.generated,
            tokens: self.tokens.iter().filter_map(|(k, v)| Some((k.to_string(), serde_json::to_value(v).ok()?))).collect(),
            locked: self.locked.iter().map(Token::to_string).collect(),
            backgrounds: self.backgrounds.clone(),
        };
        serde_json::to_string_pretty(&raw).unwrap_or_default()
    }

    /// Reads a theme and says what it left out. Only declared, checked values get through.
    pub fn read(json: &str) -> Result<(Self, Vec<String>), String> {
        #[derive(Deserialize)]
        struct Version {
            schema: u32,
        }
        let version: Version = serde_json::from_str(json).map_err(|_| "This is not a mu theme.".to_string())?;
        if version.schema == 0 || version.schema > SCHEMA {
            return Err(format!("This theme needs a newer mu (theme format {}).", version.schema));
        }
        let raw: Raw = serde_json::from_str(json).map_err(|e| format!("The theme file is damaged: {e}"))?;
        let mut left_out = Vec::new();
        let mut tokens = BTreeMap::new();
        for (key, value) in raw.tokens {
            let good = Token::parse(&key).and_then(|t| {
                let v = serde_json::from_value::<Value>(value).ok()?.checked(t.kind()?)?;
                Some((t, v))
            });
            match good {
                Some((t, v)) => drop(tokens.insert(t, v)),
                None => left_out.push(key.chars().take(60).collect()),
            }
        }
        let doc = Self {
            name: short(&raw.name, 60),
            author: short(&raw.author, 60),
            license: short(&raw.license, 200),
            foundation: raw.foundation.checked(),
            generated: raw.generated,
            tokens,
            locked: raw.locked.iter().filter_map(|k| Token::parse(k)).collect(),
            backgrounds: raw.backgrounds.into_iter().map(|(k, b)| (k, b.checked())).collect(),
        };
        Ok((doc, left_out))
    }

    /// Every picture the theme needs.
    pub fn pictures(&self) -> BTreeSet<String> {
        self.backgrounds.values().filter(|b| b.paint == Paint::Picture).filter_map(|b| b.picture.clone()).collect()
    }
}

fn short(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::super::tokens::{Area, Role};
    use super::*;

    #[test]
    fn a_theme_survives_being_saved_and_read() {
        let mut doc = ThemeDocument { name: "Mine".into(), ..ThemeDocument::of(&AppearanceSettings::default()) };
        doc.tokens.insert(Token(Area::Composer, Role::Background), Value::Color(Color(0x11223380)));
        doc.tokens.insert(Token(Area::Chat, Role::Style), Value::Text("bubbles".into()));
        doc.locked.insert(Token(Area::App, Role::Accent));
        doc.backgrounds.insert(Place::App, Backdrop { paint: Paint::Linear, ..Backdrop::default() });
        let (back, left_out) = ThemeDocument::read(&doc.to_json()).unwrap();
        assert_eq!((back, left_out), (doc, vec![]));
    }

    #[test]
    fn what_is_not_allowed_is_dropped_or_refused() {
        let json = r##"{"schema":1,"tokens":{"app.text":"#FFFFFF","app.script":"alert(1)","chat.style":"evil","sidebar.radius":999},
            "foundation":{"accent_hex":"url(x)","code_font":"C:/x.ttf"},"backgrounds":{"app":{"paint":"picture","picture":"../../secret.png","zoom":9000}}}"##;
        let (doc, left_out) = ThemeDocument::read(json).unwrap();
        assert_eq!(left_out, ["app.script", "chat.style"]);
        assert_eq!(doc.tokens[&Token(Area::Sidebar, Role::Radius)], Value::Number(32.));
        assert_eq!(doc.foundation, Foundation::default());
        assert_eq!((doc.backgrounds[&Place::App].picture.as_deref(), doc.backgrounds[&Place::App].zoom), (None, 300.));
        assert!(ThemeDocument::read(r#"{"schema":2}"#).unwrap_err().contains("newer"));
        assert!(ThemeDocument::read("{").is_err());
    }

    #[test]
    fn taking_the_old_settings_over_twice_changes_nothing() {
        use crate::config::Surface;
        for theme in SurfaceTheme::all() {
            for custom in [None, Some(0x224466)] {
                let mut a = AppearanceSettings { theme, density: UiDensity::Relaxed, corner_style: CornerStyle::Soft, high_refresh_120hz: false, ..Default::default() };
                if let Some(c) = custom {
                    a.set_surface(Surface::Custom(c));
                }
                let once = ThemeDocument::of(&a);
                let mut b = a.clone();
                once.foundation.apply_to(&mut b);
                assert_eq!(ThemeDocument::of(&b), once);
                assert_eq!(toml::to_string(&a).unwrap(), toml::to_string(&b).unwrap());
                assert!(once.is_plain());
            }
        }
    }
}
