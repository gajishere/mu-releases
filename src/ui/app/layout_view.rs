use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Styled, Window, div, px, rgba,
};

use super::MuApp;
use crate::ui::layout::{
    CompactOverlayPane, DEFAULT_DIFF_DRAWER_WIDTH_PX, DEFAULT_FILES_DRAWER_WIDTH_PX,
    DEFAULT_INSPECTOR_WIDTH_PX, DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX, DIVIDER_WIDTH_PX,
    DockedPaneSlideInput, DockedPaneSlides, LayoutDensityMetrics, PANE_INSET_PX, PANE_RADIUS_PX,
    PanePlacement, PaneSide, PanelFrames, ResponsivePanePlan, SettingsModalLayout,
    compute_docked_pane_slides, restore_after_focus, side_drawer_width_for_viewport,
};
use crate::ui::motion::FrameRedrawAction;
use crate::ui::palette::OledPalette;

/// `(inspector_anim_gen, sessions_open, diff_open, files_open, live_view_open, compact_overlay)`.
pub(super) type PanelToggleSig = (usize, bool, bool, bool, bool, Option<CompactOverlayPane>);

pub(super) const FOCUS_NOTICE: &str = "Focus mode: Esc to exit";

impl MuApp {
    pub(super) fn density_metrics(&self) -> LayoutDensityMetrics {
        LayoutDensityMetrics::for_density(self.config.appearance.density)
    }

    pub(super) fn is_dragging_pane_divider(&self) -> bool {
        self.layout.active_drag.is_some()
    }

    pub(super) fn request_paced_animation_frame(&self, window: &Window, cx: &mut Context<Self>) {
        super::perf_bench::note_paced_anim();
        let policy = self.motion().refresh_policy();
        let action = self
            .frame_pacer
            .borrow_mut()
            .request_frame(policy, Instant::now());
        match action {
            FrameRedrawAction::RequestDisplayFrame => {
                window.request_animation_frame();
            }
            FrameRedrawAction::ScheduleAfter { delay, generation } => {
                let pacer = self.frame_pacer.clone();
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(delay).await;
                    let should_notify = pacer
                        .borrow_mut()
                        .complete_scheduled(generation, Instant::now());
                    if should_notify {
                        let _ = weak.update(cx, |_, cx| {
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            FrameRedrawAction::AlreadyScheduled => {}
        }
    }

    pub(super) fn sync_docked_pane_slides(
        &mut self,
        window: &Window,
        pane_plan: &ResponsivePanePlan,
        user_toggled: bool,
        cx: &mut Context<Self>,
    ) -> DockedPaneSlides {
        let viewport_w: f32 = window.viewport_size().width.into();
        let rail_w = self.sessions_rail_width_for_render(window);
        let inspector_w = self.layout.open_inspector_width(viewport_w, 0.0);
        let motion = self.motion();
        let now = Instant::now();

        let (rail_progress, rail_animating) = if pane_plan.compact_viewport {
            // The rail cannot dock here: consume any generation bumped meanwhile so it does not
            // replay when the window is later widened.
            self.layout
                .settle_rail_animation(self.sessions_anim_gen, self.sessions_open);
            (0.0, false)
        } else {
            self.layout.sync_rail_animation(
                self.sessions_anim_gen,
                self.sessions_open,
                motion,
                now,
            )
        };

        let inspector_target_open = pane_plan.inspector.is_docked();
        let (inspector_progress, inspector_animating) = if pane_plan.compact_viewport {
            self.layout.settle_inspector_animation(false);
            (0.0, false)
        } else {
            self.layout.sync_inspector_animation(
                inspector_target_open,
                user_toggled,
                motion,
                now,
            )
        };

        let (diff_progress, diff_animating) =
            self.layout.diff_track.sync_open(self.diff_open, now, motion);
        let (files_progress, files_animating) =
            self.layout
                .files_track
                .sync_open(self.files_open, now, motion);
        let (live_view_progress, live_view_animating) =
            self.layout
                .live_view_track
                .sync_open(self.live_view_open, now, motion);

        let diff_open_w =
            self.side_drawer_width_for_render(window, DEFAULT_DIFF_DRAWER_WIDTH_PX);
        let files_open_w =
            self.side_drawer_width_for_render(window, DEFAULT_FILES_DRAWER_WIDTH_PX);
        let live_view_open_w =
            self.side_drawer_width_for_render(window, DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX);

        let slides = compute_docked_pane_slides(DockedPaneSlideInput {
            viewport_w,
            inspector_edge_px: PANE_INSET_PX,
            rail_open_w: rail_w,
            rail_progress,
            rail_animating,
            inspector_open_w: inspector_w,
            inspector_target_open,
            inspector_progress,
            inspector_animating,
            diff_open_w,
            diff_target_open: self.diff_open,
            diff_progress,
            diff_animating,
            files_open_w,
            files_target_open: self.files_open,
            files_progress,
            files_animating,
            live_view_open_w,
            live_view_target_open: self.live_view_open,
            live_view_progress,
            live_view_animating,
        });
        self.layout.last_pane_slides = Some(slides);
        if slides.any_animating {
            self.request_paced_animation_frame(window, cx);
        }
        slides
    }

    /// Observes which panels are visible this frame so panels that are removed from the tree when
    /// hidden stay rendered long enough to play their closing transition.
    /// Every user-controlled input that opens/closes a panel. Window resizes change the pane plan
    /// but never this signature, which is how resize-driven changes are told apart from toggles.
    pub(super) fn panel_toggle_sig(&self) -> PanelToggleSig {
        (
            self.inspector_anim_gen,
            self.sessions_open,
            self.diff_open,
            self.files_open,
            self.live_view_open,
            self.layout.compact_overlay,
        )
    }

    /// `user_toggled`: the toggle signature differed from the previous frame's before the
    /// viewport sync ran. Only then may a visibility change animate.
    pub(super) fn sync_panel_motions(
        &mut self,
        pane_plan: &ResponsivePanePlan,
        user_toggled: bool,
        cx: &mut Context<Self>,
    ) {
        let motion = self.motion();
        let dur = motion.drawer_duration();
        let now = Instant::now();
        let frames = PanelFrames {
            inspector: self.panel_motions.inspector.observe_with(
                pane_plan.inspector.is_docked(),
                now,
                dur,
                user_toggled,
            ),
            sessions_overlay: self.panel_motions.sessions_overlay.observe_with(
                pane_plan.sessions.is_overlay(),
                now,
                dur,
                user_toggled,
            ),
            inspector_overlay: self.panel_motions.inspector_overlay.observe_with(
                pane_plan.inspector.is_overlay(),
                now,
                dur,
                user_toggled,
            ),
            files: self.panel_motions.files.observe(self.files_open, now, dur),
            live_view: self
                .panel_motions
                .live_view
                .observe(self.live_view_open, now, dur),
        };
        if frames.sessions_overlay.exit_started || frames.inspector_overlay.exit_started {
            Self::schedule_repaint_after(dur + Duration::from_millis(32), cx);
        }
        self.panel_frames = frames;
    }

    pub(super) fn sync_viewport_for_render(&mut self, window: &Window) -> ResponsivePanePlan {
        let viewport_w: f32 = window.viewport_size().width.into();
        if viewport_w.is_finite() && viewport_w > 0.0 {
            self.layout.last_viewport_width = viewport_w;
        }
        let other_right_panel_open = self.diff_open || self.live_view_open || self.files_open;
        let sessions_can_dock = ResponsivePanePlan::can_dock_sessions(viewport_w);
        let inspector_can_dock_alone =
            ResponsivePanePlan::can_dock_inspector(viewport_w, false);
        if let Some(overlay) = self.layout.compact_overlay {
            let should_clear = match overlay {
                CompactOverlayPane::Sessions => sessions_can_dock,
                CompactOverlayPane::Inspector => {
                    other_right_panel_open || inspector_can_dock_alone
                }
            };
            if should_clear {
                self.layout.compact_overlay = None;
            }
        }
        let pref_sessions = self
            .layout
            .preferred_sessions_width(self.config.appearance.density);
        let pref_inspector = self
            .layout
            .custom_inspector_width
            .unwrap_or(DEFAULT_INSPECTOR_WIDTH_PX);
        ResponsivePanePlan::resolve(
            viewport_w,
            self.sessions_open,
            self.inspector_open && !self.active_session().chat,
            other_right_panel_open,
            self.layout.compact_overlay,
            pref_sessions,
            pref_inspector,
        )
    }

    pub(super) fn sessions_rail_width_for_render(&self, window: &Window) -> f32 {
        let viewport_w: f32 = window.viewport_size().width.into();
        self.layout
            .open_sessions_width(viewport_w, self.config.appearance.density)
    }

    pub(super) fn side_drawer_width_for_render(
        &self,
        window: &Window,
        preferred_width: f32,
    ) -> f32 {
        let viewport_w: f32 = window.viewport_size().width.into();
        let sessions_px = if self.sessions_open && ResponsivePanePlan::can_dock_sessions(viewport_w)
        {
            self.sessions_rail_width_for_render(window) + PANE_INSET_PX
        } else {
            0.0
        };
        side_drawer_width_for_viewport(preferred_width, viewport_w, sessions_px)
    }

    pub(super) fn settings_modal_layout_for_render(&self, window: &Window) -> SettingsModalLayout {
        let size = window.viewport_size();
        SettingsModalLayout::for_viewport(size.width.into(), size.height.into())
    }

    pub(super) fn persist_layout_settings(&mut self) {
        self.config.layout = self.layout.to_settings();
        let _ = self.save_config();
    }

    pub(super) fn sync_sessions_open_to_layout(&mut self, persist: bool) {
        self.layout.sessions_open = self.sessions_open;
        if !self.sessions_open
            && self
                .layout
                .active_drag
                .is_some_and(|d| d.side == PaneSide::Sessions)
        {
            self.layout.end_drag();
        }
        if persist {
            self.persist_layout_settings();
        }
    }

    pub(super) fn clear_focus_notice_if_active(&mut self) {
        if self.status_notice.as_deref() == Some(FOCUS_NOTICE) {
            self.status_notice = None;
        }
    }

    pub(super) fn enter_focus(&mut self, cx: &mut Context<Self>) {
        if !self.layout.enter_focus(self.sessions_open, self.inspector_open) {
            return;
        }
        self.finish_pane_drag(cx);
        self.set_sessions_open(false);
        if self.inspector_open {
            self.inspector_open = false;
            self.inspector_anim_gen += 1;
        }
        self.status_notice = Some(FOCUS_NOTICE.into());
        cx.notify();
    }

    pub(super) fn exit_focus(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(snap) = self.layout.take_focus_snapshot() else {
            return false;
        };
        let other_panel_open = self.diff_open || self.files_open || self.live_view_open;
        let (restore_sessions, restore_inspector) = restore_after_focus(snap, other_panel_open);
        self.set_sessions_open(restore_sessions);
        if self.inspector_open != restore_inspector {
            self.inspector_open = restore_inspector;
            self.inspector_anim_gen += 1;
        }
        self.clear_focus_notice_if_active();
        cx.notify();
        true
    }

    pub(super) fn toggle_focus(&mut self, cx: &mut Context<Self>) {
        if self.layout.is_focus_mode() {
            self.exit_focus(cx);
        } else {
            self.enter_focus(cx);
        }
    }

    pub(super) fn reset_sessions_pane_width(&mut self, cx: &mut Context<Self>) {
        let had_custom = self.layout.reset_sessions_width();
        if had_custom || self.config.layout.sessions_width.is_some() {
            self.persist_layout_settings();
        }
        cx.notify();
    }

    pub(super) fn reset_inspector_pane_width(&mut self, cx: &mut Context<Self>) {
        let had_custom = self.layout.reset_inspector_width();
        if had_custom || self.config.layout.inspector_width.is_some() {
            self.persist_layout_settings();
        }
        cx.notify();
    }

    pub(super) fn handle_pane_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layout.active_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_pane_drag(cx);
            return;
        }
        let current_x: f32 = ev.position.x.into();
        let viewport_w: f32 = window.viewport_size().width.into();
        if self.layout.update_drag(current_x, viewport_w) {
            cx.notify();
        }
    }

    pub(super) fn handle_pane_drag_up(
        &mut self,
        _: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_pane_drag(cx);
    }

    pub(super) fn finish_pane_drag(&mut self, cx: &mut Context<Self>) {
        let (was_dragging, changed) = self.layout.end_drag();
        if !was_dragging {
            return;
        }
        if changed {
            self.persist_layout_settings();
        }
        cx.notify();
    }

    pub(super) fn render_pane_drag_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.is_dragging_pane_divider() {
            return None;
        }
        Some(
            div()
                .id("pane-resize-drag-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .cursor_col_resize()
                .on_mouse_move(cx.listener(Self::handle_pane_drag_move))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_pane_drag_up))
                .into_any_element(),
        )
    }

    pub(super) fn render_pane_resize_handle(
        &self,
        side: PaneSide,
        left_x: f32,
        pane_plan: &ResponsivePanePlan,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let visible = match side {
            PaneSide::Sessions => {
                pane_plan.sessions == PanePlacement::Docked && !self.layout.is_rail_animating()
            }
            PaneSide::Inspector => {
                pane_plan.inspector == PanePlacement::Docked
                    && !self.layout.is_inspector_animating()
            }
        };
        if !visible {
            return None;
        }

        let id = match side {
            PaneSide::Sessions => "sessions-resize-handle",
            PaneSide::Inspector => "inspector-resize-handle",
        };
        let active = self.layout.active_drag.is_some_and(|d| d.side == side);
        let idle_bg = if active {
            p.signal_soft
        } else {
            rgba(0x00000000)
        };
        let hover_bg = if active { p.signal_soft } else { p.hover };
        let idle_line = if active {
            p.signal
        } else {
            rgba(0x00000000)
        };
        let hover_line = if active { p.signal } else { p.line_strong };

        let edge_inset_y = match side {
            PaneSide::Sessions => PANE_INSET_PX + PANE_RADIUS_PX,
            PaneSide::Inspector => PANE_RADIUS_PX,
        };

        Some(
            div()
                .id(id)
                .absolute()
                .top(px(edge_inset_y))
                .bottom(px(edge_inset_y))
                .left(px(left_x))
                .w(px(DIVIDER_WIDTH_PX))
                .bg(idle_bg)
                .flex()
                .items_center()
                .justify_center()
                .cursor_col_resize()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            match side {
                                PaneSide::Sessions => this.reset_sessions_pane_width(cx),
                                PaneSide::Inspector => this.reset_inspector_pane_width(cx),
                            }
                            return;
                        }
                        let start_x: f32 = ev.position.x.into();
                        let viewport_w: f32 = window.viewport_size().width.into();
                        if this.layout.begin_drag_pane(
                            side,
                            start_x,
                            viewport_w,
                            this.config.appearance.density,
                            this.inspector_open,
                        ) {
                            cx.notify();
                        }
                    }),
                )
                .child(
                    div()
                        .w(px(2.0))
                        .h_full()
                        .bg(idle_line)
                        .hover(move |s| s.bg(hover_line)),
                )
                .into_any_element(),
        )
    }
}
