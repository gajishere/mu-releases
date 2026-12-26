//! Every part of mu that can be styled, and what can be set on it. The Studio's rows, the inspector,
//! checking, export and AI styling all read this one list.

use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! names {
    ($(#[$m:meta])* $name:ident { $($var:ident = $key:literal, $label:literal;)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($var),* }
        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$var),*];
            pub fn key(self) -> &'static str { match self { $(Self::$var => $key),* } }
            pub fn label(self) -> &'static str { match self { $(Self::$var => $label),* } }
            pub fn from_key(key: &str) -> Option<Self> { match key { $($key => Some(Self::$var),)* _ => None } }
        }
    };
}

names! {
    /// A part of the window. `App` is the root everything else takes its values from.
    Area {
        App = "app", "Whole app";
        TopBar = "top_bar", "Title bar";
        Sidebar = "sidebar", "Sidebar";
        Inspector = "inspector", "Right panel";
        Chat = "chat", "Conversation";
        UserMessage = "user_message", "Your messages";
        AgentMessage = "agent_message", "Answers";
        Headings = "headings", "Headings";
        Thinking = "thinking", "Thinking";
        Tools = "tools", "Tool results";
        Workers = "workers", "Workers";
        Code = "code", "Code";
        Composer = "composer", "Chat box";
        Buttons = "buttons", "Buttons";
        Menus = "menus", "Menus";
        Dialogs = "dialogs", "Dialogs and settings";
        Questions = "questions", "Questions";
        Checklists = "checklists", "Checklists";
        Terminal = "terminal", "Terminal";
        Review = "review", "Changes";
        Map = "map", "Maps";
        NewSession = "new_session", "New session";
        Scrollbars = "scrollbars", "Scrollbars";
        Notices = "notices", "Notices";
    }
}

names! {
    Role {
        Material = "material", "Material";
        Background = "background", "Background";
        Background2 = "background_2", "Second color (gradient)";
        Angle = "gradient_angle", "Gradient direction";
        Opacity = "opacity", "Background opacity";
        Raised = "raised", "Raised surface";
        Header = "header", "Header fill";
        Text = "text", "Text";
        TextSecondary = "text_secondary", "Secondary text";
        TextMuted = "text_muted", "Quiet text";
        Accent = "accent", "Accent";
        AccentText = "accent_text", "Text on the accent";
        Border = "border", "Outline";
        BorderStrong = "border_strong", "Strong outline";
        Hover = "hover", "Pointer over";
        Pressed = "pressed", "Pressed";
        Selected = "selected", "Selected";
        Focus = "focus", "Focus ring";
        Disabled = "disabled", "Disabled";
        Success = "success", "Done";
        Warning = "warning", "Warning";
        Error = "error", "Error";
        Lead = "lead", "Lead agent";
        Worker = "worker", "Worker";
        Reviewer = "reviewer", "Reviewer";
        Keyword = "keyword", "Keywords";
        Type = "type", "Types";
        Str = "string", "Strings";
        Number = "number", "Numbers";
        Comment = "comment", "Comments";
        Macro = "macro", "Macros";
        LineNumbers = "line_numbers", "Line numbers";
        Active = "active", "Active title";
        Fill2 = "secondary_fill", "Quiet button";
        FillText2 = "secondary_text", "Text on a quiet button";
        Thumb = "thumb", "Handle";
        Track = "track", "Track";
        Radius = "radius", "Corners";
        BorderWidth = "border_width", "Outline width";
        Shadow = "shadow", "Shadow";
        PadX = "padding_x", "Side padding";
        PadY = "padding_y", "Top and bottom padding";
        Gap = "spacing", "Space between";
        Indent = "indent", "Indentation";
        RowHeight = "row_height", "Row height";
        Width = "width", "Width";
        Align = "align", "Position";
        Font = "font", "Font";
        TextSize = "text_size", "Text size";
        Weight = "weight", "Weight";
        LineHeight = "line_height", "Line height";
        Style = "style", "Style";
        Avatars = "avatars", "Show who is speaking";
        Marker = "marker", "Selection marker";
        Dividers = "dividers", "Dividers";
        ShowNumbers = "show_line_numbers", "Show line numbers";
        Mark = "mark", "Done mark";
        Edge = "edge", "Colored edge";
        Density = "density", "Density";
        Motion = "motion", "Motion";
        Speed = "motion_speed", "Duration";
        Travel = "motion_travel", "Distance";
        Easing = "motion_easing", "Easing";
    }
}

/// What a value may be. Nothing outside this can get into a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Color,
    Number { min: f32, max: f32, step: f32, unit: &'static str },
    Choice(&'static [(&'static str, &'static str)]),
    Flag,
    Font,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec {
    pub role: Role,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Token(pub Area, pub Role);

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.0.key(), self.1.key())
    }
}

impl Token {
    /// Only what `specs` lists exists.
    pub fn parse(key: &str) -> Option<Self> {
        let (area, role) = key.split_once('.')?;
        let token = Token(Area::from_key(area)?, Role::from_key(role)?);
        token.kind().map(|_| token)
    }

    pub fn kind(self) -> Option<Kind> {
        specs(self.0).find(|s| s.role == self.1).map(|s| s.kind)
    }

    /// The same value one level up, which this one shows while it is not set.
    pub fn parent(self) -> Option<Self> {
        // Code keeps a font of its own, whatever the text around it is set in.
        if matches!(self.0, Area::Code | Area::Terminal) && matches!(self.1, Role::Font | Role::Weight | Role::LineHeight) {
            return None;
        }
        let mut area = self.0;
        while let Some(up) = area.parent() {
            let token = Token(up, self.1);
            if token.kind().is_some() && inherits(self.1) {
                return Some(token);
            }
            area = up;
        }
        None
    }
}

/// Boxes, widths and paddings belong to one part; colors, letters and motion flow down.
fn inherits(role: Role) -> bool {
    use Role::*;
    !matches!(
        role,
        Material | Background2 | Angle | Opacity | BorderWidth | Shadow | PadX | PadY | Gap | Indent | RowHeight | Width | Align
            | Style | Header | Radius
    )
}

impl Area {
    pub fn parent(self) -> Option<Self> {
        use Area::*;
        Some(match self {
            App => return None,
            UserMessage | AgentMessage | Thinking | Tools | Workers | Composer | Questions | Checklists | Map => Chat,
            Code => AgentMessage,
            Headings => AgentMessage,
            _ => App,
        })
    }

    /// This part and everything it takes values from, the root first.
    pub fn chain(self) -> impl Iterator<Item = Self> {
        let mut list = vec![self];
        while let Some(up) = list.last().unwrap().parent() {
            list.push(up);
        }
        list.into_iter().rev()
    }

    /// Corner radius (px) of the part's own box in the Balanced style.
    pub fn base_radius(self) -> f32 {
        use Area::*;
        match self {
            Sidebar | Inspector => crate::ui::layout::PANE_RADIUS_PX,
            Dialogs | Composer | NewSession => 14.,
            UserMessage | AgentMessage | Tools | Workers | Questions | Checklists | Map | Menus => 10.,
            Code | Terminal | Review | Notices | Thinking => 8.,
            Buttons => 6.,
            _ => 7.,
        }
    }
}

const COLOR: Kind = Kind::Color;
const fn num(min: f32, max: f32, step: f32, unit: &'static str) -> Kind {
    Kind::Number { min, max, step, unit }
}

pub const MATERIALS: Kind = Kind::Choice(&[
    ("solid", "Solid"),
    ("transparent", "Transparent"),
    ("tinted", "Tinted"),
    ("frosted", "Frosted"),
    ("acrylic", "Acrylic"),
    ("invisible", "Invisible"),
]);

const fn s(role: Role, kind: Kind) -> Spec {
    Spec { role, kind }
}

/// A box with a background of its own.
const SURFACE: &[Spec] = &[
    s(Role::Material, MATERIALS),
    s(Role::Background, COLOR),
    s(Role::Background2, COLOR),
    s(Role::Angle, num(0., 360., 5., "°")),
    s(Role::Opacity, num(0., 100., 1., "%")),
    s(Role::Border, COLOR),
    s(Role::BorderWidth, num(0., 6., 0.5, "px")),
    s(Role::Radius, num(0., 32., 1., "px")),
    s(Role::Shadow, num(0., 100., 5., "%")),
];
const WORDS: &[Spec] = &[
    s(Role::Text, COLOR),
    s(Role::TextSecondary, COLOR),
    s(Role::TextMuted, COLOR),
    s(Role::Accent, COLOR),
    s(Role::TextSize, num(70., 180., 5., "%")),
];
const LETTERS: &[Spec] = &[
    s(Role::Font, Kind::Font),
    s(
        Role::Weight,
        Kind::Choice(&[("300", "Light"), ("400", "Regular"), ("500", "Medium"), ("600", "Semibold"), ("700", "Bold")]),
    ),
    s(Role::LineHeight, num(100., 220., 5., "%")),
];
const PADDING: &[Spec] = &[s(Role::PadX, num(0., 48., 1., "px")), s(Role::PadY, num(0., 48., 1., "px"))];
const STATES: &[Spec] = &[
    s(Role::Hover, COLOR),
    s(Role::Pressed, COLOR),
    s(Role::Selected, COLOR),
    s(Role::Focus, COLOR),
];

const APP: &[Spec] = &[
    s(Role::Background, COLOR),
    s(Role::Raised, COLOR),
    s(Role::Text, COLOR),
    s(Role::TextSecondary, COLOR),
    s(Role::TextMuted, COLOR),
    s(Role::Accent, COLOR),
    s(Role::AccentText, COLOR),
    s(Role::Border, COLOR),
    s(Role::BorderStrong, COLOR),
    s(Role::Hover, COLOR),
    s(Role::Pressed, COLOR),
    s(Role::Selected, COLOR),
    s(Role::Focus, COLOR),
    s(Role::Disabled, COLOR),
    s(Role::Success, COLOR),
    s(Role::Warning, COLOR),
    s(Role::Error, COLOR),
    s(Role::Lead, COLOR),
    s(Role::Worker, COLOR),
    s(Role::Reviewer, COLOR),
    s(Role::Font, Kind::Font),
    s(Role::TextSize, num(70., 180., 5., "%")),
    s(
        Role::Density,
        Kind::Choice(&[
            ("ultra", "Ultra compact"),
            ("compact", "Compact"),
            ("default", "Default"),
            ("comfortable", "Comfortable"),
            ("spacious", "Spacious"),
        ]),
    ),
    s(Role::Radius, num(0., 24., 1., "px")),
    s(
        Role::Motion,
        Kind::Choice(&[
            ("instant", "Instant"),
            ("snappy", "Snappy"),
            ("balanced", "Balanced"),
            ("fluid", "Fluid"),
            ("expressive", "Expressive"),
            ("custom", "Custom"),
        ]),
    ),
    s(Role::Speed, num(25., 250., 5., "%")),
    s(Role::Travel, num(0., 300., 10., "%")),
    s(
        Role::Easing,
        Kind::Choice(&[("soft", "Soft"), ("crisp", "Crisp"), ("even", "Even"), ("gentle", "Gentle")]),
    ),
];
const SIDEBAR: &[Spec] = &[
    s(Role::Active, COLOR),
    s(Role::RowHeight, num(50., 200., 5., "%")),
    s(Role::Marker, Kind::Choice(&[("bar", "Bar"), ("fill", "Fill only"), ("outline", "Outline"), ("dot", "Dot")])),
    s(Role::Dividers, Kind::Flag),
];
const CHAT: &[Spec] = &[
    s(
        Role::Style,
        Kind::Choice(&[
            ("classic", "Classic"),
            ("document", "Document"),
            ("bubbles", "Bubbles"),
            ("cards", "Cards"),
            ("minimal", "Minimal"),
            ("terminal", "Terminal"),
        ]),
    ),
    s(Role::Background, COLOR),
    s(Role::Width, num(480., 1400., 20., "px")),
    s(Role::Align, Kind::Choice(&[("left", "Left"), ("center", "Center"), ("right", "Right")])),
    s(Role::PadX, num(0., 96., 2., "px")),
    s(Role::Gap, num(4., 72., 2., "px")),
    s(Role::Avatars, Kind::Flag),
];
const TOP_BAR: &[Spec] = &[s(Role::Active, COLOR), s(Role::Dividers, Kind::Flag)];
const TOOLS: &[Spec] = &[
    s(Role::Header, COLOR),
    s(Role::Indent, num(0., 48., 2., "px")),
    s(Role::Success, COLOR),
    s(Role::Warning, COLOR),
    s(Role::Error, COLOR),
];
const CODE: &[Spec] = &[
    s(Role::Header, COLOR),
    s(Role::ShowNumbers, Kind::Flag),
    s(Role::LineNumbers, COLOR),
    s(Role::Keyword, COLOR),
    s(Role::Type, COLOR),
    s(Role::Str, COLOR),
    s(Role::Number, COLOR),
    s(Role::Comment, COLOR),
    s(Role::Macro, COLOR),
];
const BUTTONS: &[Spec] = &[
    s(Role::Background, COLOR),
    s(Role::Background2, COLOR),
    s(Role::Angle, num(0., 360., 5., "°")),
    s(Role::AccentText, COLOR),
    s(Role::Fill2, COLOR),
    s(Role::FillText2, COLOR),
    s(Role::Border, COLOR),
    s(Role::BorderWidth, num(0., 4., 0.5, "px")),
    s(Role::Radius, num(0., 24., 1., "px")),
    s(Role::PadX, num(2., 24., 1., "px")),
    s(Role::PadY, num(0., 14., 1., "px")),
    s(Role::Shadow, num(0., 100., 5., "%")),
    s(Role::Disabled, COLOR),
];
const QUESTIONS: &[Spec] = &[s(Role::Gap, num(0., 24., 1., "px")), s(Role::Error, COLOR)];
const CHECKLISTS: &[Spec] = &[
    s(Role::Success, COLOR),
    s(Role::Mark, Kind::Choice(&[("circle", "Circle"), ("check", "Check"), ("square", "Square")])),
    s(Role::Gap, num(0., 24., 1., "px")),
];
const SCROLLBARS: &[Spec] = &[s(Role::Thumb, COLOR), s(Role::Hover, COLOR), s(Role::Track, COLOR), s(Role::Width, num(4., 18., 1., "px"))];
const NOTICES: &[Spec] = &[s(Role::Edge, COLOR), s(Role::Success, COLOR), s(Role::Error, COLOR)];
const REVIEW: &[Spec] = &[s(Role::Success, COLOR), s(Role::Error, COLOR)];

fn groups(area: Area) -> &'static [&'static [Spec]] {
    use Area::*;
    match area {
        App => &[APP],
        TopBar => &[TOP_BAR, SURFACE, WORDS, STATES],
        Sidebar => &[SIDEBAR, SURFACE, WORDS, STATES, LETTERS],
        Inspector => &[SURFACE, WORDS, STATES, LETTERS],
        Chat => &[CHAT, WORDS, LETTERS, STATES],
        UserMessage => &[SURFACE, WORDS, LETTERS, PADDING],
        AgentMessage => &[SURFACE, WORDS, LETTERS, PADDING],
        Headings => &[HEADINGS, LETTERS],
        Thinking => &[SURFACE, WORDS],
        Tools => &[TOOLS, SURFACE, WORDS, STATES],
        Workers => &[TOOLS, SURFACE, WORDS],
        Code => &[CODE, SURFACE, WORDS, LETTERS],
        Composer => &[SURFACE, WORDS, LETTERS, PADDING, STATES],
        Buttons => &[BUTTONS, STATES],
        Menus => &[SURFACE, WORDS, STATES],
        Dialogs => &[SURFACE, WORDS, STATES],
        Questions => &[QUESTIONS, SURFACE, WORDS, STATES],
        Checklists => &[CHECKLISTS, SURFACE, WORDS],
        Terminal => &[SURFACE, WORDS, LETTERS],
        Review => &[REVIEW, SURFACE, WORDS],
        Map => &[SURFACE, WORDS],
        NewSession => &[SURFACE, WORDS],
        Scrollbars => &[SCROLLBARS],
        Notices => &[NOTICES, SURFACE, WORDS],
    }
}

const HEADINGS: &[Spec] = &[s(Role::Text, COLOR), s(Role::TextSize, num(70., 200., 5., "%"))];

pub fn specs(area: Area) -> impl Iterator<Item = &'static Spec> {
    groups(area).iter().flat_map(|g| g.iter())
}

pub fn all() -> impl Iterator<Item = (Token, Kind)> {
    Area::ALL.iter().flat_map(|&a| specs(a).map(move |s| (Token(a, s.role), s.kind)))
}

/// A color with its own transparency, written `#RRGGBB` or `#RRGGBBAA`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        let v = digits.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u32::from_str_radix(digits, 16).ok())??;
        match digits.len() {
            6 => Some(Self((v << 8) | 0xff)),
            8 => Some(Self(v)),
            _ => None,
        }
    }

    pub fn rgb(v: u32) -> Self {
        Self((v << 8) | 0xff)
    }

    pub fn rgba(self) -> gpui_kit::Rgba {
        gpui_kit::rgba(self.0)
    }

    pub fn of(c: gpui_kit::Rgba) -> Self {
        let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
        Self((b(c.r) << 24) | (b(c.g) << 16) | (b(c.b) << 8) | b(c.a))
    }

    pub fn alpha(self) -> f32 {
        (self.0 & 0xff) as f32 / 255.
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 & 0xff == 0xff { write!(f, "#{:06X}", self.0 >> 8) } else { write!(f, "#{:08X}", self.0) }
    }
}

impl Serialize for Color {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = std::borrow::Cow::<str>::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("not a color"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Flag(bool),
    Number(f32),
    Color(Color),
    Text(String),
}

impl Value {
    /// `self` if it is a proper value of this kind, brought into range.
    pub fn checked(self, kind: Kind) -> Option<Self> {
        match (kind, self) {
            (Kind::Color, v @ Value::Color(_)) | (Kind::Flag, v @ Value::Flag(_)) => Some(v),
            (Kind::Number { min, max, .. }, Value::Number(n)) if n.is_finite() => Some(Value::Number(n.clamp(min, max))),
            (Kind::Choice(list), Value::Text(t)) => list.iter().any(|(k, _)| *k == t).then_some(Value::Text(t)),
            (Kind::Font, Value::Text(t)) => {
                let fine = !t.trim().is_empty() && t.len() <= 200 && !t.contains(['/', '\\', ':']) && !t.chars().any(char::is_control);
                fine.then_some(Value::Text(t))
            }
            _ => None,
        }
    }

    pub fn color(&self) -> Option<Color> {
        if let Value::Color(c) = self { Some(*c) } else { None }
    }
    pub fn number(&self) -> Option<f32> {
        if let Value::Number(n) = self { Some(*n) } else { None }
    }
    pub fn flag(&self) -> Option<bool> {
        if let Value::Flag(b) = self { Some(*b) } else { None }
    }
    pub fn text(&self) -> Option<&str> {
        if let Value::Text(t) = self { Some(t) } else { None }
    }

    pub fn show(&self, kind: Kind) -> String {
        match (self, kind) {
            (Value::Color(c), _) => c.to_string(),
            (Value::Number(n), Kind::Number { unit, .. }) => {
                if n.fract() == 0. { format!("{n:.0}{unit}") } else { format!("{n:.1}{unit}") }
            }
            (Value::Number(n), _) => n.to_string(),
            (Value::Flag(b), _) => if *b { "On" } else { "Off" }.into(),
            (Value::Text(t), Kind::Choice(list)) => {
                list.iter().find(|(k, _)| k == t).map_or_else(|| t.clone(), |(_, l)| (*l).into())
            }
            (Value::Text(t), _) => t.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_has_one_kind_and_reads_back() {
        let mut seen = std::collections::HashSet::new();
        for (token, _) in all() {
            assert!(seen.insert(token), "{token} is listed twice");
            assert_eq!(Token::parse(&token.to_string()), Some(token));
        }
        assert!(seen.len() > 200);
        for bad in ["", "app", "app.", "app.nonsense", "nowhere.text", "app.material", "app.text.more"] {
            assert_eq!(Token::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn values_are_checked_against_their_kind() {
        let n = num(0., 32., 1., "px");
        assert_eq!(Value::Number(99.).checked(n), Some(Value::Number(32.)));
        assert_eq!(Value::Number(f32::NAN).checked(n), None);
        assert_eq!(Value::Text("url(x)".into()).checked(MATERIALS), None);
        assert_eq!(Value::Text("C:\\fonts\\a.ttf".into()).checked(Kind::Font), None);
        assert_eq!(Value::Flag(true).checked(Kind::Color), None);
        for v in [Value::Flag(true), Value::Number(3.5), Value::Color(Color(0x11223380)), Value::Text("frosted".into())] {
            let json = serde_json::to_string(&v).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), v, "{json}");
        }
    }

    #[test]
    fn colors_flow_down_and_boxes_do_not() {
        assert_eq!(Token(Area::UserMessage, Role::Text).parent(), Some(Token(Area::Chat, Role::Text)));
        assert_eq!(Token(Area::Chat, Role::Text).parent(), Some(Token(Area::App, Role::Text)));
        assert_eq!(Token(Area::UserMessage, Role::Radius).parent(), None);
        assert_eq!(Token(Area::App, Role::Text).parent(), None);
        assert_eq!(Area::Code.chain().collect::<Vec<_>>(), [Area::App, Area::Chat, Area::AgentMessage, Area::Code]);
    }
}
