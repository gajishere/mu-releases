//! Themes: what is on now, and the few helpers the rest of the interface draws with.
//!
//! Every view already takes its colors from one `OledPalette`. A theme gives each part of the window
//! (`Area`) a palette of its own: a view says once where it is (`enter`) and draws as before. With no
//! theme on, every helper here returns exactly what mu drew without them.

pub mod ai;
pub mod assets;
pub mod chat_style;
pub mod document;
pub mod history;
pub mod library;
pub mod paint;
pub mod resolve;
pub mod share;
pub mod signature;
pub mod store;
pub mod tokens;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, Bounds, BoxShadow, Corners, IntoElement as _, ParentElement, Pixels, RenderImage, Rgba, StyleRefinement, Styled, Window, canvas, point, px,
    size,
};

use crate::config::{AppearanceSettings, FontScale};
use crate::ui::palette::OledPalette;
use document::{Place, ThemeDocument};
use resolve::{AreaStyle, Resolved, Rules, Spots};
use tokens::{Area, Role};

/// A background as drawn.
pub struct Shown {
    pub sharp: Arc<RenderImage>,
    pub soft: Arc<RenderImage>,
}

struct Now {
    /// Changes with everything that is drawn differently; part of every cached view's key.
    rev: u64,
    active: bool,
    doc: Rc<ThemeDocument>,
    look: AppearanceSettings,
    rules: Rules,
    spots: Spots,
    resolved: Option<Rc<Resolved>>,
    shown: BTreeMap<Place, Rc<Shown>>,
}

/// A part of the window in the last frame, for the inspector.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub area: Area,
    pub bounds: Bounds<Pixels>,
}

thread_local! {
    static NOW: RefCell<Now> = RefCell::new(Now {
        rev: 0,
        active: false,
        doc: Rc::default(),
        look: AppearanceSettings::default(),
        rules: Rules::default(),
        spots: Spots::new(),
        resolved: None,
        shown: BTreeMap::new(),
    });
    static HERE: Cell<Area> = const { Cell::new(Area::App) };
    static PLAIN: Cell<bool> = const { Cell::new(false) };
    static INSPECTING: Cell<bool> = const { Cell::new(false) };
    static REGIONS: RefCell<Vec<Region>> = const { RefCell::new(Vec::new()) };
    /// The frame before: while a frame is built, its own parts are not known yet.
    static LAST: RefCell<Vec<Region>> = const { RefCell::new(Vec::new()) };
    /// Where each background was painted last: panels cut their frost out of it.
    static PLACES: RefCell<HashMap<Place, Bounds<Pixels>>> = RefCell::new(HashMap::new());
}

/// Puts a theme on. Returns whether anything changed.
pub fn put_on(doc: &Rc<ThemeDocument>, look: &AppearanceSettings, rules: Rules) -> bool {
    NOW.with_borrow_mut(|n| {
        let same_doc = Rc::ptr_eq(&n.doc, doc) || *n.doc == **doc;
        if n.rev != 0 && same_doc && n.rules == rules && same_look(&n.look, look) {
            return false;
        }
        n.active = !doc.is_plain();
        (n.doc, n.look, n.rules) = (doc.clone(), look.clone(), rules);
        n.spots.retain(|p, _| doc.backgrounds.contains_key(p));
        n.shown.retain(|p, _| doc.backgrounds.contains_key(p));
        n.build();
        true
    })
}

fn same_look(a: &AppearanceSettings, b: &AppearanceSettings) -> bool {
    document::Foundation::of(a) == document::Foundation::of(b) && a.show_provider_logos == b.show_provider_logos && a.high_refresh_120hz == b.high_refresh_120hz
}

impl Now {
    fn build(&mut self) {
        self.rev += 1;
        self.resolved = self.active.then(|| Rc::new(Resolved::new(&self.doc, &self.look, self.rules, &self.spots)));
    }
}

/// A background finished drawing. Returns the pictures it replaces, for the caller to release.
pub fn show(place: Place, painted: Rc<Shown>, dark: Rgba, light: Rgba) -> Vec<Arc<RenderImage>> {
    NOW.with_borrow_mut(|n| {
        if !n.doc.backgrounds.contains_key(&place) {
            return vec![painted.sharp.clone(), painted.soft.clone()];
        }
        let old = n.shown.insert(place, painted);
        n.spots.insert(place, (dark, light));
        n.build();
        old.map(|o| vec![o.sharp.clone(), o.soft.clone()]).unwrap_or_default()
    })
}

/// Everything drawn for places that are no longer in use.
pub fn revision() -> u64 {
    NOW.with_borrow(|n| n.rev)
}

pub fn active() -> bool {
    NOW.with_borrow(|n| n.active)
}

pub fn document() -> Rc<ThemeDocument> {
    NOW.with_borrow(|n| n.doc.clone())
}

pub fn spots() -> Spots {
    NOW.with_borrow(|n| n.spots.clone())
}

pub fn is_shown(place: Place) -> bool {
    NOW.with_borrow(|n| n.shown.contains_key(&place))
}

fn resolved() -> Option<Rc<Resolved>> {
    if PLAIN.get() { None } else { NOW.with_borrow(|n| n.resolved.clone()) }
}

/// `None` while no theme is on.
pub fn style<T>(area: Area, read: impl FnOnce(&AreaStyle) -> T) -> Option<T> {
    resolved().map(|r| read(r.area(area)))
}

/// How a part is drawn, whether or not a theme is on: for the Studio's rows.
pub fn style_now(area: Area) -> AreaStyle {
    NOW.with_borrow(|n| match &n.resolved {
        Some(r) => r.area(area).clone(),
        None => Resolved::new(&n.doc, &n.look, n.rules, &n.spots).area(area).clone(),
    })
}

/// What the theme sets for a part, or takes from the part above it.
pub fn number(area: Area, role: Role) -> Option<f32> {
    style(area, |s| s.number(role)).flatten()
}

pub fn choice(area: Area, role: Role) -> Option<String> {
    style(area, |s| s.text(role).map(str::to_string)).flatten()
}

pub fn flag(area: Area, role: Role) -> Option<bool> {
    style(area, |s| s.flag(role)).flatten()
}

/// The widest the conversation gets.
pub fn column_width() -> f32 {
    number(Area::Chat, Role::Width).unwrap_or(crate::ui::layout::MAIN_COLUMN_MAX_WIDTH_PX)
}

/// How much of the free room lies left of the conversation.
pub fn column_share() -> f32 {
    match choice(Area::Chat, Role::Align).as_deref() {
        Some("left") => 0.,
        Some("right") => 1.,
        _ => 0.5,
    }
}

/// The conversation's column where nothing is moving.
pub fn column<E: Styled>(el: E) -> E {
    let el = el.w_full().max_w(px(column_width()));
    match column_share() {
        s if s < 0.25 => el,
        s if s > 0.75 => el.ml_auto(),
        _ => el.mx_auto(),
    }
}

/// How the open session is marked, in the session list only.
pub fn marker() -> Option<String> {
    (HERE.get() == Area::Sidebar).then(|| choice(Area::Sidebar, Role::Marker)).flatten()
}

/// How tall the rows of the session list are beside mu's own.
pub fn row_share() -> f32 {
    number(Area::Sidebar, Role::RowHeight).unwrap_or(100.) / 100.
}

/// The height of one line of code.
pub fn code_line() -> Pixels {
    let _code = enter(Area::Code);
    number(Area::Code, Role::LineHeight).map_or_else(|| ts(18.), |h| ts(12.) * (h / 100.))
}

/// The ring around what has the keyboard.
pub fn ring(or: Rgba) -> Rgba {
    style(HERE.get(), |s| s.palette.ui.focus).unwrap_or(or)
}

/// The round of sending and stopping: its color follows the theme's button, its size stays.
pub fn send_button<E: Styled + ParentElement>(mut el: E, stops: bool, ready: f32) -> E {
    let Some(r) = resolved() else { return el };
    let s = r.area(Area::Buttons);
    if let Some(main) = s.palette.ui.main.filter(|_| !stops && ready > 0.5) {
        el = el.bg(main);
    }
    if let Some(v) = s.skin.radius {
        el = el.rounded(px(v));
    }
    if INSPECTING.get() { region(el.relative(), Area::Buttons) } else { el }
}

/// What the theme says about every button: corners, outline, padding, shadow.
pub fn button<E: Styled + ParentElement>(mut el: E) -> E {
    let Some(r) = resolved() else { return el };
    let s = r.area(Area::Buttons);
    let k = &s.skin;
    if let Some(v) = k.radius {
        el = el.rounded(px(v));
    }
    if let Some(v) = k.border_width {
        el = el.border(px(v)).border_color(s.palette.ui.outline.unwrap_or(s.palette.line_strong));
    }
    if let Some(v) = k.pad_x {
        el = el.px(px(v));
    }
    if let Some(v) = k.pad_y {
        el = el.py(px(v));
    }
    if let Some(v) = k.shadow {
        el = el.shadow(shadow(&s.palette, v));
    }
    if INSPECTING.get() { region(el.relative(), Area::Buttons) } else { el }
}

/// A notice: the theme's box for it, with its edge in the color of how serious it is.
pub fn notice<E: Styled + ParentElement>(el: E, error: bool) -> E {
    let el = skin(el, Area::Notices);
    let edge = style(Area::Notices, |s| {
        s.number(Role::Edge).map(|w| (w, if error { s.palette.diff_del_fg } else { s.palette.signal }))
    });
    match edge.flatten() {
        Some((w, c)) => el.child(gpui_kit::div().absolute().left_0().top_0().bottom_0().w(px(w)).bg(c)),
        None => el,
    }
}

// ---------------------------------------------------------------- drawing

/// Ends when dropped, so a view that calls another one gets its own part back.
pub struct Here(Area);

impl Drop for Here {
    fn drop(&mut self) {
        HERE.set(self.0);
    }
}

/// From here on, colors, letter sizes and corners are those of `area`.
#[must_use]
pub fn enter(area: Area) -> Here {
    Here(HERE.replace(area))
}

/// Until dropped, everything is drawn in mu's own colors, sizes and corners: the Studio stays usable
/// whatever the theme being made looks like.
pub struct Plain(bool);

impl Drop for Plain {
    fn drop(&mut self) {
        PLAIN.set(self.0);
    }
}

#[must_use]
pub fn plain() -> Plain {
    Plain(PLAIN.replace(true))
}

/// mu's own colors, light or dark like the theme that is on.
fn safe_palette() -> OledPalette {
    let light = NOW.with_borrow(|n| match &n.resolved {
        Some(r) => r.area(Area::App).palette.is_light,
        None => n.look.surface().is_light(),
    });
    let theme = if light { crate::config::SurfaceTheme::PaperLight } else { crate::config::SurfaceTheme::ObsidianCharcoal };
    OledPalette::from_appearance(&AppearanceSettings { theme, ..Default::default() })
}

pub fn here() -> Area {
    HERE.get()
}

pub fn palette() -> OledPalette {
    if PLAIN.get() {
        return safe_palette();
    }
    match resolved() {
        Some(r) => r.area(HERE.get()).palette,
        None => NOW.with_borrow(|n| OledPalette::from_appearance(&n.look)),
    }
}

fn percent(area: Area, role: Role) -> f32 {
    style(area, |s| s.number(role)).flatten().map_or(1., |v| v / 100.)
}

/// How much larger letters are drawn here.
pub fn text_scale() -> f32 {
    percent(HERE.get(), Role::TextSize)
}

/// A text size of the default look, as large as the theme wants it here.
pub fn ts(base: f32) -> Pixels {
    px(base * text_scale())
}

/// The part's own corners as a share of what it has in the default look.
pub fn corner_share() -> f32 {
    if PLAIN.get() {
        return 1.;
    }
    let area = HERE.get();
    let Some(r) = resolved() else { return f32::NAN };
    r.area(area).skin.radius.map_or(f32::NAN, |v| v / area.base_radius())
}

/// The font stack a part asks for: the first one that is there, then the rest for missing letters.
pub fn fonts(stack: &str) -> (String, Vec<String>) {
    let mut list = stack.split(',').map(|f| f.trim().trim_matches('"').to_string()).filter(|f| !f.is_empty());
    (list.next().unwrap_or_else(|| crate::config::UI_FONT.into()), list.collect())
}

/// Font, weight and line height, where the theme sets them.
pub fn letters<E: Styled>(el: E, area: Area) -> E {
    match resolved() {
        Some(r) => letters_of(el, r.area(area)),
        None => el,
    }
}

pub fn letters_of<E: Styled>(mut el: E, s: &AreaStyle) -> E {
    if let Some(stack) = s.text(Role::Font) {
        let (first, rest) = fonts(stack);
        let style = el.text_style();
        style.font_family = Some(first.into());
        if !rest.is_empty() {
            style.font_fallbacks = Some(gpui_kit::FontFallbacks::from_fonts(rest));
        }
    }
    if let Some(w) = s.text(Role::Weight).and_then(|w| w.parse().ok()) {
        el = el.font_weight(gpui_kit::FontWeight(w));
    }
    if let Some(h) = s.number(Role::LineHeight) {
        el = el.line_height(gpui_kit::relative(h / 100.));
    }
    el
}

/// Gives a part's box what the theme says about it. Call it after the box has its default style and
/// before its children: a frosted background is drawn first.
pub fn skin<E: Styled + ParentElement>(mut el: E, area: Area) -> E {
    let Some(r) = resolved() else { return el };
    let s = r.area(area);
    let k = &s.skin;
    if let Some(fill) = k.fill {
        el = el.bg(fill);
    }
    let radius = k.radius.map(px);
    if let Some(r) = radius {
        el = el.rounded(r);
    }
    if let Some(w) = k.border_width {
        el = el.border(px(w));
        el = el.border_color(k.border.unwrap_or(s.palette.line));
    } else if let Some(c) = k.border {
        el = el.border_1().border_color(c);
    }
    if let Some(v) = k.shadow {
        el = el.shadow(shadow(&s.palette, v));
    }
    // An answer has no box of its own, so no padding: give it one once the theme paints it.
    if area == Area::AgentMessage
        && k.fill.is_some()
        && !matches!(chat_style::ChatStyle::now(), chat_style::ChatStyle::Bubbles | chat_style::ChatStyle::Cards)
    {
        el = el.px(px(14.)).py(px(10.));
    }
    if let Some(v) = k.pad_x {
        el = el.px(px(v));
    }
    if let Some(v) = k.pad_y {
        el = el.py(px(v));
    }
    el = letters(el, area);
    if k.frosted
        && let Some(place) = NOW.with_borrow(|n| resolve::place_of(&n.doc, area))
    {
        let corner = radius.unwrap_or_else(|| px(crate::ui::palette::corner_px(area.base_radius())));
        el = el.child(frost(place, corner, k.grain));
    }
    region(el, area)
}

/// The corner of a header or footer with its own fill inside a part the theme rounds: gpui does not
/// cut children to the curve, so a square one paints over it. `None` while no theme is on.
pub fn inner_corner(area: Area, base: f32) -> Option<Pixels> {
    style(area, |s| s.skin.radius.unwrap_or_else(|| crate::ui::palette::corner_px(base))).map(|r| px((r - 1.).max(0.)))
}

/// The chat box's letters in the theme's size. Its text field has a size of its own, so it does not
/// follow the part around it.
pub fn composer_text<E: Styled>(el: E) -> E {
    match percent(Area::Composer, Role::TextSize) {
        s if s == 1. => el,
        s => el.text_size(px(14. * s)),
    }
}

/// The same for the end cells of a segmented control in the settings.
pub fn segment<E: Styled>(mut el: E, i: usize, of: usize) -> E {
    if let Some(r) = inner_corner(Area::Dialogs, 7.) {
        if i == 0 {
            el = el.rounded_l(r);
        }
        if i + 1 == of {
            el = el.rounded_r(r);
        }
    }
    el
}

pub fn shadow(p: &OledPalette, strength: f32) -> Vec<BoxShadow> {
    if strength <= 0. {
        return Vec::new();
    }
    let t = strength / 100.;
    let a = if p.is_light { 0.22 } else { 0.6 } * t;
    vec![BoxShadow {
        color: Rgba { r: 0., g: 0., b: 0., a }.into(),
        offset: point(px(0.), px(2. + 10. * t)),
        blur_radius: px(6. + 30. * t),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The pressed look of a control: the theme's color, or a little fainter as ever.
pub fn press(s: StyleRefinement, opacity: f32) -> StyleRefinement {
    match style(HERE.get(), |a| a.palette.ui.pressed).flatten() {
        Some(c) => s.bg(c),
        None => s.opacity(opacity),
    }
}

// ---------------------------------------------------------------- backgrounds

/// The background of a place, as the first child of what it lies under.
pub fn backdrop(place: Place) -> Option<AnyElement> {
    // Under a rounded panel the picture has to be round too: gpui does not cut it to the curve.
    let corners = match place {
        Place::Sidebar => inner_corner(Area::Sidebar, crate::ui::layout::PANE_RADIUS_PX),
        Place::NewSession => inner_corner(Area::NewSession, 12.),
        Place::App | Place::Chat => None,
    }
    .map(Corners::all)
    .unwrap_or_default();
    NOW.with_borrow(|n| n.doc.backgrounds.contains_key(&place)).then(|| {
        canvas(
            move |bounds, _, _| drop(PLACES.with_borrow_mut(|p| p.insert(place, bounds))),
            move |bounds, (), window: &mut Window, _: &mut App| {
                if let Some(s) = NOW.with_borrow(|n| n.shown.get(&place).cloned()) {
                    let _ = window.paint_image(bounds, bounds, corners, s.sharp.clone(), 0, false);
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    })
}

/// The finished background of a place, for a small picture of it.
pub fn shown(place: Place) -> Option<Arc<RenderImage>> {
    NOW.with_borrow(|n| n.shown.get(&place).map(|s| s.sharp.clone()))
}

pub fn place_bounds(place: Place) -> Option<Bounds<Pixels>> {
    PLACES.with_borrow(|p| p.get(&place).copied())
}

/// The blurred background, cut to where the panel is. It is a finished picture: nothing is blurred
/// while drawing, and frost never lies on frost.
fn frost(place: Place, corner: Pixels, grain: bool) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window: &mut Window, _: &mut App| {
            let Some(s) = NOW.with_borrow(|n| n.shown.get(&place).cloned()) else { return };
            let whole = place_bounds(place).unwrap_or(bounds);
            let _ = window.paint_image(bounds, whole, Corners::all(corner), s.soft.clone(), 0, false);
            if grain {
                let tile = size(px(160.), px(160.));
                let (w, h) = ((bounds.size.width / tile.width).ceil() as i32, (bounds.size.height / tile.height).ceil() as i32);
                for (x, y) in (0..w.min(24)).flat_map(|x| (0..h.min(24)).map(move |y| (x, y))) {
                    let at = Bounds::new(bounds.origin + point(tile.width * x as f32, tile.height * y as f32), tile);
                    let _ = window.paint_image(bounds.intersect(&at), at, Corners::default(), grains(), 0, false);
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// One tile of fine, nearly invisible grain.
fn grains() -> Arc<RenderImage> {
    thread_local!(static TILE: Arc<RenderImage> = {
        let mut seed = 0x2545_F491u32;
        let img = image::RgbaImage::from_fn(160, 160, |_, _| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let v = if seed & 1 == 0 { 255 } else { 0 };
            image::Rgba([v, v, v, (seed >> 8) as u8 % 14])
        });
        Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
    });
    TILE.with(Arc::clone)
}

// ---------------------------------------------------------------- inspector

pub fn set_inspecting(on: bool) {
    INSPECTING.set(on);
    REGIONS.take();
    LAST.take();
}

pub fn inspecting() -> bool {
    INSPECTING.get()
}

/// Starts the list of a new frame. Called before the window is laid out again.
pub fn begin_regions() {
    if INSPECTING.get() {
        LAST.set(REGIONS.take());
    }
}

/// Lets the inspector find this element. Nothing is added while it is off.
pub fn region<E: ParentElement>(el: E, area: Area) -> E {
    if !INSPECTING.get() {
        return el;
    }
    el.child(
        canvas(
            move |bounds, window, _| {
                // Only what can be seen: a row scrolled out of its list is no target.
                let bounds = bounds.intersect(&window.content_mask().bounds);
                if bounds.size.width > px(1.) && bounds.size.height > px(1.) {
                    REGIONS.with_borrow_mut(|r| r.push(Region { area, bounds }));
                }
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0(),
    )
}

/// What was under a point in the last frame, the innermost first.
pub fn regions_at(at: gpui_kit::Point<Pixels>) -> Vec<Region> {
    LAST.with_borrow(|r| sorted(r, at))
}

/// The same for the frame being laid out: called after everything else in it.
pub fn regions_now(at: gpui_kit::Point<Pixels>) -> Vec<Region> {
    REGIONS.with_borrow(|r| sorted(r, at))
}

fn sorted(list: &[Region], at: gpui_kit::Point<Pixels>) -> Vec<Region> {
    let mut found: Vec<Region> = list.iter().filter(|r| r.bounds.contains(&at)).copied().collect();
    let room = |r: &Region| f32::from(r.bounds.size.width) * f32::from(r.bounds.size.height);
    found.sort_by(|a, b| room(a).total_cmp(&room(b)));
    found.dedup_by_key(|r| r.area);
    found
}

/// What somebody would call this part's text size before the theme: used where a size was a setting.
pub fn scaled(base: f32, scale: FontScale) -> Pixels {
    px((base + scale.delta_px()).max(11.) * text_scale())
}

#[cfg(test)]
mod tests {
    use super::tokens::{Color, Token, Value};
    use super::*;

    #[test]
    fn a_part_ends_where_its_view_ends() {
        assert_eq!(here(), Area::App);
        {
            let _a = enter(Area::Chat);
            {
                let _b = enter(Area::Tools);
                assert_eq!(here(), Area::Tools);
            }
            assert_eq!(here(), Area::Chat);
        }
        assert_eq!(here(), Area::App);
    }

    #[test]
    fn a_theme_counts_as_new_only_when_it_is() {
        let look = AppearanceSettings::default();
        let mut doc = ThemeDocument::of(&look);
        put_on(&Rc::new(doc.clone()), &look, Rules::default());
        let rev = revision();
        assert!(!put_on(&Rc::new(doc.clone()), &look, Rules::default()));
        assert_eq!((revision(), active(), ts(14.)), (rev, false, px(14.)));
        doc.tokens.insert(Token(Area::Chat, Role::TextSize), Value::Number(150.));
        doc.tokens.insert(Token(Area::Chat, Role::Text), Value::Color(Color::rgb(0xabcdef)));
        assert!(put_on(&Rc::new(doc), &look, Rules::default()));
        assert!(revision() > rev && active());
        assert_eq!(ts(14.), px(14.));
        let _chat = enter(Area::Chat);
        assert_eq!((ts(14.), Color::of(palette().ink_1)), (px(21.), Color::rgb(0xabcdef)));
        put_on(&Rc::default(), &look, Rules::default());
        assert_eq!(ts(14.), px(14.));
    }
}
