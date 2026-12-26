//! The ready-made themes: the four foundations of mu, untouched, and eight looks of their own.

use super::document::{Backdrop, Fit, Paint, Place, Stop, ThemeDocument};
use super::tokens::{Color, Token, Value};
use crate::config::{AppearanceSettings, CornerStyle, SurfaceTheme};

pub struct Ready {
    pub id: &'static str,
    pub about: &'static str,
    pub doc: ThemeDocument,
}

fn theme(name: &str, light: bool, accent: &str, corners: CornerStyle, tokens: &[(&str, &str)]) -> ThemeDocument {
    let look = AppearanceSettings {
        theme: if light { SurfaceTheme::PaperLight } else { SurfaceTheme::ObsidianCharcoal },
        accent_hex: accent.into(),
        corner_style: corners,
        ..Default::default()
    };
    let mut doc = ThemeDocument { name: name.into(), author: "mu".into(), license: "MIT".into(), ..ThemeDocument::of(&look) };
    for (key, value) in tokens {
        let token = Token::parse(key).unwrap_or_else(|| panic!("no such value: {key}"));
        let read = Color::parse(value)
            .map(Value::Color)
            .or_else(|| value.parse().ok().map(Value::Number))
            .or_else(|| value.parse().ok().map(Value::Flag));
        // A weight is a choice that looks like a number.
        let kind = token.kind().unwrap();
        let value = read.and_then(|v| v.checked(kind)).or_else(|| Value::Text((*value).into()).checked(kind));
        doc.tokens.insert(token, value.unwrap_or_else(|| panic!("bad value for {key}")));
    }
    doc
}

fn picture(name: &str, base: u32) -> Backdrop {
    Backdrop { paint: Paint::Picture, picture: Some(name.into()), color: Color::rgb(base), fit: Fit::Cover, ..Default::default() }
}

fn linear(angle: f32, stops: &[(f32, u32)]) -> Backdrop {
    Backdrop { paint: Paint::Linear, angle, stops: stops.iter().map(|&(at, c)| Stop { at, color: Color::rgb(c) }).collect(), ..Default::default() }
}

/// The looks mu always had. They hold no values of their own, so they stay exactly as they were.
pub fn foundations() -> Vec<Ready> {
    [
        ("void", SurfaceTheme::AmoledPureBlack, "Pure black, for screens that switch black off."),
        ("obsidian", SurfaceTheme::ObsidianCharcoal, "Charcoal, a little softer than black."),
        ("midnight", SurfaceTheme::MidnightSlate, "Deep slate blue."),
        ("paper", SurfaceTheme::PaperLight, "Warm paper white."),
    ]
    .map(|(id, theme, about)| {
        let look = AppearanceSettings { theme, ..Default::default() };
        Ready { id, about, doc: ThemeDocument { name: theme.label().into(), author: "mu".into(), license: "MIT".into(), ..ThemeDocument::of(&look) } }
    })
    .into()
}

pub fn themes() -> Vec<Ready> {
    let ready = |id, about, doc, app: Option<Backdrop>| {
        let mut doc: ThemeDocument = doc;
        if let Some(b) = app {
            doc.backgrounds.insert(Place::App, b);
        }
        Ready { id, about, doc }
    };
    vec![
        ready(
            "glacier",
            "Ice-blue surfaces, slate type and a crisp cyan focus.",
            theme(
                "Glacier",
                true,
                "#0B7A94",
                CornerStyle::Balanced,
                &[
                    ("app.background", "#EAF2F7"),
                    ("app.raised", "#DCE8F0"),
                    ("app.text", "#1C2B38"),
                    ("app.text_secondary", "#3E5262"),
                    ("app.text_muted", "#546878"),
                    ("app.border", "#C3D5E1"),
                    ("app.border_strong", "#A3BCCD"),
                    ("app.focus", "#00819E"),
                    ("sidebar.background", "#DFEAF2"),
                    ("sidebar.background_2", "#EDF5FA"),
                    ("user_message.background", "#FFFFFF"),
                    ("user_message.background_2", "#EEF7FC"),
                    ("composer.background", "#FFFFFF"),
                    ("composer.shadow", "25"),
                    ("code.background", "#F7FBFD"),
                ],
            ),
            None,
        ),
        ready(
            "after-hours",
            "City lights in the rain behind charcoal panels, with violet.",
            theme(
                "After Hours",
                false,
                "#B79CFF",
                CornerStyle::Soft,
                &[
                    ("app.background", "#0C0D14"),
                    ("app.raised", "#151722"),
                    ("app.text", "#F0EEF8"),
                    ("app.border", "#292C3C"),
                    ("sidebar.material", "frosted"),
                    ("sidebar.background", "#12131C"),
                    ("sidebar.opacity", "62"),
                    ("inspector.material", "frosted"),
                    ("inspector.background", "#12131C"),
                    ("inspector.opacity", "70"),
                    ("composer.material", "frosted"),
                    ("composer.background", "#171926"),
                    ("composer.opacity", "72"),
                    ("composer.radius", "18"),
                    ("user_message.material", "frosted"),
                    ("user_message.background", "#1C1E2E"),
                    ("user_message.opacity", "70"),
                    ("tools.background", "#141622"),
                    ("tools.material", "transparent"),
                    ("tools.opacity", "84"),
                    ("buttons.background", "#A98BFF"),
                    ("buttons.background_2", "#E48BE0"),
                ],
            ),
            Some(Backdrop { blur: 14., scrim: 26., zoom: 110., focus_y: 100., ..picture("mu-after-hours.jpg", 0x0c0d14) }),
        ),
        ready(
            "matcha",
            "Warm paper, moss-green controls and deep green text.",
            theme(
                "Matcha",
                true,
                "#4C6B2F",
                CornerStyle::Soft,
                &[
                    ("app.background", "#F5F2E7"),
                    ("app.raised", "#EBE8D8"),
                    ("app.text", "#22301C"),
                    ("app.text_secondary", "#44533A"),
                    ("app.text_muted", "#5C694F"),
                    ("app.border", "#D7D5BF"),
                    ("app.border_strong", "#BCBE9F"),
                    ("sidebar.background", "#E9EBD6"),
                    ("chat.style", "document"),
                    ("chat.line_height", "165"),
                    ("user_message.background", "#E3EACB"),
                    ("composer.background", "#FCFAF2"),
                    ("composer.radius", "20"),
                    ("code.background", "#EFECDC"),
                ],
            ),
            None,
        ),
        ready(
            "sakura",
            "Pale blossom beneath quiet, rose-tinted surfaces.",
            theme(
                "Sakura",
                true,
                "#A83E63",
                CornerStyle::Soft,
                &[
                    ("app.background", "#FBF3F5"),
                    ("app.raised", "#F5E7EB"),
                    ("app.text", "#38232B"),
                    ("app.text_secondary", "#5D424B"),
                    ("app.text_muted", "#73555F"),
                    ("app.border", "#E8D2D9"),
                    ("app.border_strong", "#D4B2BD"),
                    ("sidebar.material", "frosted"),
                    ("sidebar.background", "#FBF0F3"),
                    ("sidebar.opacity", "66"),
                    ("inspector.material", "frosted"),
                    ("inspector.background", "#FBF0F3"),
                    ("inspector.opacity", "76"),
                    ("chat.style", "bubbles"),
                    ("user_message.background", "#F6D9E2"),
                    ("user_message.background_2", "#F9E6E4"),
                    ("composer.background", "#FFFBFC"),
                    ("composer.radius", "22"),
                    ("composer.shadow", "20"),
                ],
            ),
            Some(Backdrop { scrim: 42., ..picture("mu-sakura.jpg", 0xfbf3f5) }),
        ),
        ready(
            "terminal",
            "Near-black, mint letters and square corners.",
            theme(
                "Terminal",
                false,
                "#6EE7A8",
                CornerStyle::Sharp,
                &[
                    ("app.background", "#050807"),
                    ("app.raised", "#0B110E"),
                    ("app.text", "#C9F5DC"),
                    ("app.text_secondary", "#93C4A8"),
                    ("app.text_muted", "#6F9C83"),
                    ("app.border", "#17251D"),
                    ("app.border_strong", "#284233"),
                    ("app.radius", "0"),
                    ("app.font", "Geist Mono, Cascadia Mono, Consolas"),
                    ("app.motion", "snappy"),
                    ("sidebar.radius", "0"),
                    ("sidebar.marker", "outline"),
                    ("inspector.radius", "0"),
                    ("chat.style", "terminal"),
                    ("chat.text_size", "95"),
                    ("composer.radius", "0"),
                    ("checklists.mark", "square"),
                ],
            ),
            None,
        ),
        ready(
            "blueprint",
            "A navy drawing grid, fine rules and white technical type.",
            theme(
                "Blueprint",
                false,
                "#7CC4FF",
                CornerStyle::Sharp,
                &[
                    ("app.background", "#0B2447"),
                    ("app.raised", "#103058"),
                    ("app.text", "#FFFFFF"),
                    ("app.text_secondary", "#C6DAF2"),
                    ("app.text_muted", "#A2BEDF"),
                    ("app.border", "#2C5285"),
                    ("app.border_strong", "#4A76AE"),
                    ("app.font", "Geist Mono, Cascadia Mono, Consolas"),
                    ("app.text_size", "95"),
                    ("sidebar.background", "#0A1F3E"),
                    ("sidebar.border", "#4A76AE"),
                    ("inspector.background", "#0A1F3E"),
                    ("inspector.border", "#4A76AE"),
                    ("chat.style", "cards"),
                    ("user_message.background", "#12376A"),
                    ("user_message.border", "#7CC4FF"),
                    ("agent_message.background", "#0C284F"),
                    ("composer.background", "#0D2A53"),
                    ("composer.border", "#7CC4FF"),
                ],
            ),
            Some(Backdrop {
                paint: Paint::Grid,
                color: Color::rgb(0x0b2447),
                ink: Color(0x8fc2ff1c),
                size: 24.,
                thickness: 1.,
                ..Default::default()
            }),
        ),
        ready(
            "solar",
            "An amber horizon with dark umber reading panels.",
            theme(
                "Solar",
                false,
                "#FFB454",
                CornerStyle::Balanced,
                &[
                    ("app.background", "#160C07"),
                    ("app.raised", "#22140C"),
                    ("app.text", "#FBEBDD"),
                    ("app.text_secondary", "#DDC2AC"),
                    ("app.text_muted", "#BDA08A"),
                    ("app.border", "#3D2718"),
                    ("app.border_strong", "#5C3C26"),
                    ("sidebar.material", "tinted"),
                    ("sidebar.background", "#1B0F08"),
                    ("sidebar.opacity", "80"),
                    ("inspector.material", "tinted"),
                    ("inspector.background", "#1B0F08"),
                    ("inspector.opacity", "84"),
                    ("chat.style", "cards"),
                    ("agent_message.background", "#1A0F09"),
                    ("agent_message.opacity", "88"),
                    ("user_message.background", "#3A1F0E"),
                    ("user_message.background_2", "#52290D"),
                    ("composer.background", "#1F120A"),
                    ("buttons.background", "#FFB454"),
                    ("buttons.background_2", "#FF8A3C"),
                ],
            ),
            Some(Backdrop { focus_y: 100., scrim: 12., ..picture("mu-solar.jpg", 0x160c07) }),
        ),
        ready(
            "workshop",
            "Dark timber, graphite surfaces and copper highlights.",
            theme(
                "Workshop",
                false,
                "#E0966A",
                CornerStyle::Balanced,
                &[
                    ("app.background", "#141210"),
                    ("app.raised", "#1E1B19"),
                    ("app.text", "#F1ECE6"),
                    ("app.text_secondary", "#C9C0B6"),
                    ("app.text_muted", "#A59B90"),
                    ("app.border", "#322D29"),
                    ("app.border_strong", "#4C443D"),
                    ("sidebar.background", "#1C1A19"),
                    ("sidebar.background_2", "#151312"),
                    ("sidebar.border", "#3A332E"),
                    ("inspector.background", "#1C1A19"),
                    ("user_message.background", "#2A2420"),
                    ("user_message.border", "#6B4A36"),
                    ("composer.background", "#211E1C"),
                    ("composer.shadow", "45"),
                    ("buttons.background", "#E0966A"),
                    ("buttons.background_2", "#C8764A"),
                ],
            ),
            Some(Backdrop { brightness: 6., ..picture("mu-workshop.jpg", 0x141210) }),
        ),
    ]
}

/// Starting points for the gradient editor.
pub fn gradients() -> Vec<(&'static str, Backdrop)> {
    vec![
        ("Dusk", linear(165., &[(0., 0x2a1b4a), (0.55, 0x3a2140), (1., 0x120c1c)])),
        ("Deep sea", linear(200., &[(0., 0x0e3a4c), (0.5, 0x0b2233), (1., 0x070d16)])),
        ("Ember", linear(150., &[(0., 0x4a1f12), (0.6, 0x24110d), (1., 0x0f0908)])),
        ("Forest", linear(180., &[(0., 0x16382a), (1., 0x0a1411)])),
        ("Morning", linear(170., &[(0., 0xfde9d9), (0.5, 0xf6eef5), (1., 0xe6eefb)])),
        ("Mist", linear(180., &[(0., 0xeef3f4), (1., 0xdde6ea)])),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::resolve::{Quality, Resolved, Rules, Spots, weak_spots};
    use super::super::tokens::Area;
    use super::*;
    use crate::ui::palette::wcag_contrast;

    #[test]
    fn there_are_eight_and_half_need_no_picture() {
        let all = themes();
        assert_eq!(all.len(), 8);
        assert!(all.iter().filter(|t| t.doc.pictures().is_empty()).count() >= 4);
        for t in all.iter().chain(&foundations()) {
            let (back, left_out) = ThemeDocument::read(&t.doc.to_json()).unwrap();
            assert_eq!((&back, left_out.len()), (&t.doc, 0), "{}", t.id);
            assert!(t.doc.pictures().iter().all(|p| super::super::assets::is_built_in(p)));
        }
        assert!(foundations().iter().all(|t| t.doc.is_plain()));
    }

    /// Every text and state color stands out by itself, in each quality and with the real picture.
    #[test]
    fn all_of_them_can_be_read() {
        for t in themes() {
            let mut look = AppearanceSettings::default();
            t.doc.foundation.apply_to(&mut look);
            let mut spots = Spots::new();
            for (place, b) in &t.doc.backgrounds {
                let p = super::super::paint::paint(b, Color::parse(t.doc.tokens[&Token::parse("app.background").unwrap()].color().unwrap().to_string().as_str()).unwrap().rgba(), 1440., 900., 1.);
                assert!(!p.missing, "{}", t.id);
                spots.insert(*place, (p.dark, p.light));
            }
            assert_eq!(weak_spots(&t.doc, &look, &Spots::new()), [], "{}", t.id);
            for quality in Quality::ALL {
                let r = Resolved::new(&t.doc, &look, Rules { readable: true, quality }, &spots);
                for &a in Area::ALL {
                    let p = r.area(a).palette;
                    for c in [p.ink_1, p.ink_2, p.ink_3, p.diff_add_fg, p.diff_del_fg, p.warn_fg] {
                        assert!(wcag_contrast(c, p.ui.base) >= 4.45, "{} {a:?} {quality:?}", t.id);
                    }
                    assert!(wcag_contrast(p.ui.focus, p.ui.base) >= 3., "{} focus {a:?}", t.id);
                }
            }
        }
    }
}
