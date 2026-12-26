//! The Bots window, opened from the sidebar: the desktop helpers, their looks and their standing instructions.

use std::time::{Duration, Instant};

use super::*;
use crate::bots::{self, Bot, BotsConfig, sprite};
use crate::ui::agent_setup::{ModelPickerEntry, ModelProviderFilter, filter_agent_setup_models};

pub(super) struct BotsUi {
    pub(super) open: bool,
    pub(super) overlay: crate::ui::fluid_overlay::FluidOverlayState<()>,
    focus: FocusHandle,
    pub(super) cfg: BotsConfig,
    editing: Option<String>,
    name: Entity<InputState>,
    notes: Entity<InputState>,
    /// "Remove" was pressed once; the next press does it.
    removing: bool,
    /// The open model list, by provider.
    models: Option<ModelProviderFilter>,
    search: Entity<InputState>,
    /// Since when the sidebar faces move, once something keeps them moving.
    awake: std::cell::Cell<Option<Instant>>,
}

const NAMES: [&str; 5] = ["Neko", "Biscuit", "Smoke", "Domino", "Latte"];

impl BotsUi {
    pub(super) fn new(window: &mut Window, cx: &mut Context<MuApp>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search, or type any model ID"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            open: false,
            overlay: crate::ui::fluid_overlay::FluidOverlayState::new(),
            focus: cx.focus_handle(),
            removing: false,
            models: None,
            search,
            awake: Default::default(),
            cfg: bots::load_config(),
            editing: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Name")),
            notes: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Never restart mu while a video is rendering")),
        }
    }

    /// What the sidebar row shows.
    pub(super) fn sign(&self, h: &mut super::cached_views::SigHasher) {
        h.bool(self.cfg.on);
        for b in &self.cfg.bots {
            h.str(&b.coat);
            h.str(&b.name);
            h.bool(b.pinned);
        }
    }
}

/// The cat's face as small squares, runs of one colour drawn as one.
/// A square is a whole number of screen pixels, or thin gaps show between the rows.
/// The two empty rows below lift it: the ears are thin, so the head looks low when centred.
fn face(coat: &str, unit: f32, scale: f32) -> AnyElement {
    face_at(coat, unit, scale, ("idle", 0))
}

fn face_at(coat: &str, unit: f32, scale: f32, (anim, frame): (&str, usize)) -> AnyElement {
    use crate::ui::pixels;
    let (top, rows) = sprite::CAT.face(anim, frame);
    // Breathing in and out moves the head by one square.
    let rows = rows.iter().enumerate().map(|(y, row)| (y + top - sprite::HEAD_TOP, &row[..]));
    pixels::draw(rows, (20, 18), pixels::whole(unit, scale), |c| sprite::colour(coat, c)).into_any_element()
}

impl MuApp {
    /// A face in the sidebar. While the bots are on it breathes, blinks, yawns and washes, on the live layer,
    /// so the window is only touched when the picture changes.
    fn live_face(&self, nth: usize, b: &Bot, unit: f32, scale: f32, cx: &mut Context<Self>) -> AnyElement {
        if !self.bots.cfg.on || !self.media_moves() {
            return face(&b.coat, unit, scale);
        }
        let since = self.bots.awake.get().unwrap_or_else(|| {
            let since = Instant::now();
            self.bots.awake.set(Some(since));
            cx.spawn(async move |weak, cx| {
                loop {
                    let next = weak.update(cx, |this, cx| {
                        let moving = this.bots.cfg.on && this.media_moves();
                        if !moving {
                            this.bots.awake.set(None);
                            return None;
                        }
                        // Under an open window the faces rest.
                        if !crate::ui::live_layer::is_inline() {
                            crate::ui::live_layer::tick_live_layer(cx);
                        }
                        (0..this.bots.cfg.bots.len()).map(|n| sprite::at_rest(since.elapsed(), n).1).min()
                    });
                    let Ok(Some(next)) = next else { break };
                    cx.background_executor().timer(next.max(Duration::from_millis(30))).await;
                }
            })
            .detach();
            since
        });
        let coat = b.coat.clone();
        let size = (unit * scale).round().max(1.) / scale;
        div()
            .flex_shrink_0()
            .w(px(20. * size))
            .h(px(18. * size))
            .child(crate::ui::live_layer::above_live(SharedString::from(format!("bot-face-{}", b.id)), move || {
                face_at(&coat, unit, scale, sprite::at_rest(since.elapsed(), nth).0)
            }))
            .into_any_element()
    }

    /// Saves the list and lets the running bots follow it.
    pub(super) fn bots_changed(&mut self, cx: &mut Context<Self>) {
        bots::save_config(&self.bots.cfg);
        Self::apply_bots(cx.weak_entity(), self.bots.cfg.on, cx);
        cx.notify();
    }

    pub(super) fn open_bots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        self.bots.open = true;
        window.focus(&self.bots.focus, cx);
        cx.notify();
    }

    /// Keeps what was typed: closing the window is not a way to lose it.
    pub(super) fn close_bots(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.bots.open) && self.bots.editing.is_some() {
            self.finish_bot(cx);
        }
    }

    /// Opens a bot's chat beside its cat.
    fn talk_to_bot(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bots.cfg.on {
            return self.open_bots(window, cx);
        }
        cx.spawn(async move |weak, cx| {
            let ok = cx
                .background_executor()
                .spawn(async move {
                    bots::link::talk_to(&id) || {
                        // It may have been stopped from outside.
                        let _ = bots::apply(true);
                        std::thread::sleep(Duration::from_millis(1500));
                        bots::link::talk_to(&id)
                    }
                })
                .await;
            if !ok {
                let _ = weak.update(cx, |this, cx| {
                    this.status_notice = Some("The bots didn't start. Switch them off and on again in Bots.".into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Pinned bots, a cat and its name each, under the search. A click opens the chat.
    pub(super) fn render_bot_tiles(&self, scale: f32, p: &OledPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pinned: Vec<&Bot> = self.bots.cfg.bots.iter().filter(|b| b.pinned).collect();
        if pinned.is_empty() {
            return None;
        }
        let (on, free) = (self.bots.cfg.on, !self.has_modal_overlay_open());
        let icon = |id: &'static str, label: &'static str, path: &'static str| {
            crate::ui::a11y::a11y_button(div().id(id), p.signal, label, free)
                .size(px(26.))
                .rounded(crate::ui::palette::corner(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx))
                .child(svg().path(path).size(px(13.)).text_color(p.ink_2))
        };
        let tiles: Vec<_> = pinned.iter().enumerate().map(|(nth, b)| {
            let id = b.id.clone();
            crate::ui::a11y::a11y_button(div().id(SharedString::from(format!("bot-tile-{}", b.id))), p.signal, format!("Talk to {}", b.name), free)
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .group("bot-tile")
                .when(!on, |d| {
                    d.tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Bots are off. Click to open Bots and switch them on.").build(window, cx)
                    })
                })
                .on_click(cx.listener(move |this, _, window, cx| this.talk_to_bot(id.clone(), window, cx)))
                .child(
                    div()
                        .w_full()
                        .h(px(42.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().when(!on, |d| d.opacity(0.45)).child(self.live_face(nth, b, 1.6, scale, cx))),
                )
                .child(div().max_w_full().truncate().text_size(self.fs(11.)).text_color(p.ink_2).group_hover("bot-tile", |s| s.text_color(p.ink_1)).child(b.name.clone()))
        }).collect();
        Some(
            div()
                .flex_shrink_0()
                .px_2p5()
                .pb_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .pl(px(8.))
                        .flex()
                        .items_center()
                        .child(crate::ui::primitives::section_label(p, "BOTS").text_size(self.fs(10.5)))
                        .child(div().flex_1())
                        .child(icon("bots-manage", "Manage bots", "icons/sliders.svg").on_click(cx.listener(|this, _, window, cx| this.open_bots(window, cx))))
                        .when(on && self.bots.cfg.bots.len() < NAMES.len(), |d| {
                            d.child(icon("bots-new", "Add a bot", "icons/plus.svg").on_click(cx.listener(|this, _, window, cx| {
                                this.open_bots(window, cx);
                                if this.bots.open {
                                    this.add_bot(window, cx);
                                }
                            })))
                        }),
                )
                .child(div().grid().grid_cols(pinned.len().max(4) as u16).gap(px(6.)).children(tiles))
                .into_any_element(),
        )
    }

    /// The way in while no bot is pinned: every bot's face, faded while they are off.
    pub(super) fn render_bots_row(&self, scale: f32, p: &OledPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.bots.cfg.bots.iter().any(|b| b.pinned) {
            return None;
        }
        let on = self.bots.cfg.on;
        let row = div()
            .border_t_1()
            .border_color(p.line)
            .px_2p5()
            .py_1()
            .child(
                crate::ui::a11y::a11y_button(div().id("open-bots"), p.signal, if on { "Bots, on" } else { "Bots, off" }, !self.has_modal_overlay_open())
                    .h(px(34.))
                    .px(px(8.))
                    .rounded(crate::ui::palette::corner(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(|this, _, window, cx| this.open_bots(window, cx)))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .when(!on, |d| d.opacity(0.45))
                            .children(self.bots.cfg.bots.iter().enumerate().map(|(nth, b)| self.live_face(nth, b, 1., scale, cx))),
                    )
                    .when(!on, |d| {
                        d.tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Bots are off. Click to open Bots and switch them on.").build(window, cx)
                        })
                    })
                    .child(crate::ui::primitives::section_label(p, "BOTS").text_size(self.fs(10.5))),
            );
        Some(row.into_any_element())
    }

    pub(super) fn render_bots_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Dialogs);
        let vis = self.bots.overlay.last_visuals();
        if !vis.visible {
            return None;
        }
        let p = self.palette();
        let mut dim = p.backdrop;
        dim.a *= vis.backdrop_opacity_scale;
        let on = vis.interactive;
        let close = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            cx.stop_propagation();
            this.close_overlays_with_window(window, cx);
        };
        Some(
            div()
                .id("bots-backdrop")
                .absolute()
                .inset_0()
                .bg(dim)
                .p(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .when(on, |d| d.occlude().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| close(this, window, cx))))
                .child(
                    div()
                        .id("bots-window")
                        .when(on, |d| d.track_focus(&self.bots.focus).tab_stop(false).tab_group())
                        .role(Role::Dialog)
                        .aria_label("Bots")
                        .relative()
                        .top(px(vis.slide_y_px))
                        .opacity(vis.opacity)
                        .w_full()
                        .max_w(px(680.))
                        .max_h_full()
                        .rounded(crate::ui::palette::corner(12.))
                        .bg(p.bg_1)
                        .border_1()
                        .border_color(p.line_strong)
                        .relative()
                        .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Dialogs))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_4()
                                .py_2p5()
                                .border_b_1()
                                .border_color(p.line)
                                .flex()
                                .items_center()
                                .child(div().flex_1().text_size(self.fs(14.)).font_semibold().text_color(p.ink_1).child("Bots"))
                                .child(self.map_button("bots-close".into(), "Close", on, &p).on_click(cx.listener(move |this, _, window, cx| close(this, window, cx)))),
                        )
                        .child(div().id("bots-body").min_h_0().overflow_y_scroll().p_4().child(self.render_bots(on, window.scale_factor(), &p, cx))),
                )
                .into_any_element(),
        )
    }

    fn edit_bot(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.bots.cfg.bots.iter().find(|b| b.id == id).cloned() else { return };
        self.bots.name.update(cx, |s, cx| s.set_value(b.name, window, cx));
        self.bots.notes.update(cx, |s, cx| s.set_value(b.instructions, window, cx));
        self.bots.models = None;
        self.bots.removing = false;
        self.bots.editing = Some(b.id);
        cx.notify();
    }

    fn finish_bot(&mut self, cx: &mut Context<Self>) {
        let (name, notes) = (self.bots.name.read(cx).value().trim().to_string(), self.bots.notes.read(cx).value().trim().to_string());
        if let Some(b) = self.bots.editing.take().and_then(|id| self.bots.cfg.bots.iter_mut().find(|b| b.id == id)) {
            if !name.is_empty() {
                b.name = name.chars().take(24).collect();
            }
            b.instructions = notes;
        }
        self.bots_changed(cx);
    }

    fn add_bot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bots.editing.is_some() {
            self.finish_bot(cx);
        }
        let n = self.bots.cfg.bots.len();
        let coat = sprite::COATS.iter().find(|c| !self.bots.cfg.bots.iter().any(|b| b.coat == c.0)).unwrap_or(&sprite::COATS[n % sprite::COATS.len()]).0;
        let bot = Bot { id: Uuid::new_v4().to_string(), name: NAMES[n % NAMES.len()].into(), coat: coat.into(), ..Default::default() };
        let id = bot.id.clone();
        self.bots.cfg.bots.push(bot);
        self.bots_changed(cx);
        self.edit_bot(&id, window, cx);
    }

    /// Everything mu can run, plus whatever ID is typed.
    fn render_bot_models(&self, b: &Bot, filter: ModelProviderFilter, interactive: bool, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let query = self.bots.search.read(cx).value().to_string();
        let found = filter_agent_setup_models(&self.provider_catalog.models, filter, &query, &b.model.cli_model_id, true, b.model.provider);
        let chips = ModelProviderFilter::all_options().map(|f| {
            let active = f == filter;
            crate::ui::a11y::a11y_button(div().id(SharedString::from(format!("bot-models-{}", f.label()))), p.signal, format!("Show {}", f.label()), interactive)
                .aria_selected(active)
                .px(px(8.))
                .py(px(4.))
                .rounded(crate::ui::palette::corner(6.))
                .when(active, |d| d.bg(p.hover))
                .cursor_pointer()
                .text_size(crate::ui::theme::ts(12.))
                .text_color(if active { p.ink_1 } else { p.ink_3 })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.bots.models = Some(f);
                    cx.notify();
                }))
                .child(f.label())
        });
        let rows = found.entries.into_iter().enumerate().map(|(i, entry)| {
            let (name, id) = match &entry {
                ModelPickerEntry::Catalog(m) => (m.display_name.clone(), m.effective_pi_model().to_string()),
                ModelPickerEntry::CustomId { id, .. } => (format!("Use “{id}”"), "typed ID".into()),
            };
            let active = matches!(&entry, ModelPickerEntry::Catalog(m) if m.cli_model_id == b.model.cli_model_id);
            let (bot, provider) = (b.id.clone(), entry.provider());
            // "openrouter/…" belongs to none of the three.
            let foreign = matches!(&entry, ModelPickerEntry::CustomId { id, .. } if id.contains('/'));
            crate::ui::a11y::a11y_button(div().id(("bot-model-row", i)), p.signal, name.clone(), interactive)
                .aria_selected(active)
                .flex()
                .items_center()
                .gap_2()
                .px(px(8.))
                .py(px(6.))
                .rounded(crate::ui::palette::corner(6.))
                .when(active, |d| d.bg(p.hover))
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let model = match entry.clone() {
                        ModelPickerEntry::Catalog(m) => m,
                        ModelPickerEntry::CustomId { id, provider } => ModelSpec::custom(id, provider),
                    };
                    if let Some(b) = this.bots.cfg.bots.iter_mut().find(|b| b.id == bot) {
                        b.model = model;
                    }
                    this.bots.models = None;
                    this.bots_changed(cx);
                }))
                .when(!foreign, |d| d.child(self.render_provider_icon(provider, 12.)))
                .child(div().text_size(crate::ui::theme::ts(12.5)).text_color(p.ink_1).child(name))
                .child(div().flex_1().min_w_0().truncate().text_size(crate::ui::theme::ts(11.5)).text_color(p.ink_3).child(id))
        });
        div()
            .ml(px(100.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap_2()
            .rounded(crate::ui::palette::corner(8.))
            .border_1()
            .border_color(p.line)
            .bg(p.bg_0)
            .child(self.render_dialog_input(&self.bots.search, interactive, false, true, p, cx))
            .child(div().flex().gap_1().children(chips))
            .child(div().id("bot-model-list").h(px(200.)).overflow_y_scroll().flex().flex_col().children(rows))
            .into_any_element()
    }

    fn render_bots(&self, interactive: bool, scale: f32, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let on = self.bots.cfg.on;
        let button = |id: SharedString, label: &'static str, main: bool| {
            crate::ui::a11y::a11y_button(div().id(id), p.signal, label, interactive)
                .px(px(10.))
                .py(px(5.))
                .rounded(crate::ui::palette::corner(6.))
                .border_1()
                .border_color(if main { p.ink_1 } else { p.line_strong })
                .bg(if main { p.ink_1 } else { p.bg_1 })
                .cursor_pointer()
                .child(div().text_size(crate::ui::theme::ts(12.)).font_medium().text_color(if main { p.bg_0 } else { p.ink_1 }).child(label))
        };
        let mut list = div().flex().flex_col().gap_2();
        for b in self.bots.cfg.bots.iter().filter(|_| on) {
            let id = b.id.clone();
            let open = self.bots.editing.as_deref() == Some(&b.id);
            let model = &b.model.display_name;
            let (edit, gone, pin) = (id.clone(), id.clone(), id.clone());
            let head = div()
                .flex()
                .items_center()
                .gap_3()
                .child(face(&b.coat, 2., scale))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(crate::ui::theme::ts(13.)).font_medium().text_color(p.ink_1).truncate().child(b.name.clone()))
                        .child(div().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_3).truncate().child(if b.instructions.is_empty() {
                            format!("Thinks with {model}")
                        } else {
                            format!("Thinks with {model} · {}", b.instructions)
                        })),
                )
                .when(!open, |d| {
                    let label = if b.pinned { "Unpin" } else { "Pin to sidebar" };
                    d.child(button(format!("bot-pin-{id}").into(), label, false).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(b) = this.bots.cfg.bots.iter_mut().find(|b| b.id == pin) {
                            b.pinned = !b.pinned;
                        }
                        this.bots_changed(cx);
                    })))
                    .child(button(format!("bot-edit-{id}").into(), "Edit", false).on_click(cx.listener(move |this, _, window, cx| this.edit_bot(&edit, window, cx))))
                });
            let mut card = div().flex().flex_col().gap_3().p_3().rounded(crate::ui::palette::corner(8.)).border_1().border_color(p.line).bg(p.bg_1).child(head);
            if open {
                let label = |t: &'static str| div().w(px(92.)).flex_shrink_0().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_2).child(t);
                let line = || div().flex().items_center().gap_2();
                let list = self.bots.models.map(|filter| self.render_bot_models(b, filter, interactive, p, cx));
                let coats = sprite::COATS.iter().map(|(coat, name, _)| {
                    let (id, active) = (id.clone(), b.coat == *coat);
                    crate::ui::a11y::a11y_button(div().id(SharedString::from(format!("bot-coat-{coat}"))), p.signal, *name, interactive)
                        .aria_selected(active)
                        .p(px(6.))
                        .rounded(crate::ui::palette::corner(6.))
                        .border_1()
                        .border_color(if active { p.ink_1 } else { p.line })
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(b) = this.bots.cfg.bots.iter_mut().find(|b| b.id == id) {
                                b.coat = coat.to_string();
                            }
                            this.bots_changed(cx);
                        }))
                        .child(face(coat, 1.5, scale))
                });
                let choice = |id: String, name: SharedString, active: bool| {
                    crate::ui::a11y::a11y_button(div().id(SharedString::from(id)), p.signal, name.clone(), interactive)
                        .aria_selected(active)
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(crate::ui::palette::corner(6.))
                        .border_1()
                        .border_color(if active { p.ink_1 } else { p.line })
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .text_size(crate::ui::theme::ts(12.))
                        .text_color(if active { p.ink_1 } else { p.ink_2 })
                };
                let efforts = EffortLevel::all().map(|e| {
                    let id = id.clone();
                    choice(format!("bot-effort-{}", e.cli_value()), e.label().into(), b.effort == e)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(b) = this.bots.cfg.bots.iter_mut().find(|b| b.id == id) {
                                b.effort = e;
                            }
                            this.bots_changed(cx);
                        }))
                        .child(e.label())
                });
                let chosen = choice("bot-model".into(), format!("Model: {model}. Change").into(), self.bots.models.is_some())
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.bots.models = if this.bots.models.is_some() { None } else { Some(ModelProviderFilter::All) };
                        this.bots.search.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    }))
                    .when(!b.model.cli_model_id.contains('/'), |d| d.child(self.render_provider_icon(b.model.provider, 12.)))
                    .child(model.clone())
                    .child(div().text_color(p.ink_3).child(if self.bots.models.is_some() { "Close" } else { "Change" }));
                card = card
                    .child(line().child(label("Name")).child(div().w(px(200.)).child(self.render_dialog_input(&self.bots.name, interactive, false, true, p, cx))))
                    .child(line().child(label("Coat")).children(coats))
                    .child(line().child(label("Model")).child(chosen))
                    .children(list)
                    .child(line().child(label("Effort")).children(efforts))
                    .child(line().child(label("Always follow")).child(div().flex_1().child(self.render_dialog_input(&self.bots.notes, interactive, false, true, p, cx))))
                    .child(
                        line()
                            .child(button("bot-done".into(), "Done", true).on_click(cx.listener(|this, _, _, cx| this.finish_bot(cx))))
                            .when(self.bots.cfg.bots.len() > 1, |d| {
                                let label = if self.bots.removing { "Remove for good? Its jobs stop" } else { "Remove this bot" };
                                d.child(div().flex_1()).child(choice("bot-remove".into(), label.into(), false).when(self.bots.removing, |d| d.border_color(p.diff_del_fg).text_color(p.diff_del_fg)).child(label).on_click(cx.listener(move |this, _, _, cx| {
                                    if !std::mem::replace(&mut this.bots.removing, true) {
                                        return cx.notify();
                                    }
                                    this.bots.editing = None;
                                    this.bots.cfg.bots.retain(|b| b.id != gone);
                                    this.bots_changed(cx);
                                })))
                            }),
                    );
            }
            list = list.child(card);
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().text_size(crate::ui::theme::ts(13.)).text_color(p.ink_1).child("Show on the desktop"))
                            .child(div().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_3).child(
                                "Your bots sit on the desktop and keep watch, even while mu is closed or restarting. Click one and say what should happen when something finishes: restart mu, continue a session, put the PC to sleep. You see the steps before anything starts. They start with Windows.",
                            )),
                    )
                    .child(self.render_toggle_switch(
                        "set-bots",
                        "Show bots on the desktop",
                        on,
                        cx.listener(|this, _, _, cx| {
                            this.bots.cfg.on = !this.bots.cfg.on;
                            this.bots_changed(cx);
                        }),
                    )),
            )
            .child(list)
            .when(on && self.bots.cfg.bots.len() < NAMES.len(), |d| {
                d.child(div().flex().child(button("bot-add".into(), "Add a bot", false).on_click(cx.listener(|this, _, window, cx| this.add_bot(window, cx)))))
            })
            .into_any_element()
    }
}
