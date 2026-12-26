//! Which theme the window wears, and everything that follows from a change of it: the values of the
//! input widgets, the timing of transitions, and the background pictures, which are drawn aside.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, RenderImage, Rgba, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::MuApp;
use crate::config::AppearanceSettings;
use crate::ui::palette::apply_gpui_theme;
use crate::ui::theme::document::{Backdrop, Foundation, Paint, Place, ThemeDocument};
use crate::ui::theme::tokens::{Area, Color, Role, Token, Value};
use crate::ui::theme::{self, Shown, library, paint, resolve, store};

pub(super) struct Look {
    pub(super) settings: store::ThemeSettings,
    /// The user's theme, as on disk.
    pub(super) saved: Rc<ThemeDocument>,
    /// What the settings look like with the theme's own values in place.
    effective: AppearanceSettings,
    /// This start shows the standard look, whatever is saved.
    pub(super) bypass: bool,
    /// Why the saved theme is not shown, for the settings: the message at the top goes after seconds.
    problem: Option<String>,
    /// The start has been told apart from one that a theme broke.
    settled: bool,
    pub(super) library: Rc<Vec<library::Theme>>,
    project: Option<(String, Rc<ThemeDocument>)>,
    jobs: BTreeMap<Place, Job>,
    /// Pictures no longer shown; released once a frame without them was drawn.
    pub(super) retired: Vec<Arc<RenderImage>>,
}

struct Job {
    /// What is being drawn, or was drawn last.
    key: u64,
    running: bool,
}

impl Look {
    pub(super) fn load(look: &AppearanceSettings) -> (Self, Option<String>) {
        let settings = store::ThemeSettings::load();
        let (saved, mut notice) = store::load(look);
        let crashed = store::begin_start(settings.enabled && !saved.is_plain());
        let bypass = crashed || store::is_safe_start();
        if crashed {
            notice = Some("mu did not finish starting with your theme, so it shows the standard look this time. Your theme is still saved.".into());
        }
        let me = Self {
            settings,
            saved: Rc::new(saved),
            effective: look.clone(),
            bypass,
            problem: notice.clone(),
            settled: false,
            library: Rc::new(library::all()),
            project: None,
            jobs: BTreeMap::new(),
            retired: Vec::new(),
        };
        (me, notice)
    }

    pub(super) fn on(&self) -> bool {
        self.settings.enabled && !self.bypass
    }
}

/// The values a changed setting replaces, so that the settings always show what is on.
fn drop_replaced(doc: &mut ThemeDocument, old: &Foundation, new: &Foundation) {
    let mut drop = |a, r| drop_token(doc, Token(a, r));
    if old.accent_hex != new.accent_hex {
        drop(Area::App, Role::Accent);
        drop(Area::App, Role::AccentText);
    }
    if old.corner_style != new.corner_style {
        drop(Area::App, Role::Radius);
    }
    if old.density != new.density {
        drop(Area::App, Role::Density);
    }
    if old.animation_feel != new.animation_feel {
        drop(Area::App, Role::Motion);
    }
    if old.code_font != new.code_font {
        drop(Area::Code, Role::Font);
    }
    if old.panel_bg_hex != new.panel_bg_hex {
        drop(Area::Sidebar, Role::Background);
        drop(Area::Inspector, Role::Background);
    }
    if let (Some(g), Some(c)) = (&mut doc.generated, Color::parse(&new.accent_hex))
        && old.accent_hex != new.accent_hex
    {
        g.accent = c;
    }
    doc.foundation = new.clone();
}

fn drop_token(doc: &mut ThemeDocument, token: Token) {
    doc.tokens.remove(&token);
}

/// Everything the drawing of a background depends on.
fn backdrop_key(b: &Backdrop, base: Rgba, w: f32, h: f32, scale: f32) -> u64 {
    let mut hash = DefaultHasher::new();
    serde_json::to_string(b).unwrap_or_default().hash(&mut hash);
    (Color::of(base).0, w as u32, h as u32, (scale * 100.) as u32).hash(&mut hash);
    hash.finish()
}

impl MuApp {
    /// The appearance settings as drawn, theme included.
    pub(super) fn appearance(&self) -> &AppearanceSettings {
        &self.look.effective
    }

    /// The document on screen, and whether only the Studio shows it.
    pub(super) fn worn(&mut self) -> Rc<ThemeDocument> {
        if let Some(s) = &self.studio {
            return s.shown().clone();
        }
        if !self.look.on() {
            return Rc::new(ThemeDocument::of(&self.config.appearance));
        }
        if let Some(id) = self.look.settings.projects.get(&self.project_key()) {
            if self.look.project.as_ref().is_none_or(|(have, _)| have != id) {
                // A theme that is gone falls back to the user's own.
                let doc = self.look.library.iter().find(|t| t.id == *id).map(|t| Rc::new(t.doc.clone()));
                self.look.project = doc.map(|d| (id.clone(), d));
            }
            if let Some((have, doc)) = &self.look.project
                && have == id
            {
                return doc.clone();
            }
        }
        self.look.saved.clone()
    }

    /// The project folder of the session on screen, as the key of its theme.
    pub(super) fn project_key(&self) -> String {
        self.active_session().working_dir.trim_end_matches(['/', '\\']).replace('\\', "/").to_lowercase()
    }

    /// Before each frame: puts on what should be on. Costs nothing while nothing changed.
    pub(super) fn sync_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for old in self.look.retired.drain(..) {
            cx.drop_image(old, Some(window));
        }
        // A setting was changed outside of the Studio.
        let now = Foundation::of(&self.config.appearance);
        if self.look.saved.foundation != now {
            let mut doc = (*self.look.saved).clone();
            let old = doc.foundation.clone();
            if (old.theme, &old.surface_hex, old.custom_surface) != (now.theme, &now.surface_hex, now.custom_surface) && !doc.is_plain() {
                self.keep_unsaved_look();
                doc = ThemeDocument::of(&self.config.appearance);
                self.look.settings.current = None;
                let _ = self.look.settings.save();
            }
            drop_replaced(&mut doc, &old, &now);
            let was_plain = self.look.saved.is_plain();
            self.look.saved = Rc::new(doc);
            if !was_plain && let Err(e) = store::save(&self.look.saved) {
                self.status_notice = Some(format!("The theme could not be saved: {e}"));
            }
        }
        let doc = self.worn();
        let mut look = self.config.appearance.clone();
        doc.foundation.apply_to(&mut look);
        look.density = resolve::density_of(&doc, look.density);
        let (feel, speed, travel, easing) = resolve::motion_of(&doc, look.animation_feel);
        look.animation_feel = feel;
        if let Some(font) = doc.tokens.get(&Token(Area::Code, Role::Font)).and_then(Value::text) {
            look.code_font = theme::fonts(font).0;
        }
        let mut rules = self.look.settings.rules();
        if let Some(s) = &self.studio {
            rules = s.rules(rules);
        }
        if theme::put_on(&doc, &look, rules) {
            crate::ui::motion::set_feel(speed, travel, easing);
            self.look.effective = look;
            apply_gpui_theme(&self.look.effective, cx);
        }
        self.sync_backgrounds(&doc, window, cx);
        if !self.look.settled {
            self.look.settled = true;
            // Drawn for a few seconds: the theme is not what keeps mu from starting.
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                store::end_start();
            })
            .detach();
        }
    }

    fn sync_backgrounds(&mut self, doc: &Rc<ThemeDocument>, window: &mut Window, cx: &mut Context<Self>) {
        self.look.jobs.retain(|place, _| doc.backgrounds.contains_key(place));
        let scale = window.scale_factor();
        for (&place, b) in &doc.backgrounds {
            let base = theme::style(place.area(), |s| s.palette.ui.base).unwrap_or_default();
            let size = match place {
                Place::App => window.viewport_size(),
                _ => match theme::place_bounds(place) {
                    Some(b) => b.size,
                    // Not laid out yet: the next frame knows its size.
                    None => window.viewport_size(),
                },
            };
            let (w, h) = (f32::from(size.width).round(), f32::from(size.height).round());
            if w < 2. || h < 2. {
                continue;
            }
            let key = backdrop_key(b, base, w, h, scale);
            match self.look.jobs.get(&place) {
                Some(j) if j.key == key || j.running => continue,
                _ => {}
            }
            let first = !theme::is_shown(place);
            self.look.jobs.insert(place, Job { key, running: true });
            let (b, resizing) = (b.clone(), !first && !self.studio.as_ref().is_some_and(|s| s.is_dragging()));
            cx.spawn_in(window, async move |this, cx| {
                // While a window is being resized, one drawing at the end is enough.
                if resizing {
                    cx.background_executor().timer(Duration::from_millis(60)).await;
                }
                let drawn = b.clone();
                let done = cx.background_executor().spawn(async move { paint::paint(&b, base, w, h, scale) }).await;
                let _ = this.update_in(cx, |this, _, cx| {
                    if let Some(j) = this.look.jobs.get_mut(&place) {
                        j.running = false;
                    } else {
                        return;
                    }
                    let image = |img| Arc::new(RenderImage::new(vec![image::Frame::new(img)]));
                    let shown = Rc::new(Shown { sharp: image(done.sharp), soft: image(done.soft) });
                    this.look.retired.extend(theme::show(place, shown, done.dark, done.light));
                    if let Some(s) = &mut this.studio {
                        s.calm_picture(place, &drawn, base, (done.dark, done.light));
                    }
                    if done.missing {
                        this.status_notice = Some("A picture of your theme is missing. Its background color is shown instead.".into());
                    }
                    // The next frame starts the newest request, if there is one since.
                    apply_gpui_theme(&this.look.effective, cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Puts the document on for good: into the settings file and the theme file.
    pub(super) fn save_look(&mut self, doc: Rc<ThemeDocument>, current: Option<String>) -> Result<(), String> {
        store::back_up_settings(&mut self.look.settings);
        // Files first: if they can't be written, nothing on screen claims otherwise.
        store::save(&doc).map_err(|e| format!("The theme could not be saved: {e}"))?;
        let before = self.config.appearance.clone();
        doc.foundation.apply_to(&mut self.config.appearance);
        if let Err(e) = self.save_config() {
            self.config.appearance = before;
            let _ = store::save(&self.look.saved);
            return Err(format!("The settings could not be saved: {e}"));
        }
        self.look.bypass = false;
        self.look.problem = None;
        self.look.settings.enabled = true;
        if let Some(id) = &current {
            self.look.settings.used(id);
        }
        self.look.settings.current = current;
        self.look.saved = Rc::new(ThemeDocument { foundation: Foundation::of(&self.config.appearance), ..(*doc).clone() });
        self.save_theme_settings();
        Ok(())
    }

    pub(super) fn save_theme_settings(&mut self) {
        if let Err(e) = self.look.settings.save() {
            self.status_notice = Some(format!("The theme settings could not be saved: {e}"));
        }
    }

    pub(super) fn reload_library(&mut self) {
        self.look.library = Rc::new(library::all());
        self.look.project = None;
    }

    /// A look that is in no theme of the library is put there before something replaces it.
    pub(super) fn keep_unsaved_look(&mut self) {
        let now = &self.look.saved;
        let same = |t: &library::Theme| t.doc.tokens == now.tokens && t.doc.backgrounds == now.backgrounds && t.doc.generated == now.generated;
        if now.is_plain() || self.look.library.iter().any(same) {
            return;
        }
        let mut doc = (**now).clone();
        let name = if doc.name.is_empty() { "My theme" } else { &doc.name };
        doc.name = library::free_name(name, &self.look.library);
        if library::add(&doc).is_ok() {
            self.status_notice = Some(format!("Your look was kept in the library as “{}”.", doc.name));
            self.reload_library();
        }
    }

    /// Back to the look mu comes with, in one action. The old look stays in the library.
    pub(super) fn reset_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.studio = None;
        self.keep_unsaved_look();
        let keep = (self.config.appearance.show_provider_logos, self.config.appearance.high_refresh_120hz);
        let mut plain = AppearanceSettings::default();
        (plain.show_provider_logos, plain.high_refresh_120hz) = keep;
        let key = self.project_key();
        self.look.settings.projects.remove(&key);
        match self.save_look(Rc::new(ThemeDocument::of(&plain)), None) {
            Ok(()) => {
                let kept = self.status_notice.take().map(|n| format!(" {n}")).unwrap_or_default();
                self.status_notice = Some(format!("mu shows its standard look again.{kept}"));
            }
            Err(e) => {
                // Even with a full disk the screen must be readable now.
                self.look.bypass = true;
                self.status_notice = Some(e);
            }
        }
        self.sync_appearance_inputs(window, cx);
        cx.notify();
    }

    /// The settings row that names the theme and leads to the Studio.
    pub(super) fn render_look_row(
        &self,
        p: &crate::ui::palette::OledPalette,
        title: impl IntoElement,
        desc: impl IntoElement,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let look = &self.look;
        let plain = !look.on() || look.saved.is_plain();
        let name = match look.settings.current.as_ref().and_then(|id| look.library.iter().find(|t| t.id == *id)) {
            _ if plain => "Standard look".to_string(),
            Some(t) => t.doc.name.clone(),
            None if look.saved.name.is_empty() => "Your own".into(),
            None => look.saved.name.clone(),
        };
        let button = |id: &'static str, label: &'static str| {
            crate::ui::a11y::a11y_button(div().id(id), p.signal, label, interactive)
                .flex_shrink_0()
                .px(px(10.))
                .py(px(5.))
                .rounded(crate::ui::palette::corner(6.))
                .bg(p.bg_2)
                .border_1()
                .border_color(p.line_strong)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .text_size(theme::ts(11.5))
                .font_medium()
                .text_color(p.ink_1)
                .child(label)
        };
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .pb_3()
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().text_size(theme::ts(13.)).text_color(p.ink_1).child(title))
                    .child(div().text_size(theme::ts(12.)).text_color(p.ink_3).child(desc))
                    .child(div().text_size(theme::ts(12.)).text_color(p.ink_2).child(format!("On now: {name}")))
                    .children(look.problem.clone().map(|t| div().text_size(theme::ts(12.)).text_color(p.warn_fg).child(t))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(look.bypass && !look.saved.is_plain(), |d| {
                        d.child(button("my-theme-again-btn", "Show my theme").on_click(cx.listener(|this, _, window, cx| {
                            let (doc, current) = (this.look.saved.clone(), this.look.settings.current.clone());
                            if let Err(e) = this.save_look(doc, current) {
                                this.status_notice = Some(e);
                            }
                            this.sync_appearance_inputs(window, cx);
                            cx.notify();
                        })))
                    })
                    .when(!plain, |d| {
                        d.child(button("standard-look-btn", "Use standard look").on_click(cx.listener(|this, _, window, cx| this.reset_look(window, cx))))
                    })
                    .child(button("open-theme-studio-btn", "Open Theme Studio").on_click(cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.open_theme_studio(window, cx);
                    }))),
            )
    }

    /// The fields of the settings page show what is on.
    pub(super) fn sync_appearance_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (hex, font) = (self.config.appearance.accent_hex.clone(), self.config.appearance.code_font.clone());
        self.accent_hex_input.update(cx, |s, cx| s.set_value(hex, window, cx));
        self.code_font_input.update(cx, |s, cx| s.set_value(font, window, cx));
        if self.config.appearance.panel_bg_hex.is_none() {
            self.panel_color.reset(window, cx);
        }
    }

    /// Whether the picture of a place still has to be drawn, for the Studio's note.
    pub(super) fn is_painting(&self) -> bool {
        self.look.jobs.values().any(|j| j.running)
    }

    /// Pictures nothing uses any more, deleted when mu closes the Studio.
    pub(super) fn sweep_pictures(&self) {
        let recent = self.studio.as_ref().map(|s| s.shown().clone());
        let also: Vec<&ThemeDocument> = std::iter::once(&*self.look.saved).chain(recent.as_deref()).collect();
        theme::assets::sweep(&library::pictures_in_use(&also));
    }
}

/// The five colors of the first picture in a theme, for "colors from the picture".
pub(super) fn picture_of(doc: &ThemeDocument, place: Place) -> Option<String> {
    let of = |p: Place| doc.backgrounds.get(&p).filter(|b| b.paint == Paint::Picture).and_then(|b| b.picture.clone());
    of(place).or_else(|| of(Place::App))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_replaces_only_what_it_sets() {
        let look = AppearanceSettings::default();
        let mut doc = ThemeDocument::of(&look);
        let old = doc.foundation.clone();
        let accent = Token(Area::App, Role::Accent);
        let text = Token(Area::App, Role::Text);
        for t in [accent, text] {
            doc.tokens.insert(t, Value::Color(Color::rgb(0x112233)));
        }
        let new = Foundation::of(&AppearanceSettings { accent_hex: "#00FF00".into(), ..look });
        drop_replaced(&mut doc, &old, &new);
        assert!(!doc.tokens.contains_key(&accent) && doc.tokens.contains_key(&text));
        assert_eq!(doc.foundation, new);
    }
}
