//! The Theme Studio: a panel beside the workspace that changes every part of mu while it is in use.
//!
//! It edits a draft. The window wears the draft while the Studio is open (`MuApp::worn`); nothing is
//! saved before "Apply". The panel itself is drawn in mu's own colors, so that no theme can make it
//! unusable.

mod pages;
mod parts;
mod sample;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{
    Focusable as _,
    AnyElement, AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement as _, KeyUpEvent, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, RenderImage, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window,
    component::input::{InputEvent, InputState, TextareaState},
    canvas, div, point, prelude::FluentBuilder as _, px,
};

use super::MuApp;
use super::background_color::Hsv;
use crate::ui::theme::document::{Backdrop, Generated, Place, ThemeDocument, Variant};
use crate::ui::theme::history::History;
use crate::ui::theme::resolve;
use crate::ui::theme::resolve::{Quality, Rules};
use crate::ui::theme::share::Import;
use crate::ui::theme::tokens::{Area, Color, Kind, Role, Token, Value};
use crate::ui::theme::{self, library};

/// Beside the workspace.
pub(super) const DOCK_W: f32 = 412.;
/// A narrower window shows the Studio as a sheet over the workspace.
const DOCK_MIN_VIEW: f32 = 1000.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Themes,
    Quick,
    Colors,
    Background,
    Materials,
    Typography,
    Layout,
    Components,
    Motion,
    Advanced,
}

impl Page {
    const ALL: [Self; 10] = [
        Self::Themes,
        Self::Quick,
        Self::Colors,
        Self::Background,
        Self::Materials,
        Self::Typography,
        Self::Layout,
        Self::Components,
        Self::Motion,
        Self::Advanced,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Themes => "Themes",
            Self::Quick => "Quick Style",
            Self::Colors => "Colors",
            Self::Background => "Background",
            Self::Materials => "Materials",
            Self::Typography => "Typography",
            Self::Layout => "Layout",
            Self::Components => "Components",
            Self::Motion => "Motion",
            Self::Advanced => "Advanced",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Themes => "icons/swatch-book.svg",
            Self::Quick => "icons/wand-sparkles.svg",
            Self::Colors => "icons/palette.svg",
            Self::Background => "icons/image.svg",
            Self::Materials => "icons/layers.svg",
            Self::Typography => "icons/type.svg",
            Self::Layout => "icons/panel-left.svg",
            Self::Components => "icons/component.svg",
            Self::Motion => "icons/wind.svg",
            Self::Advanced => "icons/sliders-horizontal.svg",
        }
    }
}

/// Every color of a theme that can be picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Token(Token),
    /// One of the five colors of Quick Style.
    Quick(usize),
    Fill(Place),
    Ink(Place),
    Tint(Place),
    Stop(Place, usize),
}

const QUICK: [&str; 5] = ["Background", "Surface", "Text", "Accent", "Second accent"];

fn quick_mut(g: &mut Generated, i: usize) -> &mut Color {
    match i {
        0 => &mut g.background,
        1 => &mut g.surface,
        2 => &mut g.text,
        3 => &mut g.accent,
        _ => &mut g.accent_2,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Notation {
    Hex,
    Rgb,
    Hsl,
}

struct Picker {
    target: Target,
    hsv: Hsv,
    alpha: f32,
    notation: Notation,
    error: bool,
}

/// What the mouse holds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Grip {
    Number(Token),
    Knob(Place, usize),
    Field,
    Hue,
    Alpha,
    Stop(Place, usize),
    /// Middle of a round gradient, or the part of a picture that stays in view.
    Spot(Place),
}

impl Grip {
    /// The bar or field it moves on.
    fn track(self) -> String {
        match self {
            Self::Stop(place, _) => format!("stops-{place:?}"),
            other => format!("{other:?}"),
        }
    }
}

/// What waits for a yes.
#[derive(Debug, Clone, PartialEq)]
enum Ask {
    Leave,
    Delete(String),
    ResetAll,
}

struct Note {
    text: String,
    bad: bool,
}

#[derive(Default)]
struct Asking {
    running: bool,
    /// An answer to an older question is thrown away.
    round: u64,
    task: Option<tokio::task::AbortHandle>,
    picture: Option<std::path::PathBuf>,
    /// The state before the last answer, for before / after.
    before: Option<Rc<ThemeDocument>>,
}

pub(super) struct Studio {
    page: Page,
    /// What was on when it opened, or was applied last.
    opening: Rc<ThemeDocument>,
    draft: Rc<ThemeDocument>,
    /// The library theme the draft started from.
    current: Option<String>,
    readable: bool,
    quality: Quality,
    history: History,
    /// Backgrounds a new palette still has to be checked on, once they are drawn with it.
    calm_due: Vec<Place>,
    /// The calm layer mu gave a background for its palette, and the one that was there before.
    calmed: std::collections::BTreeMap<Place, (f32, f32)>,
    comparing: bool,
    part: Area,
    surface: Area,
    letters: Area,
    place: Place,
    stop: usize,
    picker: Option<Picker>,
    font_for: Option<Token>,
    /// The list of parts is open.
    choosing: bool,
    all_weak: bool,
    /// The theme being renamed.
    naming: Option<String>,
    ask: Option<Ask>,
    note: Option<Note>,
    import: Option<Import>,
    asking: Asking,
    inspecting: bool,
    pointer: Point<Pixels>,
    /// 0 is the innermost part under the mouse.
    level: usize,
    sample: Option<sample::Sample>,
    /// Narrow windows: the workspace shows instead of the sheet.
    peek: bool,
    grip: Option<Grip>,
    tracks: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    fonts: Rc<Vec<String>>,
    filter: pages::Filter,
    cards: HashMap<String, Arc<RenderImage>>,
    /// What each card shows, to draw only the changed ones again.
    card_of: HashMap<String, ThemeDocument>,
    thumb: Option<pages::Thumb>,
    /// The palette is taken from the picture as soon as its colors are known.
    colors_wanted: bool,
    drawing_cards: bool,
    /// Colors found in the picture of the theme, and which picture it was.
    found: Option<(String, Generated)>,
    finding: Option<String>,
    /// For trying out the motion: when it was started.
    motion_test: Option<Instant>,
    color_text: Entity<InputState>,
    find: Entity<InputState>,
    font_text: Entity<InputState>,
    name_text: Entity<InputState>,
    ask_text: Entity<InputState>,
    raw: Entity<TextareaState>,
    raw_error: Option<String>,
    /// Set while a field is filled by the Studio itself.
    filling: Rc<Cell<bool>>,
    scroll: ScrollHandle,
    pub(super) focus: FocusHandle,
    /// Whether themes were on, and passed over for this start, before it was opened.
    was: (bool, bool),
    _subs: Vec<Subscription>,
}

impl Studio {
    fn new(doc: Rc<ThemeDocument>, app: &MuApp, window: &mut Window, cx: &mut Context<MuApp>) -> Self {
        let field = |hint: &'static str, window: &mut Window, cx: &mut Context<MuApp>| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let color_text = field("#4F8CFF", window, cx);
        let find = field("Search all values", window, cx);
        let font_text = field("Type or choose a font", window, cx);
        let name_text = field("Name of the theme", window, cx);
        let ask_text = field("For example: warm paper, green accents", window, cx);
        let raw = cx.new(|cx| TextareaState::new(window, cx));
        let mut subs = vec![
            cx.subscribe_in(&color_text, window, |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let typed = input.read(cx).value().to_string();
                    this.type_color(&typed, cx);
                }
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.fill_color_text(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&font_text, window, |this, input, ev: &InputEvent, _, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    let typed = input.read(cx).value().trim().to_string();
                    this.choose_font(&typed, cx);
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&name_text, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.finish_naming(window, cx);
                }
            }),
            cx.subscribe_in(&ask_text, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.ask_for_style(cx);
                }
            }),
            cx.subscribe_in(&raw, window, |this, input, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let typed = input.read(cx).value().to_string();
                    this.type_raw(&typed, cx);
                }
            }),
        ];
        subs.push(cx.subscribe_in(&find, window, |_, _, _: &InputEvent, _, cx| cx.notify()));
        Self {
            page: Page::Themes,
            opening: doc.clone(),
            draft: doc,
            current: app.look.settings.projects.get(&app.project_key()).cloned().or_else(|| app.look.settings.current.clone()),
            readable: app.look.settings.readable,
            quality: app.look.settings.quality,
            history: History::default(),
            calm_due: Vec::new(),
            calmed: Default::default(),
            comparing: false,
            part: Area::Composer,
            surface: Area::Sidebar,
            letters: Area::App,
            place: Place::App,
            stop: 0,
            picker: None,
            font_for: None,
            choosing: false,
            all_weak: false,
            naming: None,
            ask: None,
            note: None,
            import: None,
            asking: Asking::default(),
            inspecting: false,
            pointer: Point::default(),
            level: 0,
            sample: None,
            peek: false,
            grip: None,
            tracks: Rc::default(),
            fonts: Rc::new(Vec::new()),
            filter: pages::Filter::default(),
            cards: HashMap::new(),
            card_of: HashMap::new(),
            thumb: None,
            colors_wanted: false,
            drawing_cards: false,
            found: None,
            finding: None,
            motion_test: None,
            color_text,
            find,
            font_text,
            name_text,
            ask_text,
            raw,
            raw_error: None,
            filling: Rc::default(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            was: (true, false),
            _subs: subs,
        }
    }

    /// The document the window wears.
    pub(super) fn shown(&self) -> &Rc<ThemeDocument> {
        if self.comparing { &self.opening } else { &self.draft }
    }

    pub(super) fn rules(&self, rules: Rules) -> Rules {
        if self.comparing { rules } else { Rules { readable: self.readable, quality: self.quality } }
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.grip.is_some()
    }

    pub(super) fn has_sample(&self) -> bool {
        self.sample.is_some()
    }

    /// The workspace takes no clicks or keys now.
    pub(super) fn holds_workspace(&self) -> bool {
        self.inspecting || self.sample.is_some()
    }

    /// The part whose settings are open; the sample shows it.
    fn choose_part(&mut self, area: Area) {
        self.part = area;
        if let Some(sample) = &mut self.sample {
            sample.dock = match area {
                Area::Workers => sample::Dock::Workers,
                Area::Questions => sample::Dock::Question,
                Area::Checklists => sample::Dock::Steps,
                _ => sample::Dock::Messages,
            };
        }
    }

    /// Tab stays inside while the workspace can't be used.
    pub(super) fn keeps_focus(&self, window: &Window) -> bool {
        self.holds_workspace() || (!self.peek && !MuApp::studio_docks(window))
    }

    pub(super) fn focus_scope(&self) -> gpui_kit::FocusHandle {
        self.focus.clone()
    }

    fn is_changed(&self, app: &MuApp) -> bool {
        self.draft != self.opening || self.readable != app.look.settings.readable || self.quality != app.look.settings.quality
    }

    fn say(&mut self, text: impl Into<String>) {
        self.note = Some(Note { text: text.into(), bad: false });
    }

    fn warn(&mut self, text: impl Into<String>) {
        self.note = Some(Note { text: text.into(), bad: true });
    }

    /// One change of the draft. `what` names the control, so that a drag is one step.
    fn change(&mut self, what: &str, f: impl FnOnce(&mut ThemeDocument)) {
        let mut doc = (*self.draft).clone();
        f(&mut doc);
        if doc == *self.draft {
            return;
        }
        self.history.note(&self.draft, what, Instant::now());
        self.draft = Rc::new(doc);
        self.note = None;
    }

    /// The draft with the open page put back.
    fn page_reset(&self) -> ThemeDocument {
        let (part, surface, letters, place) = (self.part, self.surface, self.letters, self.place);
        let words = |t: &Token| matches!(t.1, Role::Font | Role::Weight | Role::LineHeight | Role::TextSize);
        let mut doc = (*self.draft).clone();
        match self.page {
            Page::Themes | Page::Advanced => {}
            Page::Quick => doc.generated = None,
            Page::Colors => doc.tokens.retain(|t, v| v.color().is_none() || !(t.0 == Area::App || pages::is_syntax(*t))),
            Page::Background => drop(doc.backgrounds.remove(&place)),
            Page::Materials => doc.tokens.retain(|t, _| t.0 != surface || !pages::is_surface(t.1)),
            Page::Typography => doc.tokens.retain(|t, _| t.0 != letters || !words(t)),
            Page::Layout => doc.tokens.retain(|t, _| !pages::LAYOUT.contains(&(t.0, t.1))),
            Page::Components => doc.tokens.retain(|t, _| t.0 != part),
            Page::Motion => doc.tokens.retain(|t, _| !matches!(t.1, Role::Motion | Role::Speed | Role::Travel | Role::Easing)),
        }
        doc
    }

    fn color(&self, target: Target) -> Color {
        let doc = &self.draft;
        let back = |p: Place| doc.backgrounds.get(&p).cloned().unwrap_or_default();
        match target {
            Target::Token(t) => doc.tokens.get(&t).and_then(Value::color).unwrap_or_else(|| Color::of(parts::shown_color(&theme::style_now(t.0), t))),
            Target::Quick(i) => *quick_mut(&mut self.five(), i),
            Target::Fill(p) => back(p).color,
            Target::Ink(p) => back(p).ink,
            Target::Tint(p) => back(p).tint,
            Target::Stop(p, i) => back(p).stops.get(i).map_or(Color::rgb(0), |s| s.color),
        }
    }

    /// The five colors the draft stands on, also when nothing was generated yet.
    fn five(&self) -> Generated {
        self.draft.generated.unwrap_or_else(|| {
            let p = theme::style_now(Area::App).palette;
            let c = |c: gpui_kit::Rgba| Color::of(gpui_kit::Rgba { a: 1., ..c });
            Generated { background: c(p.ui.base), surface: c(p.bg_1), text: c(p.ink_1), accent: c(p.signal), accent_2: c(p.role_review), variant: Variant::Faithful }
        })
    }

    fn set_color(&mut self, target: Target, c: Color) {
        let what = format!("{target:?}");
        let mut five = self.five();
        match target {
            Target::Quick(i) => {
                *quick_mut(&mut five, i) = c;
                self.generate(&what, five);
            }
            _ => self.change(&what, |doc| match target {
                Target::Token(t) => drop(doc.tokens.insert(t, Value::Color(c))),
                Target::Fill(p) => doc.backgrounds.entry(p).or_default().color = c,
                Target::Ink(p) => doc.backgrounds.entry(p).or_default().ink = c,
                Target::Tint(p) => doc.backgrounds.entry(p).or_default().tint = c,
                Target::Stop(p, i) => {
                    if let Some(s) = doc.backgrounds.entry(p).or_default().stops.get_mut(i) {
                        s.color = c;
                    }
                }
                Target::Quick(_) => {}
            }),
        }
    }

    /// A new palette. It replaces single colors, except the locked ones.
    fn generate(&mut self, what: &str, five: Generated) {
        let mut gone = 0;
        let calmed = std::mem::take(&mut self.calmed);
        self.calm_due = self.draft.backgrounds.iter().filter(|(_, b)| resolve::is_busy(b)).map(|(p, _)| *p).collect();
        self.change(what, |doc| {
            for (place, (given, before)) in calmed {
                if let Some(b) = doc.backgrounds.get_mut(&place).filter(|b| b.scrim == given) {
                    b.scrim = before;
                }
            }
            let before = doc.tokens.len();
            let locked = doc.locked.clone();
            doc.tokens.retain(|t, v| v.color().is_none() || locked.contains(t));
            gone = before - doc.tokens.len();
            doc.generated = Some(five);
        });
        if gone > 0 {
            self.say(format!("{gone} color{} set by hand {} replaced. Undo brings {} back; lock a color to keep it.", if gone == 1 { "" } else { "s" }, if gone == 1 { "was" } else { "were" }, if gone == 1 { "it" } else { "them" }));
        }
    }

    /// A background was drawn. After a new palette it gets the calm layer its text needs, as part
    /// of the same undo step.
    pub(super) fn calm_picture(&mut self, place: Place, drawn: &Backdrop, base: gpui_kit::Rgba, spots: (gpui_kit::Rgba, gpui_kit::Rgba)) {
        let q = theme::style_now(place.area()).palette;
        // Another drawing with the newest colors is on its way.
        if !self.calm_due.contains(&place) || self.draft.backgrounds.get(&place) != Some(drawn) || q.ui.base != base {
            return;
        }
        self.calm_due.retain(|p| *p != place);
        if let Some(to) = resolve::calm_for(base, q.ink_2, spots, drawn.scrim) {
            self.calmed.insert(place, (to, drawn.scrim));
            if let Some(b) = Rc::make_mut(&mut self.draft).backgrounds.get_mut(&place) {
                b.scrim = to;
            }
        }
    }

    fn set(&mut self, token: Token, value: Value) {
        self.change(&token.to_string(), |doc| drop(doc.tokens.insert(token, value)));
        if self.color_target() == Some(token) {
            self.picker = None;
        }
    }

    fn color_target(&self) -> Option<Token> {
        match self.picker.as_ref()?.target {
            Target::Token(t) => Some(t),
            _ => None,
        }
    }

    fn unset(&mut self, token: Token) {
        self.change(&format!("reset {token}"), |doc| {
            doc.tokens.remove(&token);
            doc.locked.remove(&token);
        });
        self.history.finish();
        if self.color_target() == Some(token) {
            self.picker = None;
        }
    }

    fn backdrop(&mut self, what: &str, place: Place, f: impl FnOnce(&mut Backdrop)) {
        self.change(&format!("{place:?} {what}"), |doc| {
            let b = doc.backgrounds.entry(place).or_default();
            f(b);
            *b = b.clone().checked();
        });
    }
}

impl MuApp {
    pub(super) fn open_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.studio.is_some() {
            return;
        }
        self.close_overlays_with_window(window, cx);
        self.settings_open = false;
        let was = (self.look.settings.enabled, self.look.bypass);
        // Opening it means wanting a theme, also after a start without one.
        self.look.bypass = false;
        self.look.settings.enabled = true;
        let doc = self.worn();
        let mut studio = Studio::new(doc, self, window, cx);
        studio.was = was;
        let focus = studio.focus.clone();
        self.studio = Some(studio);
        focus.focus(window, cx);
        self.draw_cards(cx);
        self.find_picture_colors(cx);
        // The list of fonts takes a moment the first time.
        let text = cx.text_system().clone();
        cx.spawn(async move |this, cx| {
            let fonts = cx
                .background_executor()
                .spawn(async move {
                    let mut all = text.all_font_names();
                    all.retain(|f| !f.starts_with(['.', '@']));
                    all.sort_by_key(|f| f.to_lowercase());
                    all.dedup();
                    all
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = &mut this.studio {
                    s.fonts = Rc::new(fonts);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs `f` on the open Studio and draws again.
    fn studio(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Studio)) {
        if let Some(s) = &mut self.studio {
            f(s);
            cx.notify();
        }
    }

    fn drop_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut s) = self.studio.take() {
            if let Some(task) = s.asking.task.take() {
                task.abort();
            }
            self.look.retired.extend(s.cards.drain().map(|(_, i)| i).chain(s.thumb.take().map(|t| t.image)));
        }
        theme::set_inspecting(false);
        self.sweep_pictures();
        self.composer_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Esc, one level at a time: what is open inside the Studio first.
    pub(super) fn studio_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(s) = &mut self.studio else { return false };
        if s.inspecting {
            s.inspecting = false;
            theme::set_inspecting(false);
        } else if std::mem::take(&mut s.choosing) || s.ask.take().is_some() || s.picker.take().is_some() || s.font_for.take().is_some() || s.naming.take().is_some() || s.import.take().is_some() {
        } else if s.peek {
            s.peek = false;
        } else {
            self.leave_studio(window, cx);
        }
        cx.notify();
        true
    }

    fn leave_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.studio else { return };
        if s.is_changed(self) {
            self.studio(cx, |s| s.ask = Some(Ask::Leave));
        } else {
            self.discard_studio(window, cx);
        }
    }

    fn discard_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = &self.studio {
            (self.look.settings.enabled, self.look.bypass) = s.was;
        }
        self.drop_studio(window, cx);
    }

    /// Saves the draft and closes. The preview stays as it is.
    fn apply_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.studio else { return };
        let (draft, current, readable, quality) = (s.draft.clone(), s.current.clone(), s.readable, s.quality);
        let old = (self.look.settings.readable, self.look.settings.quality);
        (self.look.settings.readable, self.look.settings.quality) = (readable, quality);
        let key = self.project_key();
        let done = if self.look.settings.projects.contains_key(&key) {
            self.apply_to_project(&key, &draft)
        } else {
            // Text that says so must be true: only an untouched theme is still that theme.
            self.save_look(draft, current)
        };
        match done {
            Ok(()) => {
                self.drop_studio(window, cx);
                self.sync_appearance_inputs(window, cx);
                self.status_notice = Some("Your look is saved.".into());
            }
            Err(e) => {
                (self.look.settings.readable, self.look.settings.quality) = old;
                self.studio(cx, |s| s.warn(e));
            }
        }
    }

    /// A project with a theme of its own: the change belongs to that theme.
    fn apply_to_project(&mut self, key: &str, draft: &ThemeDocument) -> Result<(), String> {
        let current = self.studio.as_ref().and_then(|s| s.current.clone());
        let picked = self.look.library.iter().find(|t| Some(&t.id) == current.as_ref());
        let id = match picked {
            Some(t) if t.doc == *draft => t.id.clone(),
            Some(t) if !t.built_in => {
                library::put(&t.id, draft)?;
                t.id.clone()
            }
            _ => {
                let mut doc = draft.clone();
                doc.name = library::free_name(if doc.name.is_empty() { "Project theme" } else { &doc.name }, &self.look.library);
                library::add(&doc)?
            }
        };
        self.look.settings.projects.insert(key.into(), id);
        self.reload_library();
        self.look.settings.save().map_err(|e| format!("The theme settings could not be saved: {e}"))
    }

    fn undo_studio(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        let now = s.draft.clone();
        if let Some(doc) = if back { s.history.undo(&now) } else { s.history.redo(&now) } {
            s.draft = doc;
            s.calm_due.clear();
            s.note = None;
            s.stop = 0;
            s.picker = None;
        }
        self.fill_raw(window, cx);
        self.find_picture_colors(cx);
        cx.notify();
    }

    /// Ctrl+Shift+Backspace: what the open page is about goes back to what it takes over.
    fn reset_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            let page = s.page;
            let to = s.page_reset();
            s.change("reset page", |doc| *doc = to);
            s.history.finish();
            s.picker = None;
            s.say(match page {
                Page::Themes | Page::Advanced => "Choose a page first: this puts one page back at a time.".to_string(),
                p => format!("{} is back to what it takes over.", p.label()),
            });
        });
        self.fill_raw(window, cx);
    }

    // ---------------------------------------------------------------- keys

    /// Shortcuts that hold while the Studio is open. Returns whether the key was used up.
    pub(super) fn studio_key(&mut self, k: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(s) = &self.studio else { return false };
        if self.has_modal_overlay_open() {
            return false;
        }
        let m = k.modifiers;
        let inside = s.focus.contains_focused(window, cx) || s.holds_workspace();
        // A text field keeps its own undo and delete.
        let typing = [&s.color_text, &s.find, &s.font_text, &s.name_text, &s.ask_text].iter().any(|i| i.read(cx).focus_handle(cx).is_focused(window))
            || s.raw.read(cx).focus_handle(cx).is_focused(window)
            || self.composer_input.read(cx).focus_handle(cx).is_focused(window);
        match (k.key.as_str(), m.control, m.shift) {
            ("f4", false, false) => self.studio(cx, |s| s.comparing = true),
            ("enter", true, false) if inside => self.apply_studio(window, cx),
            ("s", true, true) => self.start_naming(None, window, cx),
            ("z", true, false) if !typing => self.undo_studio(true, window, cx),
            ("y", true, false) | ("z", true, true) if !typing => self.undo_studio(false, window, cx),
            ("backspace", true, true) if inside && !typing => self.reset_scope(window, cx),
            ("escape", false, false) if inside => return self.studio_escape(window, cx),
            ("up" | "right", false, false) if s.inspecting => self.studio(cx, |s| s.level += 1),
            ("down" | "left", false, false) if s.inspecting => self.studio(cx, |s| s.level = s.level.saturating_sub(1)),
            ("enter", false, false) if s.inspecting => self.pick_part(window, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn studio_key_up(&mut self, ev: &KeyUpEvent, cx: &mut Context<Self>) {
        if ev.keystroke.key == "f4" {
            self.studio(cx, |s| s.comparing = false);
        }
    }

    // ---------------------------------------------------------------- inspector

    fn toggle_inspecting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            s.inspecting = !s.inspecting;
            s.level = 0;
            s.peek = s.inspecting;
            theme::set_inspecting(s.inspecting);
        });
        if let Some(s) = &self.studio {
            s.focus.focus(window, cx);
        }
    }

    /// The part under the mouse, `level` steps out.
    fn part_under(s: &Studio, all: &[theme::Region]) -> Option<theme::Region> {
        all.get(s.level.min(all.len().saturating_sub(1))).copied()
    }

    fn pick_part(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        let Some(hit) = Self::part_under(s, &theme::regions_at(s.pointer)) else { return };
        s.inspecting = false;
        s.peek = false;
        theme::set_inspecting(false);
        s.choose_part(hit.area);
        self.go_to(Page::Components, window, cx);
    }

    fn go_to(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            s.page = page;
            s.picker = None;
            s.font_for = None;
            s.choosing = false;
            s.note = None;
            s.ask = None;
            s.scroll.set_offset(point(px(0.), px(0.)));
        });
        if page == Page::Advanced {
            self.fill_raw(window, cx);
        }
    }

    // ---------------------------------------------------------------- dragging

    fn grab(&mut self, grip: Grip, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            s.history.finish();
            s.grip = Some(grip);
        });
        self.drag_to(at, window, cx);
    }

    fn drag_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        let Some(grip) = s.grip else { return };
        let Some(b) = s.tracks.borrow().get(&grip.track()).copied() else { return };
        let share = |v: Pixels, from: Pixels, size: Pixels| if size > px(0.) { (f32::from(v - from) / f32::from(size)).clamp(0., 1.) } else { 0. };
        let x = share(at.x, b.origin.x, b.size.width);
        let y = share(at.y, b.origin.y, b.size.height);
        match grip {
            Grip::Number(t) => {
                if let Some(Kind::Number { min, max, step, .. }) = t.kind() {
                    s.set(t, Value::Number(parts::stepped(min + x * (max - min), min, max, step)));
                }
            }
            Grip::Knob(place, i) => {
                let k = &parts::KNOBS[i];
                let v = parts::stepped(k.min + x * (k.max - k.min), k.min, k.max, k.step);
                s.backdrop(k.label, place, |b| *(k.of)(b) = v);
            }
            Grip::Stop(place, i) => s.backdrop("stop", place, |b| {
                if let Some(stop) = b.stops.get_mut(i) {
                    stop.at = (x * 100.).round() / 100.;
                }
            }),
            Grip::Spot(place) => s.backdrop("spot", place, |b| {
                let to = ((x * 100.).round(), (y * 100.).round());
                if b.paint == crate::ui::theme::document::Paint::Picture { (b.focus_x, b.focus_y) = to } else { (b.center_x, b.center_y) = to }
            }),
            Grip::Field | Grip::Hue | Grip::Alpha => {
                if let Some(p) = &mut s.picker {
                    match grip {
                        Grip::Field => (p.hsv.s, p.hsv.v) = (x, 1. - y),
                        Grip::Hue => p.hsv.h = x * 359.9,
                        _ => p.alpha = (x * 100.).round() / 100.,
                    }
                }
                self.use_picker(window, cx);
            }
        }
        cx.notify();
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            s.grip = None;
            s.history.finish();
        });
        self.note_picked();
    }

    /// Follows the mouse everywhere while something is held.
    fn render_grip(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.studio.as_ref()?.grip?;
        let (app, up) = (cx.entity(), cx.entity());
        Some(
            canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase.bubble() {
                            return;
                        }
                        cx.stop_propagation();
                        app.update(cx, |this, cx| {
                            if ev.pressed_button == Some(MouseButton::Left) { this.drag_to(ev.position, window, cx) } else { this.let_go(cx) }
                        });
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if !phase.bubble() {
                            up.update(cx, |this, cx| this.let_go(cx));
                        }
                    });
                },
            )
            .absolute()
            .into_any_element(),
        )
    }

    // ---------------------------------------------------------------- placing it in the window

    /// How the Studio stands in this window: beside the workspace, or over it.
    pub(super) fn studio_docks(window: &Window) -> bool {
        f32::from(window.viewport_size().width) >= DOCK_MIN_VIEW
    }

    /// The width left for the workspace.
    pub(super) fn workspace_w(&self, window: &Window) -> f32 {
        let all = f32::from(window.viewport_size().width);
        if self.studio.is_some() && Self::studio_docks(window) { all - DOCK_W } else { all }
    }

    /// Over the workspace while it is only looked at: takes the clicks, leaves the wheel.
    pub(super) fn render_studio_shield(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let s = self.studio.as_ref()?;
        if !s.holds_workspace() {
            return None;
        }
        let _plain = theme::plain();
        let p = self.palette();
        let (inspecting, pointer, level) = (s.inspecting, s.pointer, s.level);
        Some(
            div()
                .id("studio-shield")
                .absolute()
                .inset_0()
                .block_mouse_except_scroll()
                .when(inspecting, |d| {
                    d.cursor_crosshair()
                        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                            this.studio(cx, |s| {
                                if s.pointer != ev.position {
                                    s.pointer = ev.position;
                                    s.level = 0;
                                }
                            })
                        }))
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.pick_part(window, cx);
                        }))
                        .child(
                            canvas(
                                move |_, window, _| {
                                    // This frame's places: the frame follows scrolling and resizing.
                                    let all = theme::regions_now(pointer);
                                    let hit = all.get(level.min(all.len().saturating_sub(1))).copied()?;
                                    let text = gpui_kit::SharedString::from(format!("{}  {}/{}", hit.area.label(), level.min(all.len() - 1) + 1, all.len()));
                                    let run = gpui_kit::TextRun {
                                        len: text.len(),
                                        font: gpui_kit::font(crate::config::UI_FONT),
                                        color: gpui_kit::white(),
                                        background_color: None,
                                        underline: None,
                                        strikethrough: None,
                                    };
                                    Some((hit, window.text_system().shape_line(text, px(12.), &[run], None)))
                                },
                                move |whole, found, window, cx| {
                                    let Some((hit, line)) = found else { return };
                                    let blue = gpui_kit::rgb(0x2F7CF6);
                                    let b = hit.bounds;
                                    window.paint_quad(gpui_kit::fill(b, gpui_kit::Rgba { a: 0.12, ..blue }));
                                    window.paint_quad(gpui_kit::outline(b, blue, gpui_kit::BorderStyle::Solid));
                                    let size = gpui_kit::size(line.width + px(14.), px(22.));
                                    let above = b.origin.y - size.height >= whole.origin.y;
                                    let x = b.origin.x.min(whole.right() - size.width).max(whole.origin.x);
                                    let at = point(x, if above { b.origin.y - size.height } else { b.origin.y });
                                    window.paint_quad(gpui_kit::fill(Bounds::new(at, size), blue));
                                    let _ = line.paint(at + point(px(7.), px(3.)), px(16.), gpui_kit::TextAlign::Left, None, window, cx);
                                },
                            )
                            .size_full()
                            .absolute()
                            .inset_0(),
                        )
                })
                .when(!inspecting, |d| d.cursor_default())
                .into_any_element(),
        )
    }
}

/// `MuApp::worn` can't name the private fields.
impl Studio {
    fn token_set(&self, t: Token) -> bool {
        self.draft.tokens.contains_key(&t)
    }
}
