//! The theme library: ready-made themes, which never change, and the user's own (`themes/<id>.json`).

use std::path::PathBuf;

use gpui_kit::Rgba;

use super::document::{Paint, Place, ThemeDocument};
use super::resolve::{Resolved, Rules, Spots};
use super::share::Import;
use super::tokens::{Area, Color};
use super::{assets, signature};
use crate::config::{AppearanceSettings, MuConfig};
use crate::storage::atomic_write;
use crate::ui::palette::{blend_over, corner_px};

#[derive(Debug, Clone)]
pub struct Theme {
    pub id: String,
    pub about: String,
    pub built_in: bool,
    pub doc: ThemeDocument,
}

fn dir() -> PathBuf {
    MuConfig::config_dir().join("themes")
}

/// Ids are made by mu; one from a settings file is still checked before it becomes a file name.
fn is_id(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// All themes: the user's own by name, then the ready-made ones.
pub fn all() -> Vec<Theme> {
    let mut own: Vec<Theme> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(".json").filter(|id| is_id(id))?.to_string();
            let (doc, _) = ThemeDocument::read(&std::fs::read_to_string(f.path()).ok()?).ok()?;
            Some(Theme { id, about: if doc.author.is_empty() { String::new() } else { format!("By {}", doc.author) }, built_in: false, doc })
        })
        .collect();
    own.sort_by_key(|t| t.doc.name.to_lowercase());
    let ready = signature::themes().into_iter().chain(signature::foundations());
    own.extend(ready.map(|r| Theme { id: r.id.into(), about: r.about.into(), built_in: true, doc: r.doc }));
    own
}

pub fn get(id: &str) -> Option<Theme> {
    all().into_iter().find(|t| t.id == id)
}

/// A name nobody has yet: "Dusk", "Dusk 2", ...
pub fn free_name(wanted: &str, taken: &[Theme]) -> String {
    let wanted: String = wanted.trim().chars().take(50).collect();
    let wanted = if wanted.is_empty() { "My theme".into() } else { wanted };
    let is_taken = |n: &str| taken.iter().any(|t| t.doc.name.eq_ignore_ascii_case(n));
    if !is_taken(&wanted) {
        return wanted;
    }
    (2..).map(|i| format!("{wanted} {i}")).find(|n| !is_taken(n)).unwrap_or(wanted)
}

/// Stores a copy as a theme of the user's own and returns its id.
pub fn add(doc: &ThemeDocument) -> Result<String, String> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    put(&id, doc)?;
    Ok(id)
}

pub fn put(id: &str, doc: &ThemeDocument) -> Result<(), String> {
    if !is_id(id) || signature::themes().iter().chain(&signature::foundations()).any(|t| t.id == id) {
        return Err("Ready-made themes can't be changed. Save a copy instead.".into());
    }
    let failed = |e: String| format!("The theme could not be saved: {e}");
    std::fs::create_dir_all(dir()).map_err(|e| failed(e.to_string()))?;
    atomic_write(&dir().join(format!("{id}.json")), doc.to_json()).map_err(|e| failed(e.to_string()))
}

/// Removes a theme of the user's own. The look that is on stays as it is.
pub fn remove(id: &str) -> Result<(), String> {
    if !is_id(id) {
        return Err("There is no such theme.".into());
    }
    std::fs::remove_file(dir().join(format!("{id}.json"))).map_err(|_| "This theme can't be deleted.".to_string())
}

pub fn install(import: &Import) -> Result<String, String> {
    for (name, data) in &import.pictures {
        assets::keep(name, data)?;
    }
    let mut doc = import.doc.clone();
    doc.name = free_name(&doc.name, &all());
    add(&doc)
}

/// Every picture still in use by a theme, so the others can go.
pub fn pictures_in_use(also: &[&ThemeDocument]) -> std::collections::BTreeSet<String> {
    all().iter().flat_map(|t| t.doc.pictures()).chain(also.iter().flat_map(|d| d.pictures())).collect()
}

/// A drawing of mu in this theme, with made-up words: nothing of the user's is in it.
pub fn preview(doc: &ThemeDocument, w: u32, h: u32) -> image::RgbaImage {
    let mut look = AppearanceSettings::default();
    doc.foundation.apply_to(&mut look);
    let r = Resolved::new(doc, &look, Rules { readable: true, ..Default::default() }, &Spots::new());
    let base = r.area(Area::App).palette.ui.base;
    let mut img = match doc.backgrounds.get(&Place::App) {
        Some(b) => super::paint::paint(b, base, 960., 600., 1.).sharp,
        None => image::RgbaImage::from_pixel(960, 600, image::Rgba([(base.b * 255.) as u8, (base.g * 255.) as u8, (base.r * 255.) as u8, 255])),
    };
    img.pixels_mut().for_each(|p| p.0.swap(0, 2));
    if (img.width(), img.height()) != (960, 600) {
        img = image::imageops::resize(&img, 960, 600, image::imageops::FilterType::Triangle);
    }
    let hex = |c: Rgba| format!("#{:06x}", Color::of(c).0 >> 8);
    let opaque = |c: Rgba, on: Rgba| if c.a < 1. { blend_over(c, on) } else { c };
    let (app, side, user, chat, comp, code) = (
        &r.area(Area::App).palette,
        r.area(Area::Sidebar),
        r.area(Area::UserMessage),
        &r.area(Area::Chat).palette,
        r.area(Area::Composer),
        &r.area(Area::Code).palette,
    );
    let round = |a: Area| r.area(a).skin.radius.unwrap_or(a.base_radius() * r.corners);
    let _ = corner_px;
    let fill = |s: &super::resolve::AreaStyle, or: Rgba| s.values.get(&super::tokens::Role::Background).and_then(|v| v.color()).map_or(or, |c| c.rgba());
    let see = |s: &super::resolve::AreaStyle| if s.palette.bg_0.a < 0.5 && s.skin.fill.is_some() { 0.78 } else { 1. };
    let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="960" height="600">"#);
    let mut rect = |x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba, o: f32, line: Option<Rgba>| {
        let line = line.map(|l| format!(r#" stroke="{}" stroke-width="1.5""#, hex(l))).unwrap_or_default();
        svg += &format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{}" fill-opacity="{o}"{line}/>"#, hex(c));
    };
    rect(14., 52., 220., 534., round(Area::Sidebar), opaque(fill(side, side.palette.ui.base), base), see(side), Some(side.palette.line_strong));
    for i in 0..5 {
        let y = 92. + i as f32 * 62.;
        if i == 1 {
            rect(26., y - 12., 196., 52., 8. * r.corners, side.palette.ui.selected.unwrap_or(opaque(side.palette.bg_2, base)), 1., None);
            rect(26., y - 2., 3., 32., 1.5, side.palette.signal, 1., None);
        }
        rect(40., y, 118. - (i * 13 % 40) as f32, 9., 4.5, side.palette.ink_1, 0.92, None);
        rect(40., y + 18., 84., 7., 3.5, side.palette.ink_3, 0.9, None);
    }
    let ur = round(Area::UserMessage);
    rect(300., 84., 600., 74., ur, opaque(fill(user, user.palette.bg_1), base), see(user), Some(user.palette.line));
    rect(322., 106., 420., 10., 5., user.palette.ink_1, 0.95, None);
    rect(322., 128., 250., 10., 5., user.palette.ink_1, 0.95, None);
    rect(300., 190., 96., 10., 5., chat.signal, 1., None);
    for (i, w) in [560., 588., 420.].into_iter().enumerate() {
        rect(300., 216. + i as f32 * 22., w, 9., 4.5, chat.ink_2, 0.95, None);
    }
    rect(300., 298., 600., 150., round(Area::Code), opaque(code.bg_1, base), 1., Some(code.line_strong));
    for (i, (w, c)) in [(70., code.syn_keyword), (150., code.syn_type), (120., code.syn_string), (190., code.ink_2), (110., code.syn_comment)].into_iter().enumerate() {
        rect(324. + (i % 3) as f32 * 22., 322. + i as f32 * 24., w, 8., 4., c, 1., None);
        rect(334. + (i % 3) as f32 * 22. + w, 322. + i as f32 * 24., 90., 8., 4., code.ink_2, 0.8, None);
    }
    rect(300., 492., 600., 86., round(Area::Composer), opaque(fill(comp, comp.palette.bg_1), base), see(comp), Some(comp.palette.line_strong));
    rect(322., 514., 210., 9., 4.5, comp.palette.ink_3, 0.9, None);
    let button = r.area(Area::Buttons).values.get(&super::tokens::Role::Background).and_then(|v| v.color()).map_or(app.signal, |c| c.rgba());
    rect(846., 534., 36., 30., 8. * r.corners, button, 1., None);
    rect(16., 18., 74., 10., 5., app.ink_1, 0.9, None);
    svg += "</svg>";

    if let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default())
        && let Some(mut map) = resvg::tiny_skia::Pixmap::new(960, 600)
    {
        resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut map.as_mut());
        for (p, over) in img.pixels_mut().zip(map.pixels()) {
            let a = over.alpha() as u32;
            for (i, v) in [over.red(), over.green(), over.blue()].into_iter().enumerate() {
                p.0[i] = (v as u32 + p.0[i] as u32 * (255 - a) / 255).min(255) as u8;
            }
        }
    }
    image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
}

pub fn preview_webp(doc: &ThemeDocument) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    preview(doc, 640, 400).write_to(&mut out, image::ImageFormat::WebP).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// What a theme needs that this computer lacks: fonts it names that are not installed.
pub fn missing_fonts(doc: &ThemeDocument, installed: &[String]) -> Vec<String> {
    let has = |f: &str| installed.iter().any(|i| i.eq_ignore_ascii_case(f));
    let mut out: Vec<String> = doc
        .tokens
        .iter()
        .filter(|(t, _)| t.1 == super::tokens::Role::Font)
        .filter_map(|(_, v)| v.text())
        .map(|v| super::fonts(v).0)
        .chain([doc.foundation.code_font.clone()])
        .filter(|f| !has(f))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether the theme shows a picture that is gone from this computer.
pub fn lost_pictures(doc: &ThemeDocument) -> usize {
    doc.backgrounds.values().filter(|b| b.paint == Paint::Picture && b.picture.as_deref().is_some_and(|p| !assets::exists(p))).count()
}

#[cfg(test)]
mod tests {
    use super::super::share;
    use super::*;

    #[test]
    fn ids_never_leave_the_folder() {
        for bad in ["", "..", "../x", "a/b", "A", "x.json", "c:"] {
            assert!(!is_id(bad) && put(bad, &ThemeDocument::default()).is_err() && remove(bad).is_err(), "{bad}");
        }
        assert!(put("solar", &ThemeDocument::default()).is_err(), "ready-made themes stay as they are");
    }

    #[test]
    fn names_are_never_double() {
        let t = |n: &str| Theme { id: "x".into(), about: String::new(), built_in: false, doc: ThemeDocument { name: n.into(), ..Default::default() } };
        assert_eq!(free_name("Dusk", &[t("dusk"), t("Dusk 2")]), "Dusk 3");
        assert_eq!(free_name("  ", &[]), "My theme");
    }

    #[test]
    fn a_preview_shows_the_theme() {
        let solar = signature::themes().into_iter().find(|t| t.id == "solar").unwrap().doc;
        let img = preview(&solar, 320, 200);
        assert_eq!(img.dimensions(), (320, 200));
        let button = img.get_pixel(288, 183).0;
        assert!(button[0] > 200 && button[2] < 140, "the amber button: {button:?}");
        assert!(preview_webp(&solar).unwrap().starts_with(b"RIFF"));
        if let Ok(to) = std::env::var("MU_THEME_PREVIEWS") {
            for t in signature::themes().into_iter().chain(signature::foundations()) {
                preview(&t.doc, 640, 400).save(format!("{to}/{}.png", t.id)).unwrap();
                std::fs::write(format!("{to}/{}.json", t.id), t.doc.to_json()).unwrap();
            }
        }
    }

    #[test]
    fn a_theme_with_a_picture_moves_to_an_empty_profile() {
        use super::super::document::{Backdrop, Paint, Place};
        use super::super::share;
        // The folders are chosen by an environment variable, so the work runs in a process of its own.
        let Some(dir) = std::env::var_os("MU_THEME_TRIP") else {
            let dir = std::env::temp_dir().join(format!("mu-theme-trip-{}", std::process::id()));
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "ui::theme::library::tests::a_theme_with_a_picture_moves_to_an_empty_profile"])
                .env("MU_CONFIG_DIR", &dir)
                .env("MU_THEME_TRIP", &dir)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(run.status.success() && String::from_utf8_lossy(&run.stdout).contains("1 passed"), "{}", String::from_utf8_lossy(&run.stdout));
            return;
        };
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 90, 30, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let picture = assets::add_bytes(png.get_ref()).unwrap();
        let mut doc = ThemeDocument { name: "Trip".into(), ..Default::default() };
        doc.backgrounds.insert(Place::App, Backdrop { paint: Paint::Picture, picture: Some(picture.clone()), ..Default::default() });
        let file = share::write(&doc, preview_webp(&doc).unwrap()).unwrap();

        std::fs::remove_dir_all(dir).unwrap();
        assert!(!assets::exists(&picture) && all().iter().all(|t| t.built_in));

        let id = install(&share::read(&file).unwrap()).unwrap();
        assert_eq!(get(&id).unwrap().doc, doc);
        assert_eq!(assets::load(&picture).unwrap().get_pixel(3, 3).0, [200, 90, 30, 255]);
    }
}
