//! Full-window Motion Lab menus & popovers polish:
//! - Anchored local demo model selector in the shell composer (purely local, no provider calls or settings writes).
//! - Interruptible Fluid fade + small anchored slide transitions for the model popover and Ctrl+K command palette.
//! - Immediate zero-frame settlement under Crisp mode and reduced motion.
//! - Topmost-first Escape precedence and outside-click dismissal with zero click-through.

use std::time::Instant;

use gpui_kit::{
    AnyElement, BoxShadow, Context, Div, ElementId, InteractiveElement as _, IntoElement, Keystroke,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled,
    Transformation, Window,
    component::{StyledExt as _, tooltip::Tooltip},
    deferred, div, point, prelude::FluentBuilder as _, px, rgba, size, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::command_palette::{PaletteCommand, filter_commands};
use crate::model::Provider;
use crate::motion_lab::{
    ComposerToolbarLayout, SHELL_COMPOSER_MODEL_PILL_H_PX, ScalarTrack, ShellControl,
    ShellFrameGeometry, ShellKeyIntent, ShellMotionMode, compute_shell_control_visuals, lerp_rgba,
};
use crate::ui::assets::provider_svg_path;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::kbd_chip;

pub(crate) const SHELL_POPOVER_OPEN_FLUID_MS: f32 = 150.0;
pub(crate) const SHELL_POPOVER_CLOSE_FLUID_MS: f32 = 115.0;
pub(crate) const SHELL_POPOVER_SLIDE_PX: f32 = 6.0;
pub(crate) const SHELL_POPOVER_ROW_TINT_FLUID_MS: f32 = 145.0;

pub(crate) const SHELL_PALETTE_OPEN_FLUID_MS: f32 = 160.0;
pub(crate) const SHELL_PALETTE_CLOSE_FLUID_MS: f32 = 120.0;
pub(crate) const SHELL_PALETTE_SLIDE_PX: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DemoModelOption {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) provider: Provider,
    pub(crate) effort: &'static str,
    pub(crate) detail: &'static str,
}

pub(crate) const DEMO_MODELS: [DemoModelOption; 5] = [
    DemoModelOption {
        id: "gpt-6.3-astra",
        name: "GPT-6.3 Astra",
        provider: Provider::OpenAI,
        effort: "Med",
        detail: "Balanced",
    },
    DemoModelOption {
        id: "claude-opus-4-6",
        name: "Claude Opus 4.6",
        provider: Provider::Anthropic,
        effort: "High",
        detail: "Reasoning",
    },
    DemoModelOption {
        id: "gpt-5-4",
        name: "GPT-5.4",
        provider: Provider::OpenAI,
        effort: "Med",
        detail: "General",
    },
    DemoModelOption {
        id: "gemini-3-1-pro",
        name: "Gemini 3.1 Pro",
        provider: Provider::Google,
        effort: "Med",
        detail: "Long ctx",
    },
    DemoModelOption {
        id: "claude-sonnet-4-6",
        name: "Claude Sonnet 4.6",
        provider: Provider::Anthropic,
        effort: "Med",
        detail: "Fast mock",
    },
];

pub(crate) fn demo_model_option(idx: usize) -> DemoModelOption {
    DEMO_MODELS[idx.min(DEMO_MODELS.len() - 1)]
}

pub(crate) fn demo_model_index_for_name(name: &str) -> usize {
    DEMO_MODELS
        .iter()
        .position(|opt| opt.name.eq_ignore_ascii_case(name))
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OverlayTransitionVisuals {
    pub(crate) visible: bool,
    pub(crate) interactive: bool,
    pub(crate) animating: bool,
    pub(crate) progress: f32,
    pub(crate) opacity: f32,
    /// Signed vertical offset relative to the resting anchor (0.0 when settled open).
    pub(crate) slide_y_px: f32,
    pub(crate) backdrop_opacity_scale: f32,
    /// Subtle shadow opacity multiplier tracking visibility (0.0 closed -> 1.0 settled open).
    pub(crate) shadow_opacity_scale: f32,
    /// Subtle directional shadow depth multiplier tracking visibility (0.0 closed -> 1.0 settled open).
    pub(crate) shadow_depth_scale: f32,
}

impl OverlayTransitionVisuals {
    pub(crate) const fn instant(open: bool) -> Self {
        let p = if open { 1.0 } else { 0.0 };
        Self {
            visible: open,
            interactive: open,
            animating: false,
            progress: p,
            opacity: p,
            slide_y_px: 0.0,
            backdrop_opacity_scale: p,
            shadow_opacity_scale: p,
            shadow_depth_scale: p,
        }
    }
}

pub(crate) fn compute_overlay_visuals(
    open: bool,
    track: &ScalarTrack,
    now: Instant,
    mode: ShellMotionMode,
    reduced: bool,
    slide_from_px: f32,
) -> OverlayTransitionVisuals {
    if mode == ShellMotionMode::Crisp || reduced {
        return OverlayTransitionVisuals::instant(open);
    }
    let progress = track.sample(now, reduced).clamp(0.0, 1.0);
    let animating = track.is_animating(now, reduced);
    let visible = open || (animating && progress > 0.001);
    let slide_y_px = slide_from_px * (1.0 - progress);
    let shadow_opacity_scale = progress * (0.35 + 0.65 * progress);
    OverlayTransitionVisuals {
        visible,
        interactive: open,
        animating,
        progress,
        opacity: progress,
        slide_y_px,
        backdrop_opacity_scale: progress,
        shadow_opacity_scale,
        shadow_depth_scale: progress,
    }
}

/// Computes a restrained directional drop shadow whose opacity, vertical depth, and blur
/// track overlay visibility without altering the resting settled appearance.
pub(crate) fn compute_overlay_shadow(
    mut base_color: gpui_kit::Rgba,
    resting_offset_y_px: f32,
    resting_blur_px: f32,
    vis: OverlayTransitionVisuals,
) -> BoxShadow {
    let depth = 0.45 + 0.55 * vis.shadow_depth_scale.clamp(0.0, 1.0);
    let blur = 0.55 + 0.45 * vis.shadow_depth_scale.clamp(0.0, 1.0);
    base_color.a *= vis.shadow_opacity_scale.clamp(0.0, 1.0);
    BoxShadow {
        color: base_color.into(),
        offset: point(px(0.), px(resting_offset_y_px * depth)),
        blur_radius: px(resting_blur_px * blur),
        spread_radius: px(0.),
        inset: false,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ShellModelPopoverState {
    pub(crate) open: bool,
    pub(crate) highlighted_idx: usize,
    pub(crate) track: ScalarTrack,
    row_highlight_tracks: [ScalarTrack; DEMO_MODELS.len()],
}

impl Default for ShellModelPopoverState {
    fn default() -> Self {
        let mut row_highlight_tracks = [ScalarTrack::settled(0.0); DEMO_MODELS.len()];
        row_highlight_tracks[0] = ScalarTrack::settled(1.0);
        Self {
            open: false,
            highlighted_idx: 0,
            track: ScalarTrack::settled(0.0),
            row_highlight_tracks,
        }
    }
}

impl ShellModelPopoverState {
    fn sync_row_highlight_tracks(&mut self) {
        for (i, track) in self.row_highlight_tracks.iter_mut().enumerate() {
            track.snap_to(if i == self.highlighted_idx { 1.0 } else { 0.0 });
        }
    }

    fn retarget_row_highlight_tracks(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        let ms = if mode == ShellMotionMode::Fluid {
            SHELL_POPOVER_ROW_TINT_FLUID_MS
        } else {
            0.0
        };
        for (i, track) in self.row_highlight_tracks.iter_mut().enumerate() {
            let target = if i == self.highlighted_idx { 1.0 } else { 0.0 };
            track.set(target, now, ms, reduced);
        }
    }

    pub(crate) fn open(
        &mut self,
        active_model_idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        self.open = true;
        self.highlighted_idx = active_model_idx.min(DEMO_MODELS.len() - 1);
        self.sync_row_highlight_tracks();
        let ms = if mode == ShellMotionMode::Fluid {
            SHELL_POPOVER_OPEN_FLUID_MS
        } else {
            0.0
        };
        self.track.set(1.0, now, ms, reduced);
    }

    pub(crate) fn close(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        self.sync_row_highlight_tracks();
        let ms = if mode == ShellMotionMode::Fluid {
            SHELL_POPOVER_CLOSE_FLUID_MS
        } else {
            0.0
        };
        self.track.set(0.0, now, ms, reduced);
        true
    }

    pub(crate) fn move_highlight(&mut self, delta: isize) -> bool {
        if !self.open || DEMO_MODELS.is_empty() {
            return false;
        }
        let len = DEMO_MODELS.len() as isize;
        let next = (self.highlighted_idx as isize + delta).rem_euclid(len) as usize;
        if next == self.highlighted_idx {
            return false;
        }
        self.highlighted_idx = next;
        self.sync_row_highlight_tracks();
        true
    }

    pub(crate) fn move_highlight_animated(
        &mut self,
        delta: isize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if !self.open || DEMO_MODELS.is_empty() {
            return false;
        }
        let len = DEMO_MODELS.len() as isize;
        let next = (self.highlighted_idx as isize + delta).rem_euclid(len) as usize;
        if next == self.highlighted_idx {
            return false;
        }
        self.highlighted_idx = next;
        self.retarget_row_highlight_tracks(now, mode, reduced);
        true
    }

    #[allow(dead_code)]
    pub(crate) fn set_highlight(&mut self, idx: usize) -> bool {
        if !self.open {
            return false;
        }
        let clamped = idx.min(DEMO_MODELS.len() - 1);
        if clamped == self.highlighted_idx {
            return false;
        }
        self.highlighted_idx = clamped;
        self.sync_row_highlight_tracks();
        true
    }

    pub(crate) fn set_highlight_animated(
        &mut self,
        idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if !self.open {
            return false;
        }
        let clamped = idx.min(DEMO_MODELS.len() - 1);
        if clamped == self.highlighted_idx {
            return false;
        }
        self.highlighted_idx = clamped;
        self.retarget_row_highlight_tracks(now, mode, reduced);
        true
    }

    pub(crate) fn sample_row_highlight(
        &self,
        idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode == ShellMotionMode::Crisp || reduced {
            return if idx == self.highlighted_idx { 1.0 } else { 0.0 };
        }
        self.row_highlight_tracks
            .get(idx)
            .map_or(0.0, |t| t.sample(now, reduced).clamp(0.0, 1.0))
    }

    pub(crate) fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if mode != ShellMotionMode::Fluid || reduced {
            return false;
        }
        self.track.is_animating(now, reduced)
            || (self.open
                && self
                    .row_highlight_tracks
                    .iter()
                    .any(|t| t.is_animating(now, reduced)))
    }

    pub(crate) fn visuals(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> OverlayTransitionVisuals {
        compute_overlay_visuals(
            self.open,
            &self.track,
            now,
            mode,
            reduced,
            SHELL_POPOVER_SLIDE_PX,
        )
    }

    pub(crate) fn snap_to_target(&mut self) {
        self.track.snap_to(if self.open { 1.0 } else { 0.0 });
        self.sync_row_highlight_tracks();
    }

    pub(crate) fn reset(&mut self) {
        self.open = false;
        self.highlighted_idx = 0;
        self.track.reset();
        self.sync_row_highlight_tracks();
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PaletteCloseSnapshot {
    pub(crate) query: String,
    pub(crate) results: Vec<PaletteCommand>,
    pub(crate) selected_index: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ShellPaletteTransitionState {
    pub(crate) track: ScalarTrack,
    pub(crate) close_snapshot: Option<PaletteCloseSnapshot>,
}

impl ShellPaletteTransitionState {
    pub(crate) fn on_open(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        self.close_snapshot = None;
        let ms = if mode == ShellMotionMode::Fluid {
            SHELL_PALETTE_OPEN_FLUID_MS
        } else {
            0.0
        };
        self.track.set(1.0, now, ms, reduced);
    }

    pub(crate) fn on_close(
        &mut self,
        snapshot: Option<PaletteCloseSnapshot>,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        let animate = mode == ShellMotionMode::Fluid && !reduced;
        self.close_snapshot = if animate { snapshot } else { None };
        let ms = if animate {
            SHELL_PALETTE_CLOSE_FLUID_MS
        } else {
            0.0
        };
        self.track.set(0.0, now, ms, reduced);
    }

    pub(crate) fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        mode == ShellMotionMode::Fluid && !reduced && self.track.is_animating(now, reduced)
    }

    pub(crate) fn visuals(
        &self,
        is_open: bool,
        full_window: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> OverlayTransitionVisuals {
        if !full_window {
            return OverlayTransitionVisuals::instant(is_open);
        }
        compute_overlay_visuals(
            is_open,
            &self.track,
            now,
            mode,
            reduced,
            -SHELL_PALETTE_SLIDE_PX,
        )
    }

    pub(crate) fn snap_to_target(&mut self) {
        self.track.snap_to_target();
        if self.track.target() < 0.5 {
            self.close_snapshot = None;
        }
    }

    pub(crate) fn clear_snapshot(&mut self) {
        self.close_snapshot = None;
    }

    pub(crate) fn reset(&mut self) {
        self.track.reset();
        self.close_snapshot = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellEscapeOutcome {
    DismissCommandPalette,
    DismissModelPopover,
    CloseNarrowSidebar,
    ExitLab,
}

/// Topmost-first Escape resolution for full-window Motion Lab overlays before leaving the lab.
pub(crate) fn resolve_shell_escape_target(
    command_palette_open: bool,
    model_popover_open: bool,
    is_narrow: bool,
    sidebar_open: bool,
) -> ShellEscapeOutcome {
    if command_palette_open {
        ShellEscapeOutcome::DismissCommandPalette
    } else if model_popover_open {
        ShellEscapeOutcome::DismissModelPopover
    } else if is_narrow && sidebar_open {
        ShellEscapeOutcome::CloseNarrowSidebar
    } else {
        ShellEscapeOutcome::ExitLab
    }
}

/// Routes capture-phase keystrokes in full-window Motion Lab, accounting for both
/// the Ctrl+K command palette and the anchored local demo model popover.
pub(crate) fn route_full_window_keystroke_with_popovers(
    ks: &Keystroke,
    command_palette_open: bool,
    model_popover_open: bool,
) -> Option<ShellKeyIntent> {
    if command_palette_open {
        return None;
    }
    let mods = ks.modifiers;
    if mods.control && !mods.alt && !mods.platform && !mods.shift {
        if ks.key.eq_ignore_ascii_case("k") {
            return Some(ShellKeyIntent::ToggleCommandPalette);
        }
        if ks.key.eq_ignore_ascii_case("b") {
            return Some(ShellKeyIntent::ToggleSidebar);
        }
    }
    if model_popover_open {
        if ks.key.eq_ignore_ascii_case("escape") {
            return Some(ShellKeyIntent::ModelPopoverDismiss);
        }
        if ks.key.eq_ignore_ascii_case("up") && !mods.control && !mods.alt && !mods.platform {
            return Some(ShellKeyIntent::ModelPopoverMoveSelection(-1));
        }
        if ks.key.eq_ignore_ascii_case("down") && !mods.control && !mods.alt && !mods.platform {
            return Some(ShellKeyIntent::ModelPopoverMoveSelection(1));
        }
        if ks.key.eq_ignore_ascii_case("enter")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
        {
            return Some(ShellKeyIntent::ModelPopoverConfirm);
        }
        return Some(ShellKeyIntent::Passthrough);
    }
    if ks.key.eq_ignore_ascii_case("escape") {
        return Some(ShellKeyIntent::HandleEscape);
    }
    Some(ShellKeyIntent::Passthrough)
}

impl PlaygroundApp {
    pub(crate) fn capture_palette_close_snapshot(&mut self) -> PaletteCloseSnapshot {
        let query = self.state.command_palette.query.clone();
        let results = filter_commands(&self.state, &query);
        self.state.command_palette.sync_selection(&results);
        PaletteCloseSnapshot {
            query,
            results,
            selected_index: self.state.command_palette.selected_index,
        }
    }

    pub(crate) fn motion_lab_open_model_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.motion_lab.full_window {
            return;
        }
        self.model_popover_prior_focus = self.capture_prior_focus(window, cx);
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        self.motion_lab.open_model_popover(now, reduced);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn motion_lab_dismiss_model_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        if !self.motion_lab.close_model_popover(now, reduced) {
            return false;
        }
        self.motion_lab
            .set_shell_control_press(ShellControl::ComposerModel, false, now, reduced);
        let target = self.model_popover_prior_focus;
        self.restore_focus_for_target(target, window, cx);
        cx.notify();
        true
    }

    pub(crate) fn motion_lab_toggle_model_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.motion_lab.is_model_popover_open() {
            self.motion_lab_dismiss_model_popover(window, cx);
        } else {
            self.motion_lab_open_model_popover(window, cx);
        }
    }

    pub(crate) fn motion_lab_move_model_popover_selection(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let mode = self.motion_lab.shell_mode;
        let reduced = self.state.motion_spec().is_reduced();
        if self
            .motion_lab
            .model_popover
            .move_highlight_animated(delta, now, mode, reduced)
        {
            cx.notify();
        }
    }

    pub(crate) fn motion_lab_confirm_model_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        if self.motion_lab.confirm_model_popover(now, reduced) {
            self.motion_lab
                .set_shell_control_press(ShellControl::ComposerModel, false, now, reduced);
            let target = self.model_popover_prior_focus;
            self.restore_focus_for_target(target, window, cx);
            cx.notify();
        }
    }

    pub(crate) fn motion_lab_select_demo_model(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        if self.motion_lab.select_demo_model(idx, now, reduced) {
            self.motion_lab
                .set_shell_control_press(ShellControl::ComposerModel, false, now, reduced);
            let target = self.model_popover_prior_focus;
            self.restore_focus_for_target(target, window, cx);
            cx.notify();
        }
    }

    pub(crate) fn render_shell_model_popover_backdrop(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.motion_lab.full_window || !self.motion_lab.is_model_popover_open() {
            return None;
        }
        Some(
            deferred(
                div()
                    .id("motion-shell-model-popover-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.motion_lab_dismiss_model_popover(window, cx);
                    })),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    pub(crate) fn render_shell_model_selector(
        &self,
        p: &OledPalette,
        geom: ShellFrameGeometry,
        toolbar_layout: ComposerToolbarLayout,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lab = &self.motion_lab;
        let active_idx = lab.active_demo_model_idx();
        let active_model = demo_model_option(active_idx);
        let popover_open = lab.is_model_popover_open();
        let vis = lab.model_popover.visuals(now, lab.shell_mode, reduced);
        let selected_ink = accent_label_ink(p);

        let (model_h, model_d) = lab.sample_shell_control(ShellControl::ComposerModel, now, reduced);
        let trigger_vis = compute_shell_control_visuals(
            if popover_open { p.signal_soft } else { p.bg_2 },
            p.hover,
            model_h,
            model_d,
            lab.shell_mode,
            reduced,
        );
        let trigger_border = if popover_open {
            p.signal
        } else {
            lerp_rgba(p.line_strong, p.ink_3, model_h * 0.35)
        };
        let trigger_tip = format!(
            "{} · {} (local demo model)",
            active_model.name, active_model.effort
        );

        let trigger = Self::attach_shell_control_hover_release(
            div()
                .id("motion-shell-model-trigger")
                .h(px(SHELL_COMPOSER_MODEL_PILL_H_PX))
                .max_w(px(toolbar_layout.model_pill_max_w_px))
                .px(px(if toolbar_layout.show_model_name { 10. } else { 8. }))
                .rounded(px(8.))
                .bg(trigger_vis.bg_color)
                .border_1()
                .border_color(trigger_border)
                .opacity(trigger_vis.button_opacity)
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer(),
            ShellControl::ComposerModel,
            cx,
        )
        .tooltip(move |window, cx| Tooltip::new(trigger_tip.clone()).build(window, cx))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                let reduced = this.state.motion_spec().is_reduced();
                this.motion_lab.set_shell_control_press(
                    ShellControl::ComposerModel,
                    true,
                    Instant::now(),
                    reduced,
                );
                this.motion_lab_toggle_model_popover(window, cx);
            }),
        )
        .child(
            svg()
                .path(provider_svg_path(active_model.provider))
                .size(px(13.5))
                .text_color(p.provider_color(active_model.provider))
                .flex_shrink_0()
                .with_transformation(
                    Transformation::default()
                        .with_scaling(size(trigger_vis.icon_scale, trigger_vis.icon_scale))
                        .with_translation(point(px(0.), px(trigger_vis.icon_dy_px))),
                ),
        )
        .when(toolbar_layout.show_model_name, |d| {
            d.child(
                div()
                    .min_w_0()
                    .text_size(px(12.5))
                    .font_medium()
                    .text_color(if popover_open { selected_ink } else { p.ink_1 })
                    .truncate()
                    .child(active_model.name),
            )
        })
        .when(toolbar_layout.show_model_effort, |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(if popover_open { p.ink_2 } else { p.ink_3 })
                    .child(active_model.effort),
            )
        });

        let popover = if vis.visible {
            let popover_w = (geom.composer_w - 24.0).clamp(216.0, 268.0);
            let highlighted_idx = lab.model_popover.highlighted_idx;
            let hover_bg = p.hover;
            let shadow_color = if p.is_light {
                rgba(0x1212161E)
            } else {
                rgba(0x00000066)
            };

            let rows: Vec<AnyElement> = DEMO_MODELS
                .iter()
                .enumerate()
                .map(|(idx, opt)| {
                    let is_selected = idx == active_idx;
                    let is_highlighted = idx == highlighted_idx;
                    let highlight_t = lab
                        .model_popover
                        .sample_row_highlight(idx, now, lab.shell_mode, reduced);
                    let rest_bg = if is_selected { p.bg_3 } else { p.bg_2 };
                    let row_bg = lerp_rgba(rest_bg, p.signal_soft, highlight_t);
                    let row_border = lerp_rgba(rgba(0x00000000), p.signal, highlight_t);
                    let name_color = lerp_rgba(p.ink_1, selected_ink, highlight_t);
                    let detail_color = lerp_rgba(p.ink_3, p.ink_2, highlight_t);

                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "motion-shell-model-opt-{idx}-{}",
                            opt.id
                        ))))
                        .w_full()
                        .h(px(30.))
                        .px_2()
                        .rounded(px(6.))
                        .bg(row_bg)
                        .border_1()
                        .border_color(row_border)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(vis.interactive, |d| {
                            d.cursor_pointer()
                                .when(!is_highlighted && highlight_t < 0.01, |s| {
                                    s.hover(move |h| h.bg(hover_bg))
                                })
                                .active(|s| s.opacity(0.84))
                                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                    if *over {
                                        let mode = this.motion_lab.shell_mode;
                                        let reduced = this.state.motion_spec().is_reduced();
                                        if this.motion_lab.model_popover.set_highlight_animated(
                                            idx,
                                            Instant::now(),
                                            mode,
                                            reduced,
                                        ) {
                                            cx.notify();
                                        }
                                    }
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.motion_lab_select_demo_model(idx, window, cx);
                                    }),
                                )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    svg()
                                        .path(provider_svg_path(opt.provider))
                                        .size(px(12.5))
                                        .text_color(p.provider_color(opt.provider))
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .when(is_selected || is_highlighted, |d| d.font_medium())
                                        .text_color(name_color)
                                        .truncate()
                                        .child(opt.name),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(detail_color)
                                        .child(opt.detail),
                                )
                                .child(
                                    div()
                                        .w(px(13.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(is_selected, |d| {
                                            d.child(
                                                svg()
                                                    .path("icons/check.svg")
                                                    .size(px(11.5))
                                                    .text_color(selected_ink),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element()
                })
                .collect();

            let panel = div()
                .id("motion-shell-model-popover")
                .absolute()
                .bottom_full()
                .left_0()
                .mb(px((SHELL_POPOVER_SLIDE_PX - vis.slide_y_px).max(0.0)))
                .w(px(popover_w))
                .rounded(px(9.))
                .bg(p.bg_2)
                .border_1()
                .border_color(p.line_strong)
                .opacity(vis.opacity)
                .shadow(vec![compute_overlay_shadow(shadow_color, 6.0, 16.0, vis)])
                .overflow_hidden()
                .flex()
                .flex_col()
                .when(vis.interactive, |d| {
                    d.occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                })
                .child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1p5()
                        .bg(p.bg_1)
                        .border_b_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_medium()
                                .text_color(p.ink_2)
                                .child("Demo model"),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(p.ink_3)
                                .child("Local only"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .p_1()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .children(rows),
                )
                .child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_1()
                        .bg(p.bg_1)
                        .border_t_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(popover_footer_hint(p, "Up/Down", "Move"))
                                .child(popover_footer_hint(p, "Enter", "Select")),
                        )
                        .child(popover_footer_hint(p, "Esc", "Close")),
                );

            Some(deferred(panel).with_priority(5).into_any_element())
        } else {
            None
        };

        div()
            .relative()
            .flex_shrink_0()
            .child(trigger)
            .children(popover)
            .into_any_element()
    }
}

fn popover_footer_hint(p: &OledPalette, key: &str, label: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(kbd_chip(p, key))
        .child(
            div()
                .text_size(px(10.))
                .text_color(p.ink_3)
                .child(label.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_lab::MotionLab;
    use crate::state::PlaygroundState;
    use std::time::Duration;

    #[test]
    fn demo_model_selector_is_local_only_supports_keyboard_wrap_confirm_and_dismiss() {
        let pg_state = PlaygroundState::new(false);
        let initial_pg_model_idx = pg_state.selected_model_idx;
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Session 0 defaults to GPT-6.3 Astra (index 0, Med) and draft is preserved throughout.
        lab.set_active_session_draft("Keep this unsent draft".into(), t0, false);
        assert_eq!(lab.active_demo_model_idx(), 0);
        assert_eq!(lab.active_demo_model().name, "GPT-6.3 Astra");
        assert_eq!(lab.active_demo_model().effort, "Med");
        assert_eq!(lab.active_demo_model().provider, Provider::OpenAI);

        // Open popover: highlight syncs to active model.
        lab.open_model_popover(t0, false);
        assert!(lab.is_model_popover_open());
        assert_eq!(lab.model_popover.highlighted_idx, 0);

        // Up wraps cleanly to last model; Down moves forward and wraps back.
        assert!(lab.move_model_popover_highlight(-1));
        assert_eq!(lab.model_popover.highlighted_idx, DEMO_MODELS.len() - 1);
        assert!(lab.move_model_popover_highlight(1));
        assert_eq!(lab.model_popover.highlighted_idx, 0);
        assert!(lab.move_model_popover_highlight(2));
        assert_eq!(lab.model_popover.highlighted_idx, 2);
        // Active selected mark stays on index 0 until confirmed.
        assert_eq!(lab.active_demo_model_idx(), 0);

        // Esc / dismiss closes without changing selected model and preserves draft.
        let t1 = t0 + Duration::from_millis(40);
        assert!(lab.close_model_popover(t1, false));
        assert!(!lab.is_model_popover_open());
        assert_eq!(lab.active_demo_model_idx(), 0);
        assert_eq!(lab.active_session_draft(), "Keep this unsent draft");

        // Reopen, move Down twice, Enter confirms index 2 (GPT-5.4) locally without touching PlaygroundState.
        let t2 = t1 + Duration::from_millis(20);
        lab.open_model_popover(t2, false);
        assert!(lab.move_model_popover_highlight(1));
        assert!(lab.move_model_popover_highlight(1));
        assert_eq!(lab.model_popover.highlighted_idx, 2);
        assert!(lab.confirm_model_popover(t2 + Duration::from_millis(10), false));
        assert!(!lab.is_model_popover_open());
        assert_eq!(lab.active_demo_model_idx(), 2);
        assert_eq!(lab.active_demo_model().name, "GPT-5.4");
        assert_eq!(lab.active_session_draft(), "Keep this unsent draft");
        assert_eq!(pg_state.selected_model_idx, initial_pg_model_idx);

        // Local mock send uses the selected local demo model.
        let send_t = t2 + Duration::from_millis(20);
        let run_id = lab
            .start_shell_send("Verify selected model", send_t, false)
            .expect("send starts");
        let turn = lab
            .shell_turns
            .iter()
            .find(|t| t.run_id == run_id)
            .expect("turn recorded");
        assert_eq!(turn.model_name, "GPT-5.4");
        assert_eq!(turn.provider, Provider::OpenAI);
        assert!(turn.reply.contains("GPT-5.4"));

        // Switching sessions isolates per-session demo model and closes any open popover.
        lab.open_model_popover(send_t, false);
        assert!(lab.is_model_popover_open());
        let _ = lab.switch_shell_session(2, Some("s0 next".into()), send_t, false);
        assert!(!lab.is_model_popover_open());
        assert_eq!(lab.active_demo_model().name, "Gemini 3.1 Pro");
        let _ = lab.switch_shell_session(0, None, send_t, false);
        assert_eq!(lab.active_demo_model().name, "GPT-5.4");
        assert_eq!(lab.active_session_draft(), "s0 next");
    }

    #[test]
    fn keystroke_routing_and_escape_precedence_dismiss_topmost_before_leaving_lab() {
        let parse = |spec: &'static str| Keystroke::parse(spec).expect("valid keystroke");

        // Topmost Escape order: Command Palette -> Model Popover -> Narrow Sidebar -> Exit Lab.
        assert_eq!(
            resolve_shell_escape_target(true, true, true, true),
            ShellEscapeOutcome::DismissCommandPalette
        );
        assert_eq!(
            resolve_shell_escape_target(false, true, true, true),
            ShellEscapeOutcome::DismissModelPopover
        );
        assert_eq!(
            resolve_shell_escape_target(false, false, true, true),
            ShellEscapeOutcome::CloseNarrowSidebar
        );
        assert_eq!(
            resolve_shell_escape_target(false, false, false, true),
            ShellEscapeOutcome::ExitLab
        );
        assert_eq!(
            resolve_shell_escape_target(false, false, true, false),
            ShellEscapeOutcome::ExitLab
        );

        // When model popover is open, Up/Down/Enter/Esc route to popover while Ctrl+K and Ctrl+B stay live.
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("up"), false, true),
            Some(ShellKeyIntent::ModelPopoverMoveSelection(-1))
        );
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("down"), false, true),
            Some(ShellKeyIntent::ModelPopoverMoveSelection(1))
        );
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("enter"), false, true),
            Some(ShellKeyIntent::ModelPopoverConfirm)
        );
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("escape"), false, true),
            Some(ShellKeyIntent::ModelPopoverDismiss)
        );
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("ctrl-k"), false, true),
            Some(ShellKeyIntent::ToggleCommandPalette)
        );
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("ctrl-b"), false, true),
            Some(ShellKeyIntent::ToggleSidebar)
        );
        // Shift+Enter does not confirm the model popover.
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("shift-enter"), false, true),
            Some(ShellKeyIntent::Passthrough)
        );
        // Command palette open always takes priority over model popover.
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("escape"), true, true),
            None
        );
        assert_eq!(
            route_full_window_keystroke_with_popovers(&parse("down"), true, true),
            None
        );
    }

    #[test]
    fn fluid_popover_and_palette_animate_open_close_interruptibly_without_idle_loops() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Idle initially: no display frames requested.
        assert!(!lab.should_request_display_frame(t0, false));

        // 1. Model popover open -> smooth fade + anchored upward slide.
        lab.open_model_popover(t0, false);
        assert!(lab.should_request_display_frame(t0, false));
        let mid_open = t0 + Duration::from_millis(45);
        let vis_open = lab.model_popover.visuals(mid_open, lab.shell_mode, false);
        assert!(vis_open.visible && vis_open.interactive && vis_open.animating);
        assert!(vis_open.opacity > 0.0 && vis_open.opacity < 1.0);
        assert!(vis_open.slide_y_px > 0.0 && vis_open.slide_y_px < SHELL_POPOVER_SLIDE_PX);

        // Interrupt mid-open with close: continuity preserved (no jump to 1.0), non-interactive during fade-out.
        assert!(lab.close_model_popover(mid_open, false));
        let at_turn = lab.model_popover.visuals(mid_open, lab.shell_mode, false);
        assert!(at_turn.visible && !at_turn.interactive);
        assert!((at_turn.progress - vis_open.progress).abs() < 1e-4);

        let mid_close = mid_open + Duration::from_millis(35);
        let vis_close = lab.model_popover.visuals(mid_close, lab.shell_mode, false);
        assert!(vis_close.visible && !vis_close.interactive);
        assert!(vis_close.progress < at_turn.progress);

        // Interrupt mid-close by reopening: reverses cleanly without snapping to 0.0.
        lab.open_model_popover(mid_close, false);
        let at_reopen = lab.model_popover.visuals(mid_close, lab.shell_mode, false);
        assert!(at_reopen.visible && at_reopen.interactive);
        assert!((at_reopen.progress - vis_close.progress).abs() < 1e-4);

        // Settles cleanly open with zero idle frames.
        let settled_open = mid_close + Duration::from_millis(220);
        let vis_settled = lab.model_popover.visuals(settled_open, lab.shell_mode, false);
        assert!(vis_settled.visible && vis_settled.interactive && !vis_settled.animating);
        assert_eq!(vis_settled.opacity, 1.0);
        assert_eq!(vis_settled.slide_y_px, 0.0);
        assert!(!lab.should_request_display_frame(settled_open, false));

        // Close to full settle -> unmounts cleanly with zero idle frames.
        assert!(lab.close_model_popover(settled_open, false));
        let settled_closed = settled_open + Duration::from_millis(200);
        let vis_gone = lab.model_popover.visuals(settled_closed, lab.shell_mode, false);
        assert!(!vis_gone.visible && !vis_gone.interactive && !vis_gone.animating);
        assert!(!lab.should_request_display_frame(settled_closed, false));

        // 2. Command palette open & close in full-window Fluid mode.
        let p0 = settled_closed;
        lab.open_command_palette_transition(p0, false);
        let p_mid = p0 + Duration::from_millis(50);
        assert!(lab.should_request_display_frame(p_mid, false));
        let p_vis = lab.sample_command_palette_visuals(true, p_mid, false);
        assert!(p_vis.visible && p_vis.interactive && p_vis.animating);
        assert!(p_vis.opacity > 0.0 && p_vis.opacity < 1.0);
        assert!(p_vis.slide_y_px < 0.0 && p_vis.slide_y_px > -SHELL_PALETTE_SLIDE_PX);
        assert!((p_vis.backdrop_opacity_scale - p_vis.opacity).abs() < 1e-4);

        // Interrupt mid-open with close snapshot -> continues smoothly downward to 0 and unmounts.
        let snap = PaletteCloseSnapshot {
            query: "dark".into(),
            results: Vec::new(),
            selected_index: 0,
        };
        lab.close_command_palette_transition(Some(snap), p_mid, false);
        let p_turn = lab.sample_command_palette_visuals(false, p_mid, false);
        assert!(p_turn.visible && !p_turn.interactive);
        assert!((p_turn.progress - p_vis.progress).abs() < 1e-4);
        assert!(lab.palette_close_snapshot().is_some());

        let p_settled = p_mid + Duration::from_millis(200);
        let p_done = lab.sample_command_palette_visuals(false, p_settled, false);
        assert!(!p_done.visible && !p_done.animating);
        assert!(!lab.should_request_display_frame(p_settled, false));
    }

    #[test]
    fn crisp_reduced_and_outside_full_window_are_immediate_with_no_idle_loops() {
        let t0 = Instant::now();

        // Crisp mode: immediate open/close for both popover and command palette, zero animation frames.
        let mut crisp = MotionLab::new(true);
        crisp.set_shell_mode(ShellMotionMode::Crisp, t0, false);
        crisp.open_model_popover(t0, false);
        let c_open = crisp.model_popover.visuals(t0, crisp.shell_mode, false);
        assert_eq!(c_open, OverlayTransitionVisuals::instant(true));
        assert!(!crisp.should_request_display_frame(t0, false));
        assert!(crisp.close_model_popover(t0, false));
        let c_closed = crisp.model_popover.visuals(t0, crisp.shell_mode, false);
        assert_eq!(c_closed, OverlayTransitionVisuals::instant(false));
        assert!(!crisp.should_request_display_frame(t0, false));

        crisp.open_command_palette_transition(t0, false);
        assert_eq!(
            crisp.sample_command_palette_visuals(true, t0, false),
            OverlayTransitionVisuals::instant(true)
        );
        assert!(!crisp.should_request_display_frame(t0, false));
        crisp.close_command_palette_transition(
            Some(PaletteCloseSnapshot {
                query: "x".into(),
                results: Vec::new(),
                selected_index: 0,
            }),
            t0,
            false,
        );
        assert_eq!(
            crisp.sample_command_palette_visuals(false, t0, false),
            OverlayTransitionVisuals::instant(false)
        );
        assert!(crisp.palette_close_snapshot().is_none());
        assert!(!crisp.should_request_display_frame(t0, false));

        // Reduced motion in Fluid mode: immediate, no slide, no idle frames.
        let mut reduced_lab = MotionLab::new(true);
        reduced_lab.open_model_popover(t0, true);
        assert_eq!(
            reduced_lab
                .model_popover
                .visuals(t0, reduced_lab.shell_mode, true),
            OverlayTransitionVisuals::instant(true)
        );
        assert!(!reduced_lab.should_request_display_frame(t0, true));
        assert!(reduced_lab.close_model_popover(t0, true));
        assert_eq!(
            reduced_lab
                .model_popover
                .visuals(t0, reduced_lab.shell_mode, true),
            OverlayTransitionVisuals::instant(false)
        );
        assert!(!reduced_lab.should_request_display_frame(t0, true));

        // Switching Fluid -> Crisp mid-flight snaps immediately and clears close snapshots.
        let mut mid_switch = MotionLab::new(true);
        mid_switch.open_command_palette_transition(t0, false);
        let t_mid = t0 + Duration::from_millis(30);
        mid_switch.close_command_palette_transition(
            Some(PaletteCloseSnapshot {
                query: "tab".into(),
                results: Vec::new(),
                selected_index: 0,
            }),
            t_mid,
            false,
        );
        assert!(mid_switch.should_request_display_frame(t_mid, false));
        mid_switch.set_shell_mode(ShellMotionMode::Crisp, t_mid, false);
        assert!(!mid_switch.should_request_display_frame(t_mid, false));
        assert!(mid_switch.palette_close_snapshot().is_none());
        assert_eq!(
            mid_switch.sample_command_palette_visuals(false, t_mid, false),
            OverlayTransitionVisuals::instant(false)
        );

        // Outside full-window Motion Lab: command palette stays strictly instant.
        let mut outside = MotionLab::new(false);
        outside.open_command_palette_transition(t0, false);
        assert_eq!(
            outside.sample_command_palette_visuals(true, t0, false),
            OverlayTransitionVisuals::instant(true)
        );
        assert_eq!(
            outside.sample_command_palette_visuals(false, t0, false),
            OverlayTransitionVisuals::instant(false)
        );
    }

    #[test]
    fn model_popover_directional_shadow_tracks_visibility_and_faster_exit() {
        assert!(SHELL_POPOVER_CLOSE_FLUID_MS < SHELL_POPOVER_OPEN_FLUID_MS);
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        let base_shadow = rgba(0x00000066);

        lab.open_model_popover(t0, false);
        let early = lab
            .model_popover
            .visuals(t0 + Duration::from_millis(25), lab.shell_mode, false);
        let late = lab
            .model_popover
            .visuals(t0 + Duration::from_millis(90), lab.shell_mode, false);
        let settled = lab
            .model_popover
            .visuals(t0 + Duration::from_millis(200), lab.shell_mode, false);

        assert!(early.shadow_opacity_scale > 0.0 && early.shadow_opacity_scale < late.shadow_opacity_scale);
        assert!(late.shadow_opacity_scale < settled.shadow_opacity_scale);
        assert_eq!(settled.shadow_opacity_scale, 1.0);
        assert_eq!(settled.shadow_depth_scale, 1.0);

        let s_early = compute_overlay_shadow(base_shadow, 6.0, 16.0, early);
        let s_late = compute_overlay_shadow(base_shadow, 6.0, 16.0, late);
        let s_settled = compute_overlay_shadow(base_shadow, 6.0, 16.0, settled);
        let s_instant =
            compute_overlay_shadow(base_shadow, 6.0, 16.0, OverlayTransitionVisuals::instant(true));
        let early_y: f32 = s_early.offset.y.into();
        let late_y: f32 = s_late.offset.y.into();
        let settled_y: f32 = s_settled.offset.y.into();
        let early_blur: f32 = s_early.blur_radius.into();
        let settled_blur: f32 = s_settled.blur_radius.into();
        assert!(early_y > 0.0 && early_y < late_y && late_y < settled_y);
        assert!(early_blur < settled_blur);
        assert_eq!(s_settled, s_instant);

        // Exit is faster than entrance and clears cleanly with zero idle frames.
        let t_close = t0 + Duration::from_millis(220);
        assert!(lab.close_model_popover(t_close, false));
        let close_mid = lab
            .model_popover
            .visuals(t_close + Duration::from_millis(45), lab.shell_mode, false);
        assert!(close_mid.shadow_opacity_scale < 1.0 && close_mid.shadow_opacity_scale > 0.0);
        let t_gone = t_close + Duration::from_millis(SHELL_POPOVER_CLOSE_FLUID_MS as u64 + 10);
        let gone = lab.model_popover.visuals(t_gone, lab.shell_mode, false);
        assert!(!gone.visible && gone.shadow_opacity_scale == 0.0);
        assert!(!lab.should_request_display_frame(t_gone, false));
    }

    #[test]
    fn model_popover_active_row_tint_transitions_on_arrows_hover_interruptions_and_snaps_instant() {
        assert!((130.0..=180.0).contains(&SHELL_POPOVER_ROW_TINT_FLUID_MS));
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        lab.open_model_popover(t0, false);
        let t_open = t0 + Duration::from_millis(200);
        assert!(!lab.should_request_display_frame(t_open, false));
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(0, t_open, lab.shell_mode, false),
            1.0
        );
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(1, t_open, lab.shell_mode, false),
            0.0
        );

        // Arrow key down animates row 0 out and row 1 in smoothly.
        assert!(
            lab.model_popover
                .move_highlight_animated(1, t_open, lab.shell_mode, false)
        );
        let t_mid = t_open + Duration::from_millis(50);
        assert!(lab.should_request_display_frame(t_mid, false));
        let r0_mid = lab
            .model_popover
            .sample_row_highlight(0, t_mid, lab.shell_mode, false);
        let r1_mid = lab
            .model_popover
            .sample_row_highlight(1, t_mid, lab.shell_mode, false);
        assert!(r0_mid > 0.0 && r0_mid < 1.0);
        assert!(r1_mid > 0.0 && r1_mid < 1.0);

        // Mid-flight hover interruption onto row 3 preserves row 1 continuity without jump.
        assert!(
            lab.model_popover
                .set_highlight_animated(3, t_mid, lab.shell_mode, false)
        );
        let r1_turn = lab
            .model_popover
            .sample_row_highlight(1, t_mid, lab.shell_mode, false);
        assert!((r1_turn - r1_mid).abs() < 1e-4);

        let t_settled = t_mid + Duration::from_millis(200);
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(1, t_settled, lab.shell_mode, false),
            0.0
        );
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(3, t_settled, lab.shell_mode, false),
            1.0
        );
        assert!(!lab.should_request_display_frame(t_settled, false));

        // Crisp mode and reduced motion snap immediately with zero display frames.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_settled, false);
        assert!(
            lab.model_popover
                .move_highlight_animated(-1, t_settled, lab.shell_mode, false)
        );
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(2, t_settled, lab.shell_mode, false),
            1.0
        );
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(3, t_settled, lab.shell_mode, false),
            0.0
        );
        assert!(!lab.should_request_display_frame(t_settled, false));

        lab.set_shell_mode(ShellMotionMode::Fluid, t_settled, true);
        assert!(
            lab.model_popover
                .set_highlight_animated(4, t_settled, lab.shell_mode, true)
        );
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(4, t_settled, lab.shell_mode, true),
            1.0
        );
        assert!(!lab.should_request_display_frame(t_settled, true));

        // Legacy untimed highlight setter stays synced with row tint tracks.
        assert!(lab.set_model_popover_highlight(1));
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(1, t_settled, ShellMotionMode::Fluid, false),
            1.0
        );
        assert_eq!(
            lab.model_popover
                .sample_row_highlight(4, t_settled, ShellMotionMode::Fluid, false),
            0.0
        );
    }
}
