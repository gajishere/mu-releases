//! Independently cached GPUI sub-views for `MuApp`.
//!
//! Breaking `MuApp`'s monolithic render tree into cached sub-views (`TopBarView`,
//! `TranscriptPaneView`, `ComposerInputView`, `LeftRailView`, `RightSidebarView`) allows GPUI's
//! `.cached_with_key(...)` + chained `ScenePrefix` replay to skip rendering, layout, shaping, and
//! painting for every clean region of the window:
//! - Keystrokes & caret blinks only paint `BottomDock`/`ComposerInputView` while `TopBar` and
//!   `TranscriptPane` replay via chained `ScenePrefix` memcpy (~12 µs).
//! - Streaming deltas and transcript scrolls replay `TopBar`, `LeftRail`, `RightSidebar`, and
//!   `ComposerInputView` from cache.
//! - Hover, drag-selection, inline text inputs, modals, and screen-reader accessibility (`a11y`)
//!   always invalidate the affected region immediately with zero frame lag.

use std::cell::RefCell;

use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, Render, Styled, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
    component::{
        input::{MoveDown, MoveUp, Textarea},
        scroll::{Scrollbar, ScrollbarMode},
    },
};

use crate::model::FlightEntry;
use crate::ui::fluid_controls::SHELL_SESSION_SWITCH_FLUID_MS;
use crate::ui::layout::{DockedRailSlideGeometry, ResponsivePanePlan};
use crate::ui::live_layer::{self, pulse_oneshot_fade_slide, scene_pulse};
use crate::ui::transcript_nav::VirtualTranscriptPlan;

use super::MuApp;

/// Fast FNV-1a 64-bit hasher for deterministic cache-tag computation (<5 µs/frame).
pub(super) struct SigHasher(u64);

impl SigHasher {
    #[inline]
    pub(super) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    #[inline]
    pub(super) fn u64(&mut self, v: u64) {
        self.0 ^= v;
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
    }

    #[inline]
    pub(super) fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    #[inline]
    pub(super) fn bool(&mut self, v: bool) {
        self.u64(v as u64);
    }

    #[inline]
    pub(super) fn f32(&mut self, v: f32) {
        self.u64(v.to_bits() as u64);
    }

    #[inline]
    pub(super) fn str(&mut self, s: &str) {
        self.usize(s.len());
        for &b in s.as_bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    #[inline]
    pub(super) fn finish(self) -> u64 {
        self.0
    }
}

/// Per-frame layout parameters computed once in `MuApp::render` and read by any cached sub-view
/// that actually needs to re-render on the current frame.
#[derive(Clone)]
pub(super) struct CachedFrameCtx {
    pub(super) pane_plan: ResponsivePanePlan,
    pub(super) inspector_w: f32,
    pub(super) rail_slide: DockedRailSlideGeometry,
    pub(super) content_left_pad: f32,
    pub(super) content_right_pad: f32,
    pub(super) locked_column_w: Option<f32>,
    pub(super) locked_column_margin_left: Option<f32>,
    pub(super) switch_scene_start: Option<f32>,
    pub(super) transcript_plan: Option<VirtualTranscriptPlan>,
    pub(super) research_stage_w: Option<f32>,
    pub(super) composer_target_h: f32,
    pub(super) composer_input_sig: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverRegion {
    None,
    TopBar,
    LeftRail,
    RightSidebar,
    Center,
}

/// Bundle of cached sub-view entities owned by `MuApp`.
pub(super) struct CachedSubViews {
    pub(super) top_bar: Entity<TopBarView>,
    pub(super) transcript_pane: Entity<TranscriptPaneView>,
    pub(super) transcript_scrollbar: Entity<TranscriptScrollbarView>,
    pub(super) composer_input: Entity<ComposerInputView>,
    pub(super) left_rail: Entity<LeftRailView>,
    pub(super) right_sidebar: Entity<RightSidebarView>,
    pub(super) frame_ctx: RefCell<Option<CachedFrameCtx>>,
    transcript_external_gen: u64,
    frame_tick: u64,
    last_mouse_pos: Option<Point<Pixels>>,
    last_hover_region: HoverRegion,
    top_bar_hover_gen: u64,
    left_rail_hover_gen: u64,
    right_sidebar_hover_gen: u64,
    transcript_hover_gen: u64,
    /// Bumped by clicks and command keys: whatever they changed shows at once, also when a
    /// `compute_*_sig` does not list the field.
    input_gen: u64,
}

impl CachedSubViews {
    pub(super) fn new(
        app: WeakEntity<MuApp>,
        composer_input_entity: &Entity<gpui_kit::component::input::TextareaState>,
        cx: &mut Context<MuApp>,
    ) -> Self {
        let top_bar = cx.new(|_| TopBarView { app: app.clone() });
        let transcript_pane = cx.new(|_| TranscriptPaneView { app: app.clone() });
        let transcript_scrollbar = cx.new(|_| TranscriptScrollbarView { app: app.clone() });
        let left_rail = cx.new(|_| LeftRailView { app: app.clone() });
        let right_sidebar = cx.new(|_| RightSidebarView { app: app.clone() });
        let composer_input = cx.new(|cx| {
            let sub = cx.observe(composer_input_entity, |_, _, cx| cx.notify());
            ComposerInputView {
                app,
                _sub: sub,
            }
        });
        live_layer::register_isolated_text_field(
            composer_input_entity.entity_id(),
            composer_input.entity_id(),
        );
        Self {
            top_bar,
            transcript_pane,
            transcript_scrollbar,
            composer_input,
            left_rail,
            right_sidebar,
            frame_ctx: RefCell::new(None),
            transcript_external_gen: 0,
            frame_tick: 0,
            last_mouse_pos: None,
            last_hover_region: HoverRegion::None,
            top_bar_hover_gen: 0,
            left_rail_hover_gen: 0,
            right_sidebar_hover_gen: 0,
            transcript_hover_gen: 0,
            input_gen: 0,
        }
    }

    pub(super) fn note_input(&mut self) {
        self.input_gen = self.input_gen.wrapping_add(1);
    }

    /// Keys that can change more than the text field they are typed into.
    pub(super) fn is_command_key(k: &gpui_kit::Keystroke) -> bool {
        k.modifiers.control || k.modifiers.alt || k.modifiers.platform || k.key.chars().count() > 1 && k.key != "backspace"
    }

    #[allow(dead_code)]
    pub(super) fn bump_transcript(&mut self) {
        self.transcript_external_gen = self.transcript_external_gen.wrapping_add(1);
    }

    pub(super) fn advance_frame_tick(&mut self) -> u64 {
        self.frame_tick = self.frame_tick.wrapping_add(1);
        self.frame_tick
    }

    /// Updates per-region hover generations ONLY when the pointer actually moved, so stationary
    /// keyboard/scroll/streaming frames keep 100% cache hits while hovered chrome stays live.
    pub(super) fn track_pointer(
        &mut self,
        mouse_pos: Point<Pixels>,
        viewport_w: f32,
        rail_clip_w: f32,
        inspector_w: f32,
        inspector_visible: bool,
    ) {
        if self.last_mouse_pos == Some(mouse_pos) {
            return;
        }
        self.last_mouse_pos = Some(mouse_pos);
        let mx: f32 = mouse_pos.x.into();
        let my: f32 = mouse_pos.y.into();
        let next = if my <= 44.0 {
            HoverRegion::TopBar
        } else if rail_clip_w > 1.0 && mx <= rail_clip_w + 16.0 {
            HoverRegion::LeftRail
        } else if inspector_visible && inspector_w > 1.0 && mx >= viewport_w - inspector_w - 24.0 {
            HoverRegion::RightSidebar
        } else {
            HoverRegion::Center
        };
        let bump = |region: HoverRegion, this: &mut Self| match region {
            HoverRegion::None => {}
            HoverRegion::TopBar => this.top_bar_hover_gen = this.top_bar_hover_gen.wrapping_add(1),
            HoverRegion::LeftRail => {
                this.left_rail_hover_gen = this.left_rail_hover_gen.wrapping_add(1);
            }
            HoverRegion::RightSidebar => {
                this.right_sidebar_hover_gen = this.right_sidebar_hover_gen.wrapping_add(1);
            }
            HoverRegion::Center => {
                this.transcript_hover_gen = this.transcript_hover_gen.wrapping_add(1);
            }
        };
        if next != self.last_hover_region {
            bump(self.last_hover_region, self);
            self.last_hover_region = next;
        }
        bump(next, self);
    }
}

pub(super) struct TopBarView {
    app: WeakEntity<MuApp>,
}

impl Render for TopBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::perf_bench::note_top_bar_render();
        live_layer::begin_view_redraw(cx.entity_id());
        let Some(app) = self.app.upgrade() else {
            return div().size_full().into_any_element();
        };
        app.update(cx, |this, cx| {
            this.sample_in();
            let el = (|| {
                let Some(pane_plan) = this
                    .cached_views
                    .frame_ctx
                    .borrow()
                    .as_ref()
                    .map(|f| f.pane_plan)
                else {
                    return div().size_full().into_any_element();
                };
                this.render_top_bar(window, &pane_plan, cx).into_any_element()
            })();
            this.sample_out();
            el
        })
    }
}

pub(super) struct TranscriptPaneView {
    app: WeakEntity<MuApp>,
}

impl Render for TranscriptPaneView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::perf_bench::note_transcript_render();
        live_layer::begin_view_redraw(cx.entity_id());
        let Some(app) = self.app.upgrade() else {
            return div().size_full().into_any_element();
        };
        app.update(cx, |this, cx| {
            this.sample_in();
            let el = (|| {
                this.begin_approval_card_redraw();
                let Some(fctx) = this.cached_views.frame_ctx.borrow().clone() else {
                    return div().size_full().into_any_element();
                };
                let Some(plan) = fctx.transcript_plan.as_ref() else {
                    return div().size_full().into_any_element();
                };
                let research_stage = fctx.research_stage_w.map(|stage_w| {
                    this.render_research_stage(
                        stage_w,
                        fctx.content_left_pad,
                        fctx.content_right_pad,
                        cx,
                    )
                });
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .when_some(
                        this.render_find_bar(cx).filter(|_| research_stage.is_none()),
                        |d, el| d.child(el),
                    )
                    .child(if let Some(stage) = research_stage {
                        stage
                    } else {
                        let transcript_container = div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .flex_col()
                            .children(crate::ui::theme::backdrop(crate::ui::theme::document::Place::Chat))
                            .child(this.render_flight_log(
                                fctx.inspector_w,
                                &fctx.pane_plan,
                                plan,
                                fctx.locked_column_w,
                                fctx.locked_column_margin_left,
                                cx,
                            ))
                            .when_some(
                                this.render_message_rail(
                                    fctx.pane_plan.compact_viewport,
                                    fctx.content_left_pad,
                                    fctx.content_right_pad,
                                    cx,
                                ),
                                |d, el| d.child(el),
                            )
                            .when_some(
                                this.render_transcript_jump_controls(
                                    fctx.content_left_pad,
                                    fctx.content_right_pad,
                                    cx,
                                ),
                                |d, el| d.child(el),
                            );
                        if let Some(start_secs) = fctx.switch_scene_start {
                            scene_pulse(
                                pulse_oneshot_fade_slide(
                                    start_secs,
                                    SHELL_SESSION_SWITCH_FLUID_MS as u64,
                                    0.15,
                                    6.0,
                                ),
                                transcript_container,
                            )
                        } else {
                            transcript_container.into_any_element()
                        }
                    })
                    .into_any_element()
            })();
            this.sample_out();
            el
        })
    }
}

/// Isolated overlay view hosting the transcript vertical scrollbar so scrollbar fade-in/out
/// animation timers (`window.request_animation_frame()` inside `Scrollbar::paint`) dirty only
/// this tiny overlay instead of re-rendering the entire `TranscriptPaneView`.
pub(super) struct TranscriptScrollbarView {
    app: WeakEntity<MuApp>,
}

impl Render for TranscriptScrollbarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div().size_full().into_any_element();
        };
        let scroll_handle = app.read(cx).flight_scroll_handle.clone();
        div()
            .size_full()
            .child(
                Scrollbar::vertical(&scroll_handle)
                    .id("flight-log-v-scrollbar")
                    .mode(ScrollbarMode::Always)
                    .viewport_from_layout(),
            )
            .into_any_element()
    }
}

pub(super) struct ComposerInputView {
    app: WeakEntity<MuApp>,
    _sub: gpui_kit::Subscription,
}

impl Render for ComposerInputView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::perf_bench::note_composer_render();
        live_layer::begin_view_redraw(cx.entity_id());
        let Some(app) = self.app.upgrade() else {
            return div().size_full().into_any_element();
        };
        app.update(cx, |this, cx| {
            let composer_target_h = this
                .cached_views
                .frame_ctx
                .borrow()
                .as_ref()
                .map_or(44.0, |f| f.composer_target_h);
            let paste_entity = cx.entity().clone();
            let textarea = crate::ui::theme::composer_text(Textarea::new(&this.composer_input)
                .appearance(false)
                .bordered(false)
                .on_paste(move |clipboard, _window, cx| {
                    paste_entity.update(cx, |this, cx| {
                        this.handle_clipboard_item_paste(clipboard, cx)
                    })
                }));
            div()
                .id("composer-input-row")
                .size_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .w_full()
                        .h(px(composer_target_h))
                        .flex_shrink_0()
                        .px_3()
                        .py_1p5()
                        .flex()
                        .flex_col()
                        .justify_end()
                        .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                            if !this.suggestions.is_open()
                                && this.composer_history_step(true, window, cx)
                            {
                                cx.stop_propagation();
                            }
                        }))
                        .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                            if !this.suggestions.is_open()
                                && this.composer_history_step(false, window, cx)
                            {
                                cx.stop_propagation();
                            }
                        }))
                        .child(div().w_full().flex_shrink_0().font_features(crate::ui::numbered_list::even_digits()).child(textarea)),
                )
                .into_any_element()
        })
    }
}

pub(super) struct LeftRailView {
    app: WeakEntity<MuApp>,
}

impl Render for LeftRailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::perf_bench::note_left_rail_render();
        live_layer::begin_view_redraw(cx.entity_id());
        let Some(app) = self.app.upgrade() else {
            return div().size_full().into_any_element();
        };
        app.update(cx, |this, cx| {
            let Some((pane_plan, rail_slide)) = this
                .cached_views
                .frame_ctx
                .borrow()
                .as_ref()
                .map(|f| (f.pane_plan, f.rail_slide))
            else {
                return div().size_full().into_any_element();
            };
            let el = this
                .render_left_rail_content(window, &pane_plan, false, Some(rail_slide), cx)
                .unwrap_or_else(|| div().size_full().into_any_element());
            let now = std::time::Instant::now();
            let motion = this.motion();
            if this.session_highlight.borrow().needs_frame(now, motion)
                || this.session_emphasis.borrow().is_animating(now, motion)
                || this.folds.borrow().is_animating(now, motion)
            {
                this.request_paced_animation_frame(window, cx);
            }
            el
        })
    }
}

pub(super) struct RightSidebarView {
    app: WeakEntity<MuApp>,
}

impl Render for RightSidebarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::perf_bench::note_right_sidebar_render();
        live_layer::begin_view_redraw(cx.entity_id());
        let Some(app) = self.app.upgrade() else {
            return div().size_full().into_any_element();
        };
        app.update(cx, |this, cx| {
            this.sample_in();
            let el = (|| {
                let Some((pane_plan, inspector_w)) = this
                    .cached_views
                    .frame_ctx
                    .borrow()
                    .as_ref()
                    .map(|f| (f.pane_plan, f.inspector_w))
                else {
                    return div().size_full().into_any_element();
                };
                this.render_right_sidebar_sheet(inspector_w, &pane_plan, false, cx)
                    .unwrap_or_else(|| div().size_full().into_any_element())
            })();
            this.sample_out();
            el
        })
    }
}

impl MuApp {
    pub(super) fn appearance_cache_sig(&self) -> u64 {
        let mut h = SigHasher::new();
        let a = self.appearance();
        h.u64(a.theme as u64);
        h.str(&a.accent_hex);
        if let Some(ref bg) = a.panel_bg_hex {
            h.str(bg);
        }
        h.u64(a.corner_style as u64);
        h.u64(a.font_scale as u64);
        h.u64(a.density as u64);
        h.u64(a.animation_feel as u64);
        h.bool(a.show_provider_logos);
        h.str(&a.code_font);
        h.bool(self.reduced_motion);
        h.u64(crate::ui::theme::revision());
        // The inspector needs every part laid out in each frame.
        if crate::ui::theme::inspecting() {
            h.u64(self.cached_views.frame_tick);
        }
        h.finish()
    }

    pub(super) fn compute_top_bar_sig(
        &self,
        window: &Window,
        pane_plan: &ResponsivePanePlan,
        appearance_sig: u64,
        inline: bool,
        fluid_now: std::time::Instant,
        frame_tick: u64,
    ) -> u64 {
        let mut h = SigHasher::new();
        h.u64(appearance_sig);
        h.bool(inline);
        h.bool(window.is_a11y_active());
        if window.is_a11y_active()
            || self.fluid_controls.is_animating(fluid_now, self.motion())
            || self.status_notice_anim.last_visuals().animating
        {
            h.u64(frame_tick);
        }
        h.u64(self.cached_views.top_bar_hover_gen);
        h.u64(self.cached_views.input_gen);
        h.f32(window.viewport_size().width.into());
        h.bool(self.has_modal_overlay_open());
        h.bool(pane_plan.sessions.is_visible());
        h.bool(pane_plan.inspector.is_visible());
        h.bool(pane_plan.compact_viewport);
        h.bool(self.diff_open);
        h.bool(self.live_view_open);
        h.bool(self.files_open);
        h.bool(self.terminal_open);
        h.bool(self.activity.open);
        h.bool(self.is_running());
        h.bool(self.is_reviewing());
        h.bool(self.review.is_open());
        h.bool(self.editing_workdir);
        if let Some(ref notice) = self.status_notice {
            h.str(notice);
        }
        let sess = self.active_session();
        h.str(&sess.id);
        h.str(&sess.title);
        h.bool(sess.title_locked);
        h.bool(sess.chat);
        h.u64(sess.status as u64);
        h.str(&sess.working_dir);
        h.str(&sess.branch);
        h.bool(sess.memory.has_context());
        let (ctx_lbl, ctx_pct) = sess.context_window_summary();
        h.str(&ctx_lbl);
        h.f32(ctx_pct);
        h.usize(sess.diffs.len());
        let added: usize = sess.diffs.iter().map(|d| d.added).sum();
        let removed: usize = sess.diffs.iter().map(|d| d.removed).sum();
        h.usize(added);
        h.usize(removed);
        h.usize(sess.active_workers.len());
        for w in &sess.active_workers {
            h.u64(w.status as u64);
        }
        h.bool(sess.research.is_some());
        if let Some(ref r) = sess.research {
            h.u64(r.phase as u64);
        }
        h.bool(self.research_is_open());
        h.finish()
    }

    pub(super) fn compute_left_rail_sig(
        &self,
        window: &Window,
        rail_w: f32,
        rail_animating: bool,
        appearance_sig: u64,
        inline: bool,
        fluid_now: std::time::Instant,
        frame_tick: u64,
        cx: &Context<Self>,
    ) -> u64 {
        let mut h = SigHasher::new();
        h.u64(appearance_sig);
        h.bool(inline);
        let motion = self.motion();
        let search_focused = self
            .session_search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if window.is_a11y_active()
            || rail_animating
            || search_focused
            || self.renaming_session.is_some()
            || self.saving_template
            || self.provider_cli_updating.is_some()
            || self.fluid_controls.is_animating(fluid_now, motion)
            || self.session_highlight.borrow().needs_frame(fluid_now, motion)
            || self.session_emphasis.borrow().is_animating(fluid_now, motion)
            || self.folds.borrow().is_animating(fluid_now, motion)
            || self.side_slide_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(350))
        {
            h.u64(frame_tick);
        }
        h.bool(self.provider_catalog_refreshing);
        h.u64(self.cached_views.left_rail_hover_gen);
        h.u64(self.cached_views.input_gen);
        // Row ages ("12h") and the Today / Yesterday groups.
        h.u64(chrono::Utc::now().timestamp() as u64 / 60);
        for t in &self.templates {
            h.str(&t.name);
        }
        h.f32(rail_w);
        h.bool(self.sessions_open);
        h.bool(self.has_modal_overlay_open());
        self.bots.sign(&mut h);
        h.usize(self.active_session_idx);
        h.bool(self.active_session().chat);
        h.bool(self.show_archived);
        h.u64(self.session_filter as u64);
        if let Some(ref pf) = self.project_filter {
            h.str(pf);
        }
        h.bool(self.project_menu_open);
        h.bool(self.templates_open);
        h.usize(self.templates.len());
        h.bool(self.dock_tools_open);
        h.bool(self.diff_open);
        h.bool(self.activity.open);
        h.bool(self.terminal_open);
        h.bool(self.live_view_open);
        h.bool(self.files_open);
        h.bool(self.provider_updater_open);
        h.u64(self.provider_updater_tab as u64);
        h.bool(self.confirm_delete_session.is_some());
        if let Some(ref url) = self.app_update_url {
            h.str(url);
        }
        if let Some(ref note) = self.app_update_note {
            h.str(note);
        }
        h.str(self.session_search_input.read(cx).value().as_str());
        h.str(&self.session_search_query);
        h.usize(self.session_search_hits.len());
        h.usize(self.active_runs.len());
        h.usize(self.bg_reviews.len());
        h.usize(self.sessions.len());
        for s in &self.sessions {
            h.str(&s.id);
            h.str(&s.title);
            h.u64(s.status as u64);
            h.bool(s.archived);
            h.bool(s.pinned);
            h.u64(s.updated_at.timestamp() as u64);
            h.bool(s.title_locked);
            h.bool(s.chat);
            h.bool(s.pending_approval.is_some());
            h.bool(self.pending_questions.contains_key(&s.id));
            h.bool(self.finished.has(&s.id));
            h.bool(s.children_folded);
            h.str(s.parent_id.as_deref().unwrap_or_default());
            h.usize(s.entries.len());
            h.usize(s.active_workers.len());
            h.str(&s.working_dir);
        }
        h.finish()
    }

    pub(super) fn compute_right_sidebar_sig(
        &self,
        window: &Window,
        inspector_w: f32,
        pane_plan: &ResponsivePanePlan,
        appearance_sig: u64,
        inline: bool,
        fluid_now: std::time::Instant,
        frame_tick: u64,
    ) -> u64 {
        let mut h = SigHasher::new();
        h.u64(appearance_sig);
        h.bool(inline);
        let motion = self.motion();
        if window.is_a11y_active()
            || self.fluid_controls.is_animating(fluid_now, motion)
            || self.inspector_card_settle.is_animating(fluid_now, motion)
            || self.inspector_preview_tint.is_animating(fluid_now, motion)
        {
            h.u64(frame_tick);
        }
        h.bool(self.quotas_refreshing);
        h.u64(self.cached_views.right_sidebar_hover_gen);
        h.u64(self.cached_views.input_gen);
        h.f32(inspector_w);
        h.bool(pane_plan.inspector.is_docked());
        h.bool(self.has_modal_overlay_open());
        h.bool(self.files_open);
        if let Some(ref pfp) = self.preview_file_path {
            h.str(pfp);
        }
        h.bool(self.workers_expanded);
        h.bool(self.pace_alert_open);
        h.u64(self.proofs.sig(&self.active_session().id, &self.active_session().working_dir));
        h.u64(self.media.borrow().generation);
        h.bool(self.config.orchestration.auto_compact_enabled);
        h.usize(self.config.orchestration.auto_compact_threshold_pct as usize);
        let sess = self.active_session();
        h.str(&sess.id);
        h.str(&sess.working_dir);
        h.str(&sess.branch);
        h.bool(sess.chat);
        h.u64(sess.status as u64);
        let (ctx_lbl, ctx_pct) = sess.context_window_summary();
        h.str(&ctx_lbl);
        h.f32(ctx_pct);
        h.usize(sess.diffs.len());
        for d in &sess.diffs {
            h.str(&d.path);
            h.usize(d.added);
            h.usize(d.removed);
        }
        h.usize(sess.active_workers.len());
        for w in &sess.active_workers {
            h.str(&w.id);
            h.u64(w.status as u64);
            h.str(&w.task);
        }
        h.usize(sess.nodes.len());
        for n in &sess.nodes {
            h.str(&n.model.cli_model_id);
        }
        let hash_quota = |h: &mut SigHasher, q: &Option<crate::quota::ProviderQuota>| {
            h.bool(q.is_some());
            if let Some(q) = q {
                h.u64(q.updated_at_unix as u64);
                if let Some(ref w) = q.five_hour {
                    h.f32(w.used_pct);
                }
                if let Some(ref w) = q.weekly {
                    h.f32(w.used_pct);
                }
                if let Some(ref w) = q.monthly {
                    h.f32(w.used_pct);
                }
            }
        };
        hash_quota(&mut h, &self.provider_quotas.anthropic);
        hash_quota(&mut h, &self.provider_quotas.openai);
        hash_quota(&mut h, &self.provider_quotas.google);
        hash_quota(&mut h, &self.provider_quotas.xai);
        h.finish()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn compute_transcript_sig(
        &self,
        window: &Window,
        pane_plan: &ResponsivePanePlan,
        inspector_w: f32,
        content_left_pad: f32,
        content_right_pad: f32,
        locked_column_w: Option<f32>,
        locked_column_margin_left: Option<f32>,
        pane_slides_animating: bool,
        plan: &VirtualTranscriptPlan,
        research_stage_w: Option<f32>,
        switch_scene_start: Option<f32>,
        selected_text: &str,
        appearance_sig: u64,
        inline: bool,
        fluid_now: std::time::Instant,
        frame_tick: u64,
        cx: &Context<Self>,
    ) -> u64 {
        let mut h = SigHasher::new();
        h.u64(appearance_sig);
        h.bool(inline);
        h.u64(self.cached_views.transcript_external_gen);
        h.u64(self.cached_views.transcript_hover_gen);
        h.u64(self.cached_views.input_gen);
        h.u64(self.media.borrow().generation);
        let motion = self.motion();
        let find_focused = self.find.open
            && self.find.input.read(cx).focus_handle(cx).is_focused(window);
        if window.is_a11y_active()
            || pane_slides_animating
            || find_focused
            || self.transcript.user_pointer_down
            || self.transcript.scroll_anim_in_flight
            || !selected_text.is_empty()
            || self.fluid_transcript.any_layout_animating(fluid_now, motion)
            || self.fluid_composer.has_active_handoff(fluid_now, motion)
        {
            h.u64(frame_tick);
        }
        h.u64(self.fluid_transcript.hover_gen());
        h.bool(self.has_modal_overlay_open());
        h.bool(pane_plan.compact_viewport);
        h.f32(inspector_w);
        h.f32(content_left_pad);
        h.f32(content_right_pad);
        h.bool(locked_column_w.is_some());
        if let Some(w) = locked_column_w {
            h.f32(w);
        }
        if let Some(ml) = locked_column_margin_left {
            h.f32(ml);
        }
        if let Some(s) = switch_scene_start {
            h.f32(s);
        }
        h.bool(self.is_running());
        h.bool(self.is_reviewing());
        h.bool(self.find.open);
        if self.find.open {
            h.str(self.find.input.read(cx).value().as_str());
            h.usize(self.find.active_entry().unwrap_or(usize::MAX));
            h.usize(self.find.matches.len());
            h.usize(self.find.active);
        }
        if let Some(ref ck) = self.copied_code_key {
            h.str(ck);
        }
        let hash_set_xor = |set: &std::collections::HashSet<String>| -> u64 {
            let mut acc: u64 = 0;
            for k in set.iter() {
                let mut kh = SigHasher::new();
                kh.str(k);
                acc ^= kh.finish();
            }
            acc
        };
        h.bool(self.confirm_revert.is_some());
        h.usize(self.code_folded.borrow().len());
        h.u64(hash_set_xor(&self.code_folded.borrow()));
        h.usize(self.transcript.folded_turns.borrow().len());
        h.u64(hash_set_xor(&self.transcript.folded_turns.borrow()));
        h.usize(self.expanded_delegations.len());
        h.u64(hash_set_xor(&self.expanded_delegations));
        let (rail_epoch, rail_py, rail_leave) = self.transcript.rail_cache_bits();
        h.u64(rail_epoch);
        h.u64(rail_py as u64);
        h.u64(rail_leave as u64);
        h.bool(self.activity.open);
        h.bool(self.activity.tools_expanded);
        h.bool(self.run_dock.folded);
        h.bool(self.run_dock.show_done);
        h.u64(self.run_dock.tab as u64);

        // Scroll & virtual viewport plan
        let scroll_off = self.flight_scroll_handle.offset();
        let max_off = self.flight_scroll_handle.max_offset();
        h.f32(scroll_off.y.into());
        h.f32(max_off.y.into());
        h.bool(self.transcript.auto_follow_enabled);
        h.usize(plan.window_start);
        h.usize(plan.visible_range.start);
        h.usize(plan.visible_range.end);
        h.usize(plan.first_viewport_idx);
        h.f32(plan.top_spacer_px.unwrap_or(-1.0));
        h.f32(plan.bottom_spacer_px.unwrap_or(-1.0));

        let sess = self.active_session();
        h.str(&sess.id);
        h.bool(sess.chat);
        h.str(&sess.working_dir);
        h.str(&sess.branch);
        h.u64(sess.status as u64);
        h.usize(sess.entries.len());
        if let Some(ref req) = sess.pending_approval {
            h.str(&req.id);
            // Its buttons light up once armed; a card not armed yet or cleared is drawn afresh.
            match self.is_active_approval_armed(&sess.id, &req.id) {
                true => h.bool(true),
                false => h.u64(frame_tick),
            }
        }
        if let Some(ref q) = self.pending_questions.get(&sess.id) {
            h.usize(q.items.len());
            h.usize(q.active_idx);
            // Active interactive question card may accept "Other" input.
            h.u64(frame_tick);
        }
        h.usize(sess.checklist.len());
        for item in &sess.checklist {
            h.u64(item.status as u64);
        }
        if let Some(log) = self.activity.log(&sess.id) {
            h.bool(log.is_finished());
            h.usize(log.tracks.len());
            h.bool(log.seek_ms.is_some());
            if let Some(ms) = log.seek_ms {
                h.u64(ms as u64);
            }
            for t in &log.tracks {
                h.usize(t.segs.len());
                h.u64(t.outcome as u64);
            }
        }

        // Research stage state when open
        if let Some(sw) = research_stage_w {
            h.f32(sw);
            self.research_view.cache_sig(&mut h, frame_tick);
            if let Some(ref r) = sess.research {
                h.u64(r.phase as u64);
                h.str(&r.question);
                h.usize(r.plan.angles.len());
                h.usize(r.researchers.len());
                for rec in &r.researchers {
                    h.u64(rec.status as u64);
                    h.usize(rec.source_count);
                    h.usize(rec.findings.len());
                }
                if let Some(ref rep) = r.report {
                    h.usize(rep.markdown.len());
                    h.usize(rep.entries_len);
                    h.bool(rep.check.is_some());
                    h.bool(rep.checking.is_some());
                }
            }
        }

        // Hash ONLY the bounded visible entries (typically 4-10 rows)
        for i in plan.visible_range.clone() {
            if let Some(entry) = sess.entries.get(i) {
                h.usize(i);
                match entry {
                    FlightEntry::Prompt {
                        id,
                        text,
                        checkpoint,
                        badge,
                        ..
                    } => {
                        h.u64(1);
                        h.str(id);
                        h.usize(text.len());
                        h.bool(checkpoint.is_some());
                        h.bool(badge.is_some());
                    }
                    FlightEntry::SystemNote { text, is_error } => {
                        h.u64(2);
                        h.usize(text.len());
                        h.bool(*is_error);
                    }
                    FlightEntry::AgentTurn {
                        id,
                        body,
                        duration_label,
                        tokens,
                        tools,
                        streaming,
                        thinking,
                        thought_text,
                        details_expanded,
                        parsed_body_len,
                        ..
                    } => {
                        h.u64(3);
                        h.str(id);
                        h.usize(body.len());
                        h.usize(*parsed_body_len);
                        h.str(duration_label);
                        h.u64(tokens.output_tokens);
                        h.bool(*streaming);
                        h.bool(*thinking);
                        h.usize(thought_text.len());
                        h.bool(*details_expanded);
                        h.usize(tools.len());
                        for t in tools {
                            h.str(&t.id);
                            h.bool(t.expanded);
                            h.str(&t.verb);
                            h.str(&t.target);
                            h.usize(t.added);
                            h.usize(t.removed);
                            h.usize(t.lines.len());
                        }
                    }
                }
            }
        }
        h.finish()
    }

    pub(super) fn compute_composer_input_sig(
        &self,
        window: &Window,
        composer_row_h: f32,
        composer_target_h: f32,
        composer_focused: bool,
        appearance_sig: u64,
        frame_tick: u64,
    ) -> u64 {
        let mut h = SigHasher::new();
        h.u64(appearance_sig);
        if window.is_a11y_active() {
            h.u64(frame_tick);
        }
        h.f32(composer_row_h);
        h.f32(composer_target_h);
        h.bool(composer_focused);
        h.str(&self.composer_placeholder);
        h.finish()
    }

    pub(super) fn compute_transcript_scrollbar_sig(&self, appearance_sig: u64) -> u64 {
        let mut h = SigHasher::new();
        h.u64(appearance_sig);
        let scroll_off = self.flight_scroll_handle.offset();
        let max_off = self.flight_scroll_handle.max_offset();
        h.f32(scroll_off.y.into());
        h.f32(max_off.y.into());
        h.bool(self.find.open);
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::CachedSubViews;

    #[test]
    fn typing_keeps_the_caches_and_commands_refresh_them() {
        let k = |s: &'static str| gpui_kit::Keystroke::parse(s).unwrap();
        for typed in ["a", "7", ".", "shift-a", "backspace"] {
            assert!(!CachedSubViews::is_command_key(&k(typed)), "{typed}");
        }
        for command in ["enter", "escape", "ctrl-n", "alt-up", "down", "delete", "f5"] {
            assert!(CachedSubViews::is_command_key(&k(command)), "{command}");
        }
    }
}
