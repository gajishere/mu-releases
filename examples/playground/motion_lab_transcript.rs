//! Full-window Motion Lab transcript polish:
//! 1) Subtle `ScalarTrack`-driven message arrival + hover-delete removal on local mock turns
//!    (never deleting active generations).
//! 2) Interactive collapsible tool activity cards in the transcript with animated
//!    Running -> Success / Stopped transitions via local runs or direct replay.
//! 3) Arrow-only Earlier / Latest smooth scroll controls (interruptible, cancelled by manual wheel,
//!    preserving per-session scroll offset and auto-follow).
//! All tracks snap instantaneously under Crisp mode or reduced motion with zero idle dirty frames.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, BoxShadow, Context, Div, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Rgba, StatefulInteractiveElement as _, Styled, Transformation,
    component::{StyledExt as _, tooltip::Tooltip},
    div, point, prelude::FluentBuilder as _, px, relative, size, svg,
};

use crate::PlaygroundApp;
use crate::ui::palette::OledPalette;
use crate::ui::transcript_nav::{LATEST_PILL_THRESHOLD_PX, is_near_bottom};

use super::{
    MotionLab, SHELL_CONTROL_HOVER_IN_FLUID_MS, SHELL_CONTROL_HOVER_OUT_FLUID_MS,
    SHELL_CONTROL_PRESS_IN_FLUID_MS, SHELL_CONTROL_PRESS_OUT_FLUID_MS, SHELL_SESSIONS,
    SHELL_TURN_ENTER_MS, ScalarTrack, ShellMotionMode, ShellTurn, compute_shell_control_visuals,
    lerp_rgba,
};

pub(super) const TURN_REMOVE_FLUID_MS: f32 = 200.0;
pub(super) const TURN_HOVER_FLUID_MS: f32 = 130.0;
pub(super) const TOOL_EXPAND_FLUID_MS: f32 = 200.0;
pub(super) const TOOL_STATUS_FLUID_MS: f32 = 220.0;
pub(super) const TOOL_REPLAY_DURATION: Duration = Duration::from_millis(1300);
pub(super) const TOOL_RUNNING_MAX_ANIM: Duration = Duration::from_secs(12);
pub(super) const TOOL_PROGRESS_SWEEP_SECS: f32 = 1.18;
pub(super) const TOOL_PROGRESS_HOLD_SECS: f32 = 0.12;
pub(super) const TOOL_PROGRESS_CYCLE_SECS: f32 =
    TOOL_PROGRESS_SWEEP_SECS + TOOL_PROGRESS_HOLD_SECS;
pub(super) const TOOL_BODY_MAX_H_PX: f32 = 112.0;
pub(super) const TOOL_CARD_CORNER_RADIUS_PX: f32 = 8.0;
pub(super) const TOOL_CARD_BORDER_PX: f32 = 1.0;
/// Full-width bottom progress strip height (flush to the inner bottom border, zero gap).
pub(super) const TOOL_PROGRESS_HEIGHT_PX: f32 = 2.0;
/// Full-height rounded backing painted inside the 2px overflow-hidden bottom strip so only the
/// bottom 2px slice of the rounded corner arc is visible without GPUI clamping the corner radius.
pub(super) const TOOL_PROGRESS_ARC_HEIGHT_PX: f32 = TOOL_CARD_CORNER_RADIUS_PX * 2.0;
/// Inner corner radius inside the card's 1px border so the progress arc stays concentric with the
/// outer 8px card corners without sticking out or leaving a gap.
pub(super) const TOOL_PROGRESS_INNER_RADIUS_PX: f32 =
    TOOL_CARD_CORNER_RADIUS_PX - TOOL_CARD_BORDER_PX;
pub(super) const SMOOTH_SCROLL_MIN_MS: f32 = 200.0;
pub(super) const SMOOTH_SCROLL_MAX_MS: f32 = 320.0;
pub(super) const SCROLL_TOP_THRESHOLD_PX: f32 = 14.0;

fn fluid_ms(ms: f32, mode: ShellMotionMode) -> f32 {
    match mode {
        ShellMotionMode::Fluid => ms,
        ShellMotionMode::Crisp => 0.0,
    }
}

#[derive(Debug, Clone)]
pub(super) struct TurnMotionState {
    pub(super) enter_track: ScalarTrack,
    pub(super) remove_track: ScalarTrack,
    pub(super) hover_track: ScalarTrack,
    pub(super) delete_hover_track: ScalarTrack,
    pub(super) hovered: bool,
    pub(super) delete_hovered: bool,
    pub(super) removing: bool,
}

impl TurnMotionState {
    pub(super) fn settled() -> Self {
        Self {
            enter_track: ScalarTrack::settled(1.0),
            remove_track: ScalarTrack::settled(0.0),
            hover_track: ScalarTrack::settled(0.0),
            delete_hover_track: ScalarTrack::settled(0.0),
            hovered: false,
            delete_hovered: false,
            removing: false,
        }
    }

    pub(super) fn new_entering(now: Instant, mode: ShellMotionMode, reduced: bool) -> Self {
        let mut enter_track = ScalarTrack::settled(1.0);
        enter_track.restart(0.0, 1.0, now, fluid_ms(SHELL_TURN_ENTER_MS, mode), reduced);
        Self {
            enter_track,
            ..Self::settled()
        }
    }

    pub(super) fn is_animating(&self, now: Instant, reduced: bool) -> bool {
        self.enter_track.is_animating(now, reduced)
            || self.remove_track.is_animating(now, reduced)
            || self.hover_track.is_animating(now, reduced)
            || self.delete_hover_track.is_animating(now, reduced)
    }

    pub(super) fn snap_to_target(&mut self) {
        self.enter_track.snap_to_target();
        self.remove_track.snap_to_target();
        self.hover_track.snap_to_target();
        self.delete_hover_track.snap_to_target();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TurnArrivalVisuals {
    pub(super) opacity: f32,
    pub(super) offset_y_px: f32,
}

pub(super) fn compute_turn_arrival_visuals(
    enter_t: f32,
    mode: ShellMotionMode,
    reduced: bool,
) -> TurnArrivalVisuals {
    if reduced || mode == ShellMotionMode::Crisp {
        return TurnArrivalVisuals {
            opacity: 1.0,
            offset_y_px: 0.0,
        };
    }
    let t = enter_t.clamp(0.0, 1.0);
    if t >= 0.999 {
        return TurnArrivalVisuals {
            opacity: 1.0,
            offset_y_px: 0.0,
        };
    }
    TurnArrivalVisuals {
        opacity: 0.20 + 0.80 * t,
        offset_y_px: 6.0 * (1.0 - t),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TurnRemovalVisuals {
    pub(super) visible: bool,
    pub(super) opacity: f32,
    pub(super) offset_y_px: f32,
    pub(super) max_h_px: f32,
}

pub(super) fn compute_turn_removal_visuals(
    removing: bool,
    remove_t: f32,
    collapse_ceiling_px: f32,
    mode: ShellMotionMode,
    reduced: bool,
) -> TurnRemovalVisuals {
    if !removing {
        return TurnRemovalVisuals {
            visible: true,
            opacity: 1.0,
            offset_y_px: 0.0,
            max_h_px: collapse_ceiling_px,
        };
    }
    if reduced || mode == ShellMotionMode::Crisp {
        return TurnRemovalVisuals {
            visible: false,
            opacity: 0.0,
            offset_y_px: 0.0,
            max_h_px: 0.0,
        };
    }
    let t = remove_t.clamp(0.0, 1.0);
    if t >= 0.999 {
        return TurnRemovalVisuals {
            visible: false,
            opacity: 0.0,
            offset_y_px: -8.0,
            max_h_px: 0.0,
        };
    }
    TurnRemovalVisuals {
        visible: true,
        opacity: (1.0 - t).powf(1.25).clamp(0.0, 1.0),
        offset_y_px: -8.0 * t,
        max_h_px: (collapse_ceiling_px * (1.0 - t)).max(0.0),
    }
}

pub(super) fn estimate_turn_collapse_height_px(prompt: &str, reply: &str) -> f32 {
    let prompt_lines = prompt.lines().count().max(1) + prompt.len() / 56;
    let reply_lines = reply.lines().count().max(1) + reply.len() / 68;
    180.0 + (prompt_lines as f32 * 22.0) + (reply_lines as f32 * 22.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ToolCardId {
    SessionSample(usize),
    LocalTurn(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolCardStatus {
    Running,
    Success,
    Stopped,
}

impl ToolCardStatus {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Success => "Success",
            Self::Stopped => "Stopped",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ToolCardState {
    pub(super) expanded: bool,
    pub(super) expand_track: ScalarTrack,
    pub(super) status: ToolCardStatus,
    pub(super) prev_status: ToolCardStatus,
    pub(super) status_track: ScalarTrack,
    pub(super) running_started_at: Option<Instant>,
    pub(super) replay_gen: u64,
}

impl ToolCardState {
    pub(super) fn settled(status: ToolCardStatus) -> Self {
        Self {
            expanded: false,
            expand_track: ScalarTrack::settled(0.0),
            status,
            prev_status: status,
            status_track: ScalarTrack::settled(1.0),
            running_started_at: None,
            replay_gen: 0,
        }
    }

    pub(super) fn new_running(now: Instant, mode: ShellMotionMode, reduced: bool) -> Self {
        let mut status_track = ScalarTrack::settled(1.0);
        status_track.restart(0.0, 1.0, now, fluid_ms(TOOL_STATUS_FLUID_MS, mode), reduced);
        Self {
            expanded: false,
            expand_track: ScalarTrack::settled(0.0),
            status: ToolCardStatus::Running,
            prev_status: ToolCardStatus::Running,
            status_track,
            running_started_at: Some(now),
            replay_gen: 0,
        }
    }

    pub(super) fn toggle_expanded(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        self.expanded = !self.expanded;
        let target = if self.expanded { 1.0 } else { 0.0 };
        self.expand_track
            .set(target, now, fluid_ms(TOOL_EXPAND_FLUID_MS, mode), reduced);
    }

    pub(super) fn set_status(
        &mut self,
        next: ToolCardStatus,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if self.status == next && next != ToolCardStatus::Running {
            return false;
        }
        self.prev_status = self.status;
        self.status = next;
        self.running_started_at = if next == ToolCardStatus::Running {
            Some(now)
        } else {
            None
        };
        self.status_track
            .restart(0.0, 1.0, now, fluid_ms(TOOL_STATUS_FLUID_MS, mode), reduced);
        true
    }

    pub(super) fn start_replay(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> u64 {
        self.replay_gen = self.replay_gen.wrapping_add(1).max(1);
        let _ = self.set_status(ToolCardStatus::Running, now, mode, reduced);
        self.replay_gen
    }

    pub(super) fn complete_replay(
        &mut self,
        replay_gen: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if self.replay_gen != replay_gen || self.status != ToolCardStatus::Running {
            return false;
        }
        self.set_status(ToolCardStatus::Success, now, mode, reduced)
    }

    pub(super) fn stop_replay(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if self.status != ToolCardStatus::Running {
            return false;
        }
        self.replay_gen = self.replay_gen.wrapping_add(1).max(1);
        self.set_status(ToolCardStatus::Stopped, now, mode, reduced)
    }

    pub(super) fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if reduced || mode == ShellMotionMode::Crisp {
            return false;
        }
        let running_anim = self.status == ToolCardStatus::Running
            && self
                .running_started_at
                .is_some_and(|s| now.saturating_duration_since(s) < TOOL_RUNNING_MAX_ANIM);
        self.expand_track.is_animating(now, reduced)
            || self.status_track.is_animating(now, reduced)
            || running_anim
    }

    pub(super) fn snap_to_target(&mut self) {
        self.expand_track.snap_to_target();
        self.status_track.snap_to_target();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ToolCardProgressLayout {
    pub(super) visible: bool,
    #[allow(dead_code)]
    pub(super) anchored_after_details: bool,
    #[allow(dead_code)]
    pub(super) reserves_flow_height: bool,
    #[allow(dead_code)]
    pub(super) inset_x_px: f32,
    #[allow(dead_code)]
    pub(super) bottom_offset_px: f32,
    pub(super) height_px: f32,
    pub(super) arc_height_px: f32,
    pub(super) corner_radius_px: f32,
    pub(super) fill_fraction: f32,
}

pub(super) fn compute_tool_card_progress_layout(
    visible: bool,
    progress_fraction: f32,
) -> ToolCardProgressLayout {
    ToolCardProgressLayout {
        visible,
        anchored_after_details: true,
        reserves_flow_height: false,
        inset_x_px: 0.0,
        bottom_offset_px: 0.0,
        height_px: TOOL_PROGRESS_HEIGHT_PX,
        arc_height_px: TOOL_PROGRESS_ARC_HEIGHT_PX,
        corner_radius_px: TOOL_PROGRESS_INNER_RADIUS_PX,
        fill_fraction: if visible {
            progress_fraction.clamp(0.0, 1.0)
        } else {
            0.0
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ToolCardVisuals {
    #[allow(dead_code)]
    pub(super) expand_t: f32,
    pub(super) chevron_angle_rad: f32,
    pub(super) body_visible: bool,
    pub(super) body_max_h_px: f32,
    pub(super) body_opacity: f32,
    pub(super) body_offset_y_px: f32,
    pub(super) running_pulse: f32,
    #[allow(dead_code)]
    pub(super) progress_fraction: f32,
    pub(super) progress_layout: ToolCardProgressLayout,
    pub(super) badge_bg: Rgba,
    pub(super) badge_fg: Rgba,
    pub(super) border_color: Rgba,
}

fn status_colors(p: &OledPalette, status: ToolCardStatus) -> (Rgba, Rgba, Rgba) {
    match status {
        ToolCardStatus::Running => (p.signal_soft, p.signal_soft_fg, p.signal),
        ToolCardStatus::Success => (p.diff_add_bg, p.diff_add_fg, p.line),
        ToolCardStatus::Stopped => (p.warn_bg, p.warn_fg, p.warn_fg),
    }
}

pub(super) fn compute_tool_card_visuals(
    p: &OledPalette,
    state: &ToolCardState,
    now: Instant,
    mode: ShellMotionMode,
    reduced: bool,
) -> ToolCardVisuals {
    let fluid = mode == ShellMotionMode::Fluid && !reduced;
    let expand_t = if fluid {
        state.expand_track.sample(now, reduced).clamp(0.0, 1.0)
    } else if state.expanded {
        1.0
    } else {
        0.0
    };
    let status_t = if fluid {
        state.status_track.sample(now, reduced).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let (prev_bg, prev_fg, prev_border) = status_colors(p, state.prev_status);
    let (curr_bg, curr_fg, curr_border) = status_colors(p, state.status);
    let badge_bg = lerp_rgba(prev_bg, curr_bg, status_t);
    let badge_fg = lerp_rgba(prev_fg, curr_fg, status_t);
    let raw_border = lerp_rgba(prev_border, curr_border, status_t);
    let border_color = match state.status {
        ToolCardStatus::Running => lerp_rgba(p.line, raw_border, 0.55),
        ToolCardStatus::Stopped => lerp_rgba(p.line, raw_border, 0.45),
        ToolCardStatus::Success => lerp_rgba(raw_border, p.line, status_t),
    };

    let completing_from_running = fluid
        && state.status == ToolCardStatus::Success
        && state.prev_status == ToolCardStatus::Running
        && status_t < 0.999;

    let (running_pulse, progress_fraction) = if state.status == ToolCardStatus::Running {
        if fluid {
            let elapsed = state
                .running_started_at
                .map_or(0.0, |s| now.saturating_duration_since(s).as_secs_f32());
            let pulse = 0.45 + 0.55 * (0.5 + 0.5 * (elapsed * 4.8).sin());
            let phase = elapsed % TOOL_PROGRESS_CYCLE_SECS;
            let progress = if phase >= TOOL_PROGRESS_SWEEP_SECS {
                1.0
            } else {
                (phase / TOOL_PROGRESS_SWEEP_SECS).clamp(0.0, 1.0)
            };
            (pulse, progress)
        } else {
            (0.85, 0.55)
        }
    } else {
        (1.0, 1.0)
    };

    let progress_visible = state.status == ToolCardStatus::Running || completing_from_running;
    let progress_layout = compute_tool_card_progress_layout(progress_visible, progress_fraction);

    ToolCardVisuals {
        expand_t,
        chevron_angle_rad: expand_t * std::f32::consts::FRAC_PI_2,
        body_visible: state.expanded || (fluid && expand_t > 0.005),
        body_max_h_px: TOOL_BODY_MAX_H_PX * expand_t,
        body_opacity: if fluid {
            ((expand_t - 0.12) / 0.88).clamp(0.0, 1.0)
        } else {
            expand_t
        },
        body_offset_y_px: if fluid { -4.0 * (1.0 - expand_t) } else { 0.0 },
        running_pulse,
        progress_fraction,
        progress_layout,
        badge_bg,
        badge_fg,
        border_color,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScrollNavTarget {
    Earlier,
    Latest,
}

impl ScrollNavTarget {
    pub(super) const fn index(self) -> usize {
        match self {
            Self::Earlier => 0,
            Self::Latest => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum SmoothScrollStart {
    Instant { target_y: f32 },
    Animating { duration_ms: f32, generation: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ScrollNavVisibility {
    pub(super) show_earlier: bool,
    pub(super) show_latest: bool,
}

pub(super) fn compute_scroll_nav_visibility(offset_y: f32, max_y: f32) -> ScrollNavVisibility {
    if max_y <= 1.0 {
        return ScrollNavVisibility {
            show_earlier: false,
            show_latest: false,
        };
    }
    let distance_from_top = (-offset_y).max(0.0);
    ScrollNavVisibility {
        show_earlier: distance_from_top > SCROLL_TOP_THRESHOLD_PX,
        show_latest: !is_near_bottom(offset_y, max_y, LATEST_PILL_THRESHOLD_PX),
    }
}

#[derive(Debug, Clone)]
pub(super) struct SmoothScrollState {
    pub(super) active: bool,
    pub(super) session_idx: usize,
    pub(super) target_kind: ScrollNavTarget,
    pub(super) start_y: f32,
    pub(super) track: ScalarTrack,
    pub(super) generation: u64,
}

impl Default for SmoothScrollState {
    fn default() -> Self {
        Self {
            active: false,
            session_idx: 0,
            target_kind: ScrollNavTarget::Latest,
            start_y: 0.0,
            track: ScalarTrack::settled(1.0),
            generation: 0,
        }
    }
}

impl SmoothScrollState {
    fn effective_target_y(&self, max_y: f32) -> f32 {
        match self.target_kind {
            ScrollNavTarget::Earlier => 0.0,
            ScrollNavTarget::Latest => -max_y.max(0.0),
        }
    }

    pub(super) fn start(
        &mut self,
        session_idx: usize,
        kind: ScrollNavTarget,
        current_y: f32,
        max_y: f32,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> SmoothScrollStart {
        let effective_start_y = if self.active && self.session_idx == session_idx {
            self.sample(session_idx, max_y, now, reduced)
                .map_or(current_y, |(y, _)| y)
        } else {
            current_y
        };
        let goal_y = match kind {
            ScrollNavTarget::Earlier => 0.0,
            ScrollNavTarget::Latest => -max_y.max(0.0),
        };
        self.generation = self.generation.wrapping_add(1).max(1);
        self.session_idx = session_idx;
        self.target_kind = kind;

        if mode == ShellMotionMode::Crisp || reduced || (goal_y - effective_start_y).abs() < 1.0 {
            self.active = false;
            self.start_y = goal_y;
            self.track.snap_to(1.0);
            return SmoothScrollStart::Instant { target_y: goal_y };
        }

        let distance = (goal_y - effective_start_y).abs();
        let duration_ms = SMOOTH_SCROLL_MIN_MS
            + (distance / 800.0).clamp(0.0, 1.0) * (SMOOTH_SCROLL_MAX_MS - SMOOTH_SCROLL_MIN_MS);
        self.active = true;
        self.start_y = effective_start_y;
        self.track.restart(0.0, 1.0, now, duration_ms, false);
        SmoothScrollStart::Animating {
            duration_ms,
            generation: self.generation,
        }
    }

    pub(super) fn sample(
        &self,
        session_idx: usize,
        max_y: f32,
        now: Instant,
        reduced: bool,
    ) -> Option<(f32, bool)> {
        if !self.active || self.session_idx != session_idx {
            return None;
        }
        let target_y = self.effective_target_y(max_y);
        let u = self.track.sample(now, reduced).clamp(0.0, 1.0);
        let y = self.start_y + (target_y - self.start_y) * u;
        let finished = !self.track.is_animating(now, reduced) || u >= 0.9999;
        Some((y, finished))
    }

    pub(super) fn cancel(&mut self) {
        if self.active {
            self.active = false;
            self.generation = self.generation.wrapping_add(1).max(1);
            self.track.snap_to_target();
        }
    }

    pub(super) fn finish_if_generation(&mut self, generation: u64, max_y: f32) -> Option<f32> {
        if !self.active || self.generation != generation {
            return None;
        }
        let target_y = self.effective_target_y(max_y);
        self.active = false;
        self.start_y = target_y;
        self.track.snap_to(1.0);
        Some(target_y)
    }

    pub(super) fn is_in_flight_for(&self, session_idx: usize) -> bool {
        self.active && self.session_idx == session_idx
    }

    pub(super) fn is_animating(
        &self,
        session_idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        !reduced
            && mode == ShellMotionMode::Fluid
            && self.active
            && self.session_idx == session_idx
            && self.track.is_animating(now, reduced)
    }
}

pub(super) struct TranscriptLabState {
    pub(super) turn_states: HashMap<u64, TurnMotionState>,
    pub(super) session_tool_cards: [ToolCardState; SHELL_SESSIONS.len()],
    pub(super) turn_tool_cards: HashMap<u64, ToolCardState>,
    pub(super) smooth_scroll: SmoothScrollState,
    pub(super) nav_hover: [ScalarTrack; 2],
    pub(super) nav_press: [ScalarTrack; 2],
}

impl Default for TranscriptLabState {
    fn default() -> Self {
        Self {
            turn_states: HashMap::new(),
            session_tool_cards: std::array::from_fn(|_| {
                ToolCardState::settled(ToolCardStatus::Success)
            }),
            turn_tool_cards: HashMap::new(),
            smooth_scroll: SmoothScrollState::default(),
            nav_hover: [ScalarTrack::default(); 2],
            nav_press: [ScalarTrack::default(); 2],
        }
    }
}

impl TranscriptLabState {
    pub(super) fn on_turn_started(
        &mut self,
        run_id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        self.smooth_scroll.cancel();
        self.turn_states
            .insert(run_id, TurnMotionState::new_entering(now, mode, reduced));
        self.turn_tool_cards
            .insert(run_id, ToolCardState::new_running(now, mode, reduced));
    }

    pub(super) fn on_turn_completed(
        &mut self,
        run_id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        if let Some(card) = self.turn_tool_cards.get_mut(&run_id) {
            let _ = card.set_status(ToolCardStatus::Success, now, mode, reduced);
        }
        if let Some(state) = self.turn_states.get_mut(&run_id) {
            if state.hovered && !state.removing {
                state.hover_track.set(
                    1.0,
                    now,
                    fluid_ms(TURN_HOVER_FLUID_MS, mode),
                    reduced,
                );
            }
        }
    }

    pub(super) fn on_turn_stopped(
        &mut self,
        run_id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        if let Some(card) = self.turn_tool_cards.get_mut(&run_id) {
            let _ = card.set_status(ToolCardStatus::Stopped, now, mode, reduced);
        }
        if let Some(state) = self.turn_states.get_mut(&run_id) {
            if state.hovered && !state.removing {
                state.hover_track.set(
                    1.0,
                    now,
                    fluid_ms(TURN_HOVER_FLUID_MS, mode),
                    reduced,
                );
            }
        }
    }

    pub(super) fn on_session_switch(&mut self) {
        self.smooth_scroll.cancel();
        self.clear_transient_interactions();
    }

    pub(super) fn clear_transient_interactions(&mut self) {
        self.smooth_scroll.cancel();
        for track in &mut self.nav_hover {
            track.reset();
        }
        for track in &mut self.nav_press {
            track.reset();
        }
        for state in self.turn_states.values_mut() {
            state.hovered = false;
            state.delete_hovered = false;
            state.hover_track.reset();
            state.delete_hover_track.reset();
        }
    }

    pub(super) fn forget_turn(&mut self, run_id: u64) {
        self.turn_states.remove(&run_id);
        self.turn_tool_cards.remove(&run_id);
    }

    pub(super) fn is_turn_removing(&self, run_id: u64) -> bool {
        self.turn_states.get(&run_id).is_some_and(|s| s.removing)
    }

    pub(super) fn start_turn_removal(
        &mut self,
        run_id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        let state = self
            .turn_states
            .entry(run_id)
            .or_insert_with(TurnMotionState::settled);
        state.removing = true;
        state.hovered = false;
        state.delete_hovered = false;
        state.hover_track.reset();
        state.delete_hover_track.reset();
        state
            .remove_track
            .restart(0.0, 1.0, now, fluid_ms(TURN_REMOVE_FLUID_MS, mode), reduced);
    }

    pub(super) fn tool_card(&self, id: ToolCardId) -> Option<&ToolCardState> {
        match id {
            ToolCardId::SessionSample(idx) => {
                Some(&self.session_tool_cards[idx.min(SHELL_SESSIONS.len() - 1)])
            }
            ToolCardId::LocalTurn(run_id) => self.turn_tool_cards.get(&run_id),
        }
    }

    pub(super) fn tool_card_mut(&mut self, id: ToolCardId) -> &mut ToolCardState {
        match id {
            ToolCardId::SessionSample(idx) => {
                &mut self.session_tool_cards[idx.min(SHELL_SESSIONS.len() - 1)]
            }
            ToolCardId::LocalTurn(run_id) => self
                .turn_tool_cards
                .entry(run_id)
                .or_insert_with(|| ToolCardState::settled(ToolCardStatus::Success)),
        }
    }

    pub(super) fn snap_to_target(
        &mut self,
        shell_turns: &mut Vec<ShellTurn>,
        scroll_handle: &gpui_kit::ScrollHandle,
    ) {
        let finished_ids: Vec<u64> = self
            .turn_states
            .iter()
            .filter_map(|(&id, s)| if s.removing { Some(id) } else { None })
            .collect();
        for id in finished_ids {
            shell_turns.retain(|t| t.run_id != id);
            self.forget_turn(id);
        }
        for state in self.turn_states.values_mut() {
            state.snap_to_target();
        }
        for card in &mut self.session_tool_cards {
            card.snap_to_target();
        }
        for card in self.turn_tool_cards.values_mut() {
            card.snap_to_target();
        }
        if self.smooth_scroll.active {
            let max_y: f32 = scroll_handle.max_offset().y.into();
            let scroll_gen = self.smooth_scroll.generation;
            if let Some(target_y) = self.smooth_scroll.finish_if_generation(scroll_gen, max_y) {
                scroll_handle.set_offset(point(px(0.), px(target_y)));
            }
        }
        for track in &mut self.nav_hover {
            track.snap_to_target();
        }
        for track in &mut self.nav_press {
            track.reset();
        }
    }

    pub(super) fn is_animating(
        &self,
        active_session: usize,
        shell_turns: &[ShellTurn],
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if reduced || mode == ShellMotionMode::Crisp {
            return false;
        }
        let sample_card = self.session_tool_cards[active_session.min(SHELL_SESSIONS.len() - 1)]
            .is_animating(now, mode, reduced);
        let scroll_moving = self
            .smooth_scroll
            .is_animating(active_session, now, mode, reduced);
        let nav_moving = self
            .nav_hover
            .iter()
            .chain(&self.nav_press)
            .any(|t| t.is_animating(now, reduced));
        let turns_moving = shell_turns
            .iter()
            .filter(|t| t.session_idx == active_session)
            .any(|t| {
                self.turn_states
                    .get(&t.run_id)
                    .is_some_and(|s| s.is_animating(now, reduced))
                    || self
                        .turn_tool_cards
                        .get(&t.run_id)
                        .is_some_and(|c| c.is_animating(now, mode, reduced))
            });
        sample_card || scroll_moving || nav_moving || turns_moving
    }
}

impl MotionLab {
    pub(super) fn can_remove_turn(&self, run_id: u64) -> bool {
        let Some(turn) = self.shell_turns.iter().find(|t| t.run_id == run_id) else {
            return false;
        };
        !turn.status.is_active()
            && self.shell_sessions[turn.session_idx].active_run_id != Some(run_id)
            && !self.transcript.is_turn_removing(run_id)
    }

    /// Initiates removal of a completed or stopped local mock turn.
    /// Returns `None` if rejected (e.g. active generation), `Some(None)` if removed immediately
    /// (Crisp or reduced motion), or `Some(Some(delay))` when a Fluid removal animation is running.
    pub(super) fn request_remove_turn(
        &mut self,
        run_id: u64,
        now: Instant,
        reduced: bool,
    ) -> Option<Option<Duration>> {
        if !self.can_remove_turn(run_id) {
            return None;
        }
        if self.shell_mode == ShellMotionMode::Crisp || reduced {
            self.shell_turns.retain(|t| t.run_id != run_id);
            self.transcript.forget_turn(run_id);
            return Some(None);
        }
        self.transcript
            .start_turn_removal(run_id, now, self.shell_mode, reduced);
        Some(Some(Duration::from_millis(TURN_REMOVE_FLUID_MS as u64 + 16)))
    }

    pub(super) fn prune_completed_removals(&mut self, now: Instant, reduced: bool) -> bool {
        let mode = self.shell_mode;
        let finished: Vec<u64> = self
            .transcript
            .turn_states
            .iter()
            .filter_map(|(&id, s)| {
                if s.removing
                    && (mode == ShellMotionMode::Crisp
                        || reduced
                        || !s.remove_track.is_animating(now, reduced))
                {
                    Some(id)
                } else {
                    None
                }
            })
            .collect();
        if finished.is_empty() {
            return false;
        }
        for id in finished {
            self.shell_turns.retain(|t| t.run_id != id);
            self.transcript.forget_turn(id);
        }
        true
    }

    pub(super) fn set_turn_hovered(
        &mut self,
        run_id: u64,
        hovered: bool,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let removable = self.can_remove_turn(run_id);
        let mode = self.shell_mode;
        let state = self
            .transcript
            .turn_states
            .entry(run_id)
            .or_insert_with(TurnMotionState::settled);
        let prev = state.hovered;
        state.hovered = hovered;
        let target = if hovered && removable { 1.0 } else { 0.0 };
        let ms = fluid_ms(TURN_HOVER_FLUID_MS, mode);
        let mut changed = prev != hovered;
        if (state.hover_track.target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && state.hover_track.is_animating(now, reduced))
        {
            state.hover_track.set(target, now, ms, reduced);
            changed = true;
        }
        if !hovered && state.delete_hovered {
            state.delete_hovered = false;
            state.delete_hover_track.set(0.0, now, ms, reduced);
            changed = true;
        }
        changed
    }

    pub(super) fn set_turn_delete_hovered(
        &mut self,
        run_id: u64,
        hovered: bool,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let removable = self.can_remove_turn(run_id);
        let mode = self.shell_mode;
        let state = self
            .transcript
            .turn_states
            .entry(run_id)
            .or_insert_with(TurnMotionState::settled);
        state.delete_hovered = hovered && removable;
        let target = if state.delete_hovered { 1.0 } else { 0.0 };
        let ms = fluid_ms(TURN_HOVER_FLUID_MS, mode);
        if (state.delete_hover_track.target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && state.delete_hover_track.is_animating(now, reduced))
        {
            state.delete_hover_track.set(target, now, ms, reduced);
            true
        } else {
            false
        }
    }

    pub(super) fn toggle_tool_card(&mut self, id: ToolCardId, now: Instant, reduced: bool) {
        let mode = self.shell_mode;
        self.transcript
            .tool_card_mut(id)
            .toggle_expanded(now, mode, reduced);
    }

    pub(super) fn start_tool_card_replay(
        &mut self,
        id: ToolCardId,
        now: Instant,
        reduced: bool,
    ) -> u64 {
        let mode = self.shell_mode;
        self.transcript
            .tool_card_mut(id)
            .start_replay(now, mode, reduced)
    }

    pub(super) fn complete_tool_card_replay(
        &mut self,
        id: ToolCardId,
        replay_gen: u64,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let mode = self.shell_mode;
        self.transcript
            .tool_card_mut(id)
            .complete_replay(replay_gen, now, mode, reduced)
    }

    pub(super) fn stop_tool_card_replay(
        &mut self,
        id: ToolCardId,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let mode = self.shell_mode;
        self.transcript
            .tool_card_mut(id)
            .stop_replay(now, mode, reduced)
    }

    pub(super) fn start_transcript_scroll_nav_with_metrics(
        &mut self,
        target: ScrollNavTarget,
        current_y: f32,
        max_y: f32,
        now: Instant,
        reduced: bool,
    ) -> SmoothScrollStart {
        let idx = self.active_session_idx();
        let next_follow = matches!(target, ScrollNavTarget::Latest);
        self.shell_auto_follow = next_follow;
        self.shell_sessions[idx].auto_follow = next_follow;
        self.pending_shell_scroll_bottom = false;
        self.shell_sessions[idx].pending_scroll_bottom = false;
        self.shell_pointer_down = false;

        let outcome = self.transcript.smooth_scroll.start(
            idx,
            target,
            current_y,
            max_y,
            now,
            self.shell_mode,
            reduced,
        );
        if let SmoothScrollStart::Instant { target_y } = outcome {
            if matches!(target, ScrollNavTarget::Latest) {
                self.shell_scroll_handle.scroll_to_bottom();
            }
            self.shell_scroll_handle
                .set_offset(point(px(0.), px(target_y)));
        }
        outcome
    }

    pub(super) fn step_transcript_scroll_nav_with_metrics(
        &self,
        max_y: f32,
        now: Instant,
        reduced: bool,
    ) -> Option<(f32, bool)> {
        let idx = self.active_session_idx();
        let sampled = self.transcript.smooth_scroll.sample(idx, max_y, now, reduced)?;
        self.shell_scroll_handle
            .set_offset(point(px(0.), px(sampled.0)));
        Some(sampled)
    }

    pub(super) fn finish_transcript_scroll_nav(&mut self, generation: u64, max_y: f32) -> bool {
        let Some(target_y) = self
            .transcript
            .smooth_scroll
            .finish_if_generation(generation, max_y)
        else {
            return false;
        };
        if matches!(
            self.transcript.smooth_scroll.target_kind,
            ScrollNavTarget::Latest
        ) {
            self.shell_scroll_handle.scroll_to_bottom();
        }
        self.shell_scroll_handle
            .set_offset(point(px(0.), px(target_y)));
        true
    }

    pub(super) fn set_scroll_nav_hover(
        &mut self,
        target: ScrollNavTarget,
        hovered: bool,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let idx = target.index();
        let goal = if hovered { 1.0 } else { 0.0 };
        let ms = fluid_ms(
            if hovered {
                SHELL_CONTROL_HOVER_IN_FLUID_MS
            } else {
                SHELL_CONTROL_HOVER_OUT_FLUID_MS
            },
            self.shell_mode,
        );
        let mut changed = false;
        if (self.transcript.nav_hover[idx].target() - goal).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.transcript.nav_hover[idx].is_animating(now, reduced))
        {
            self.transcript.nav_hover[idx].set(goal, now, ms, reduced);
            changed = true;
        }
        if !hovered && self.set_scroll_nav_press(target, false, now, reduced) {
            changed = true;
        }
        changed
    }

    pub(super) fn set_scroll_nav_press(
        &mut self,
        target: ScrollNavTarget,
        pressed: bool,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let idx = target.index();
        let goal = if pressed { 1.0 } else { 0.0 };
        let ms = fluid_ms(
            if pressed {
                SHELL_CONTROL_PRESS_IN_FLUID_MS
            } else {
                SHELL_CONTROL_PRESS_OUT_FLUID_MS
            },
            self.shell_mode,
        );
        if (self.transcript.nav_press[idx].target() - goal).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.transcript.nav_press[idx].is_animating(now, reduced))
        {
            self.transcript.nav_press[idx].set(goal, now, ms, reduced);
            true
        } else {
            false
        }
    }
}

impl PlaygroundApp {
    pub(super) fn motion_lab_remove_turn(&mut self, run_id: u64, cx: &mut Context<Self>) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let Some(maybe_delay) = self.motion_lab.request_remove_turn(run_id, now, reduced) else {
            return;
        };
        cx.notify();
        if let Some(delay) = maybe_delay {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(delay).await;
                let _ = weak.update(cx, |this, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    if this
                        .motion_lab
                        .prune_completed_removals(Instant::now(), reduced)
                    {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn motion_lab_toggle_tool_card(&mut self, id: ToolCardId, cx: &mut Context<Self>) {
        let reduced = self.state.motion_spec().is_reduced();
        self.motion_lab.toggle_tool_card(id, Instant::now(), reduced);
        cx.notify();
    }

    pub(super) fn motion_lab_replay_tool_card(&mut self, id: ToolCardId, cx: &mut Context<Self>) {
        let reduced = self.state.motion_spec().is_reduced();
        let replay_gen = self
            .motion_lab
            .start_tool_card_replay(id, Instant::now(), reduced);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(TOOL_REPLAY_DURATION).await;
            let _ = weak.update(cx, |this, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                if this
                    .motion_lab
                    .complete_tool_card_replay(id, replay_gen, Instant::now(), reduced)
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn motion_lab_stop_tool_card(
        &mut self,
        id: ToolCardId,
        tied_to_active_run: bool,
        cx: &mut Context<Self>,
    ) {
        if tied_to_active_run {
            self.motion_lab_stop_run(cx);
            return;
        }
        let reduced = self.state.motion_spec().is_reduced();
        if self
            .motion_lab
            .stop_tool_card_replay(id, Instant::now(), reduced)
        {
            cx.notify();
        }
    }

    pub(super) fn motion_lab_scroll_nav(
        &mut self,
        target: ScrollNavTarget,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let current_y: f32 = self.motion_lab.shell_scroll_handle.offset().y.into();
        let max_y: f32 = self.motion_lab.shell_scroll_handle.max_offset().y.into();
        let outcome = self.motion_lab.start_transcript_scroll_nav_with_metrics(
            target, current_y, max_y, now, reduced,
        );
        cx.notify();
        if let SmoothScrollStart::Animating {
            duration_ms,
            generation,
        } = outcome
        {
            let delay = Duration::from_millis(duration_ms.ceil() as u64 + 16);
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(delay).await;
                let _ = weak.update(cx, |this, cx| {
                    let max_y: f32 = this.motion_lab.shell_scroll_handle.max_offset().y.into();
                    if this.motion_lab.finish_transcript_scroll_nav(generation, max_y) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_shell_tool_activity_card(
        &self,
        p: &OledPalette,
        id: ToolCardId,
        summary: &str,
        detail_file: Option<&'static str>,
        tied_to_active_run: bool,
        _column_w: f32,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let default_state = ToolCardState::settled(ToolCardStatus::Success);
        let state = lab.transcript.tool_card(id).unwrap_or(&default_state);
        let vis = compute_tool_card_visuals(p, state, now, lab.shell_mode, reduced);

        let (toggle_id, action_id) = match id {
            ToolCardId::SessionSample(s) => (
                ("motion-shell-tool-sample-toggle", s),
                ("motion-shell-tool-sample-action", s),
            ),
            ToolCardId::LocalTurn(r) => (
                ("motion-shell-tool-turn-toggle", r as usize),
                ("motion-shell-tool-turn-action", r as usize),
            ),
        };

        let is_running = state.status == ToolCardStatus::Running;
        let status_icon: AnyElement = match state.status {
            ToolCardStatus::Running => div()
                .size(px(6.))
                .rounded_full()
                .bg(vis.badge_fg)
                .opacity(vis.running_pulse)
                .into_any_element(),
            ToolCardStatus::Success => svg()
                .path("icons/check.svg")
                .size(px(10.5))
                .text_color(vis.badge_fg)
                .into_any_element(),
            ToolCardStatus::Stopped => svg()
                .path("icons/stop.svg")
                .size(px(9.5))
                .text_color(vis.badge_fg)
                .into_any_element(),
        };

        let action_btn = div()
            .id(action_id)
            .h(px(20.))
            .px(px(6.))
            .rounded(px(5.))
            .bg(p.bg_3)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .tooltip(move |window, cx| {
                Tooltip::new(if is_running {
                    "Stop tool activity"
                } else {
                    "Replay tool activity"
                })
                .build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if is_running {
                        this.motion_lab_stop_tool_card(id, tied_to_active_run, cx);
                    } else {
                        this.motion_lab_replay_tool_card(id, cx);
                    }
                }),
            )
            .child(
                svg()
                    .path(if is_running {
                        "icons/stop.svg"
                    } else {
                        "icons/revert.svg"
                    })
                    .size(px(10.))
                    .text_color(if is_running { p.warn_fg } else { p.ink_2 }),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .font_medium()
                    .text_color(if is_running { p.warn_fg } else { p.ink_2 })
                    .child(if is_running { "Stop" } else { "Replay" }),
            );

        let header = div()
            .id(toggle_id)
            .w_full()
            .px(px(10.))
            .py(px(6.))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.motion_lab_toggle_tool_card(id, cx);
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        svg()
                            .path("icons/chevron-right.svg")
                            .size(px(11.))
                            .text_color(p.ink_3)
                            .with_transformation(Transformation::rotate(gpui_kit::radians(
                                vis.chevron_angle_rad,
                            ))),
                    )
                    .child(
                        svg()
                            .path("icons/files.svg")
                            .size(px(11.5))
                            .text_color(p.ink_3),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child(summary.to_string()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .h(px(20.))
                            .px(px(7.))
                            .rounded(px(999.))
                            .bg(vis.badge_bg)
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(status_icon)
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_medium()
                                    .text_color(vis.badge_fg)
                                    .child(state.status.label()),
                            ),
                    )
                    .child(action_btn),
            );

        let progress = vis.progress_layout;
        let progress_bar = progress.visible.then(|| {
            let fill = (progress.fill_fraction > 0.0).then(|| {
                let inv_fraction = 1.0 / progress.fill_fraction.max(1e-4);
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(relative(progress.fill_fraction))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .w(relative(inv_fraction))
                            .h(px(progress.arc_height_px))
                            .rounded(px(progress.corner_radius_px))
                            .bg(p.signal)
                            .opacity(vis.running_pulse),
                    )
            });

            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(progress.height_px))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(progress.arc_height_px))
                        .rounded(px(progress.corner_radius_px))
                        .bg(p.bg_3),
                )
                .children(fill)
        });

        let steps = if let Some(file) = detail_file {
            [
                ("Read session context", "24ms"),
                ("Inspect diff & tokens", file),
                ("Verify local shell checks", "ok"),
            ]
        } else {
            [
                ("Parse local prompt", "12ms"),
                ("Stage local mock reply", "local"),
                ("Sync transcript & scroll", "ok"),
            ]
        };

        let body = vis.body_visible.then(|| {
            div()
                .w_full()
                .max_h(px(vis.body_max_h_px))
                .overflow_hidden()
                .opacity(vis.body_opacity)
                .child(
                    div()
                        .w_full()
                        .relative()
                        .top(px(vis.body_offset_y_px))
                        .px(px(10.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(p.line)
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .children(steps.iter().enumerate().map(|(i, (label, meta))| {
                            let (dot_color, meta_text) = match state.status {
                                ToolCardStatus::Running if i == 0 => (p.diff_add_fg, *meta),
                                ToolCardStatus::Running if i == 1 => (p.signal, "running…"),
                                ToolCardStatus::Running => (p.ink_3, "queued"),
                                ToolCardStatus::Success => (p.diff_add_fg, *meta),
                                ToolCardStatus::Stopped if i == 0 => (p.diff_add_fg, *meta),
                                ToolCardStatus::Stopped if i == 1 => (p.warn_fg, "stopped"),
                                ToolCardStatus::Stopped => (p.ink_3, "skipped"),
                            };
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .size(px(5.))
                                                .rounded_full()
                                                .bg(dot_color)
                                                .when(
                                                    state.status == ToolCardStatus::Running
                                                        && i == 1,
                                                    |d| d.opacity(vis.running_pulse),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(p.ink_2)
                                                .child(*label),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.ink_3)
                                        .child(meta_text),
                                )
                        })),
                )
        });

        div()
            .relative()
            .w_full()
            .rounded(px(TOOL_CARD_CORNER_RADIUS_PX))
            .bg(p.bg_2)
            .border_1()
            .border_color(vis.border_color)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .children(body)
            .children(progress_bar)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shell_scroll_nav_button(
        &self,
        p: &OledPalette,
        target: ScrollNavTarget,
        id: &'static str,
        icon_path: &'static str,
        tip: &'static str,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<Div> {
        let lab = &self.motion_lab;
        let idx = target.index();
        let hover_t = lab.transcript.nav_hover[idx].sample(now, reduced);
        let press_t = lab.transcript.nav_press[idx].sample(now, reduced);
        let ctrl = compute_shell_control_visuals(
            p.bg_2,
            p.hover,
            hover_t,
            press_t,
            lab.shell_mode,
            reduced,
        );
        div()
            .id(id)
            .size(px(28.))
            .rounded_full()
            .bg(ctrl.bg_color)
            .border_1()
            .border_color(p.line_strong)
            .opacity(ctrl.button_opacity)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .shadow(vec![BoxShadow {
                color: p.backdrop.into(),
                offset: point(px(0.), px(2.)),
                blur_radius: px(8.),
                spread_radius: px(0.),
                inset: false,
            }])
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                if this
                    .motion_lab
                    .set_scroll_nav_hover(target, *over, Instant::now(), reduced)
                {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let reduced = this.state.motion_spec().is_reduced();
                    let _ = this
                        .motion_lab
                        .set_scroll_nav_press(target, true, Instant::now(), reduced);
                    this.motion_lab_scroll_nav(target, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let reduced = this.state.motion_spec().is_reduced();
                    if this
                        .motion_lab
                        .set_scroll_nav_press(target, false, Instant::now(), reduced)
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    if this
                        .motion_lab
                        .set_scroll_nav_press(target, false, Instant::now(), reduced)
                    {
                        cx.notify();
                    }
                }),
            )
            .child(
                svg()
                    .path(icon_path)
                    .size(px(14.))
                    .text_color(p.ink_1)
                    .with_transformation(
                        Transformation::default()
                            .with_scaling(size(ctrl.icon_scale, ctrl.icon_scale))
                            .with_translation(point(px(0.), px(ctrl.icon_dy_px))),
                    ),
            )
    }

    pub(super) fn render_shell_scroll_nav_controls(
        &self,
        p: &OledPalette,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let lab = &self.motion_lab;
        let offset_y: f32 = lab.shell_scroll_handle.offset().y.into();
        let max_y: f32 = lab.shell_scroll_handle.max_offset().y.into();
        let vis = compute_scroll_nav_visibility(offset_y, max_y);
        if !vis.show_earlier && !vis.show_latest {
            return None;
        }

        let mut dock = div()
            .absolute()
            .right(px(18.))
            .bottom(px(14.))
            .flex()
            .flex_col()
            .gap(px(6.));

        if vis.show_earlier {
            dock = dock.child(self.render_shell_scroll_nav_button(
                p,
                ScrollNavTarget::Earlier,
                "motion-shell-scroll-earlier",
                "icons/arrow-up.svg",
                "Earlier messages",
                now,
                reduced,
                cx,
            ));
        }
        if vis.show_latest {
            dock = dock.child(self.render_shell_scroll_nav_button(
                p,
                ScrollNavTarget::Latest,
                "motion-shell-scroll-latest",
                "icons/arrow-down.svg",
                "Latest messages",
                now,
                reduced,
                cx,
            ));
        }
        Some(dock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppearanceSettings;
    use crate::motion_lab::{MotionLab, SHELL_THINKING_DURATION, ShellRunTick};

    #[test]
    fn turn_arrival_and_hover_removal_animate_in_fluid_snap_in_crisp_and_reduced_and_block_active_delete()
    {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        let run_id = lab
            .start_shell_send("Test arrival and removal", t0, false)
            .expect("should start turn");

        // Arrival animates smoothly in Fluid via ScalarTrack.
        let t_mid = t0 + Duration::from_millis(60);
        let enter_mid = lab.transcript.turn_states[&run_id]
            .enter_track
            .sample(t_mid, false);
        assert!(enter_mid > 0.0 && enter_mid < 1.0);
        let arr_mid = compute_turn_arrival_visuals(enter_mid, ShellMotionMode::Fluid, false);
        assert!(arr_mid.opacity > 0.20 && arr_mid.opacity < 1.0);
        assert!(arr_mid.offset_y_px > 0.0 && arr_mid.offset_y_px < 6.0);

        // Active generation (Thinking or Streaming) cannot be deleted.
        assert!(!lab.can_remove_turn(run_id));
        assert!(lab.request_remove_turn(run_id, t_mid, false).is_none());
        let t_stream = t0 + SHELL_THINKING_DURATION;
        assert!(matches!(
            lab.advance_shell_run(run_id, t_stream, false),
            ShellRunTick::Advanced { .. }
        ));
        assert!(!lab.can_remove_turn(run_id));
        assert!(lab.request_remove_turn(run_id, t_stream, false).is_none());

        // Complete the run; hover delete is now enabled and animates removal cleanly in Fluid.
        let t_done = t_stream + Duration::from_millis(300);
        assert!(lab.complete_shell_run(run_id, t_done, false));
        assert!(lab.can_remove_turn(run_id));
        let t_settled = t_done + Duration::from_millis(400);
        assert!(!lab.should_request_display_frame(t_settled, false));

        assert!(lab.set_turn_hovered(run_id, true, t_settled, false));
        assert!(lab.should_request_display_frame(
            t_settled + Duration::from_millis(40),
            false
        ));
        assert!(!lab.should_request_display_frame(
            t_settled + Duration::from_millis(200),
            false
        ));

        let t_del = t_settled + Duration::from_millis(250);
        let delay = lab
            .request_remove_turn(run_id, t_del, false)
            .expect("completed turn should start Fluid removal");
        assert!(delay.is_some());
        assert!(lab.should_request_display_frame(t_del + Duration::from_millis(60), false));
        let rem_t = lab.transcript.turn_states[&run_id]
            .remove_track
            .sample(t_del + Duration::from_millis(60), false);
        let rem_vis = compute_turn_removal_visuals(
            true,
            rem_t,
            240.0,
            ShellMotionMode::Fluid,
            false,
        );
        assert!(rem_vis.visible);
        assert!(rem_vis.opacity > 0.0 && rem_vis.opacity < 1.0);
        assert!(rem_vis.max_h_px > 0.0 && rem_vis.max_h_px < 240.0);

        let t_rem_done = t_del + Duration::from_millis(TURN_REMOVE_FLUID_MS as u64 + 10);
        assert!(!lab.should_request_display_frame(t_rem_done, false));
        assert!(lab.prune_completed_removals(t_rem_done, false));
        assert!(lab.shell_turns.is_empty());
        assert!(!lab.transcript.turn_states.contains_key(&run_id));

        // Crisp and reduced motion remove stopped/completed turns instantaneously with zero frames.
        let run_stopped = lab.start_shell_send("Stop then remove", t_rem_done, false).unwrap();
        assert!(lab.stop_shell_run(t_rem_done + Duration::from_millis(50), false));
        lab.set_shell_mode(
            ShellMotionMode::Crisp,
            t_rem_done + Duration::from_millis(60),
            false,
        );
        assert_eq!(
            lab.request_remove_turn(run_stopped, t_rem_done + Duration::from_millis(60), false),
            Some(None)
        );
        assert!(lab.shell_turns.is_empty());
        assert!(!lab.should_request_display_frame(
            t_rem_done + Duration::from_millis(60),
            false
        ));

        lab.set_shell_mode(
            ShellMotionMode::Fluid,
            t_rem_done + Duration::from_millis(70),
            true,
        );
        let run_red = lab
            .start_shell_send("Reduced remove", t_rem_done + Duration::from_millis(80), true)
            .unwrap();
        assert!(lab.complete_shell_run(run_red, t_rem_done + Duration::from_millis(90), true));
        assert_eq!(
            lab.request_remove_turn(run_red, t_rem_done + Duration::from_millis(90), true),
            Some(None)
        );
        assert!(lab.shell_turns.is_empty());
        assert!(!lab.should_request_display_frame(t_rem_done + Duration::from_millis(90), true));
    }

    #[test]
    fn tool_activity_card_expand_collapse_and_running_status_transitions_via_run_and_replay() {
        let p = OledPalette::from_appearance(&AppearanceSettings::default());
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        let sample_id = ToolCardId::SessionSample(0);

        // Initial sample card is collapsed & settled Success with zero idle frames.
        assert!(!lab.should_request_display_frame(t0, false));
        let init_vis = compute_tool_card_visuals(
            &p,
            lab.transcript.tool_card(sample_id).unwrap(),
            t0,
            ShellMotionMode::Fluid,
            false,
        );
        assert!(!init_vis.body_visible);
        assert_eq!(init_vis.chevron_angle_rad, 0.0);

        // Smooth expand + interruptible mid-flight collapse reversal.
        lab.toggle_tool_card(sample_id, t0, false);
        let t_mid = t0 + Duration::from_millis(60);
        assert!(lab.should_request_display_frame(t_mid, false));
        let mid_vis = compute_tool_card_visuals(
            &p,
            lab.transcript.tool_card(sample_id).unwrap(),
            t_mid,
            ShellMotionMode::Fluid,
            false,
        );
        assert!(mid_vis.body_visible);
        assert!(mid_vis.expand_t > 0.0 && mid_vis.expand_t < 1.0);
        assert!(mid_vis.chevron_angle_rad > 0.0 && mid_vis.chevron_angle_rad < std::f32::consts::FRAC_PI_2);

        lab.toggle_tool_card(sample_id, t_mid, false);
        let after_rev = compute_tool_card_visuals(
            &p,
            lab.transcript.tool_card(sample_id).unwrap(),
            t_mid,
            ShellMotionMode::Fluid,
            false,
        );
        assert!((after_rev.expand_t - mid_vis.expand_t).abs() < 1e-4);
        let t_closed = t_mid + Duration::from_millis(260);
        assert!(!lab.should_request_display_frame(t_closed, false));

        // Replay Running -> Success and Running -> Stopped (stale gen ignored).
        let gen1 = lab.start_tool_card_replay(sample_id, t_closed, false);
        assert_eq!(
            lab.transcript.tool_card(sample_id).unwrap().status,
            ToolCardStatus::Running
        );
        assert!(lab.should_request_display_frame(
            t_closed + Duration::from_millis(120),
            false
        ));
        assert!(lab.complete_tool_card_replay(
            sample_id,
            gen1,
            t_closed + Duration::from_millis(400),
            false
        ));
        assert_eq!(
            lab.transcript.tool_card(sample_id).unwrap().status,
            ToolCardStatus::Success
        );
        assert!(!lab.should_request_display_frame(
            t_closed + Duration::from_millis(700),
            false
        ));

        let t_rep2 = t_closed + Duration::from_millis(750);
        let gen2 = lab.start_tool_card_replay(sample_id, t_rep2, false);
        assert!(lab.stop_tool_card_replay(
            sample_id,
            t_rep2 + Duration::from_millis(100),
            false
        ));
        assert_eq!(
            lab.transcript.tool_card(sample_id).unwrap().status,
            ToolCardStatus::Stopped
        );
        assert!(!lab.complete_tool_card_replay(
            sample_id,
            gen2,
            t_rep2 + Duration::from_millis(500),
            false
        ));
        assert!(!lab.should_request_display_frame(
            t_rep2 + Duration::from_millis(500),
            false
        ));

        // Local runs drive LocalTurn tool card Running -> Success and Running -> Stopped.
        let t_run = t_rep2 + Duration::from_millis(600);
        let run1 = lab.start_shell_send("Run tool card success", t_run, false).unwrap();
        assert_eq!(
            lab.transcript.tool_card(ToolCardId::LocalTurn(run1)).unwrap().status,
            ToolCardStatus::Running
        );
        assert!(lab.complete_shell_run(run1, t_run + Duration::from_millis(200), false));
        assert_eq!(
            lab.transcript.tool_card(ToolCardId::LocalTurn(run1)).unwrap().status,
            ToolCardStatus::Success
        );

        let run2 = lab
            .start_shell_send("Run tool card stop", t_run + Duration::from_millis(600), false)
            .unwrap();
        assert!(lab.stop_shell_run(t_run + Duration::from_millis(700), false));
        assert_eq!(
            lab.transcript.tool_card(ToolCardId::LocalTurn(run2)).unwrap().status,
            ToolCardStatus::Stopped
        );

        // Crisp and reduced motion snap immediately with zero display frames.
        let t_crisp = t_run + Duration::from_millis(1200);
        lab.set_shell_mode(ShellMotionMode::Crisp, t_crisp, false);
        lab.toggle_tool_card(sample_id, t_crisp, false);
        assert!(!lab.should_request_display_frame(t_crisp, false));
        let _ = lab.start_tool_card_replay(sample_id, t_crisp, false);
        assert!(!lab.should_request_display_frame(t_crisp, false));

        lab.set_shell_mode(ShellMotionMode::Fluid, t_crisp, true);
        lab.toggle_tool_card(sample_id, t_crisp, true);
        assert!(!lab.should_request_display_frame(t_crisp, true));
    }

    #[test]
    fn tool_card_progress_layout_is_flush_bottom_corner_following_fractional_and_zero_layout_shift() {
        let p = OledPalette::from_appearance(&AppearanceSettings::default());
        let t0 = Instant::now();
        let mut card = ToolCardState::new_running(t0, ShellMotionMode::Fluid, false);

        // Collapsed + Running: flush full-width bottom strip, inner corner radius matches 8px card
        // minus 1px border, 16px arc backing avoids radius clamping, zero flow shift.
        // Endpoints: starts at 0.0, sweeps linearly to 1.0 over 1.18s, holds at 1.0 for 120ms,
        // and loops cleanly back to 0.0 at 1.3s.
        let start_run = compute_tool_card_visuals(&p, &card, t0, ShellMotionMode::Fluid, false);
        assert!(start_run.progress_layout.visible);
        assert_eq!(start_run.progress_layout.fill_fraction, 0.0);

        let collapsed_run = compute_tool_card_visuals(
            &p,
            &card,
            t0 + Duration::from_millis(590),
            ShellMotionMode::Fluid,
            false,
        );
        let pl = collapsed_run.progress_layout;
        assert!(pl.visible);
        assert!(pl.anchored_after_details);
        assert!(!pl.reserves_flow_height);
        assert_eq!(pl.inset_x_px, 0.0);
        assert_eq!(pl.bottom_offset_px, 0.0);
        assert_eq!(pl.height_px, TOOL_PROGRESS_HEIGHT_PX);
        assert_eq!(pl.arc_height_px, TOOL_PROGRESS_ARC_HEIGHT_PX);
        assert!(pl.arc_height_px >= pl.corner_radius_px * 2.0);
        assert_eq!(
            pl.corner_radius_px,
            TOOL_CARD_CORNER_RADIUS_PX - TOOL_CARD_BORDER_PX
        );
        assert!((pl.fill_fraction - 0.5).abs() < 1e-4);

        let sweep_end = compute_tool_card_visuals(
            &p,
            &card,
            t0 + Duration::from_millis(1180),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(sweep_end.progress_layout.visible);
        assert_eq!(sweep_end.progress_layout.fill_fraction, 1.0);

        let hold_mid = compute_tool_card_visuals(
            &p,
            &card,
            t0 + Duration::from_millis(1240),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(hold_mid.progress_layout.visible);
        assert_eq!(hold_mid.progress_layout.fill_fraction, 1.0);

        let hold_end = compute_tool_card_visuals(
            &p,
            &card,
            t0 + Duration::from_millis(1299),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(hold_end.progress_layout.visible);
        assert_eq!(hold_end.progress_layout.fill_fraction, 1.0);

        let loop_reset = compute_tool_card_visuals(
            &p,
            &card,
            t0 + Duration::from_millis(1300),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(loop_reset.progress_layout.visible);
        assert_eq!(loop_reset.progress_layout.fill_fraction, 0.0);

        // Expanded + Running: progress remains flush and anchored after details at actual card bottom.
        card.toggle_expanded(t0 + Duration::from_millis(325), ShellMotionMode::Fluid, false);
        let expanded_run = compute_tool_card_visuals(
            &p,
            &card,
            t0 + Duration::from_millis(650),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(expanded_run.body_visible);
        assert!(expanded_run.progress_layout.visible);
        assert!(expanded_run.progress_layout.anchored_after_details);
        assert!(!expanded_run.progress_layout.reserves_flow_height);
        assert_eq!(expanded_run.progress_layout.inset_x_px, 0.0);
        assert_eq!(expanded_run.progress_layout.bottom_offset_px, 0.0);
        assert_eq!(
            expanded_run.progress_layout.corner_radius_px,
            TOOL_PROGRESS_INNER_RADIUS_PX
        );
        assert!(
            expanded_run.progress_layout.fill_fraction > 0.0
                && expanded_run.progress_layout.fill_fraction < 1.0
        );

        // Status change Running -> Success mid-cycle in Fluid visibly holds full width momentarily
        // during the status transition, then hides with zero flow shift and zero idle frames.
        let t_success = t0 + Duration::from_millis(700);
        assert!(card.set_status(
            ToolCardStatus::Success,
            t_success,
            ShellMotionMode::Fluid,
            false,
        ));
        let success_flash =
            compute_tool_card_visuals(&p, &card, t_success, ShellMotionMode::Fluid, false);
        assert!(success_flash.progress_layout.visible);
        assert_eq!(success_flash.progress_layout.fill_fraction, 1.0);
        assert!(!success_flash.progress_layout.reserves_flow_height);

        let success_mid = compute_tool_card_visuals(
            &p,
            &card,
            t_success + Duration::from_millis(80),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(success_mid.progress_layout.visible);
        assert_eq!(success_mid.progress_layout.fill_fraction, 1.0);

        let t_success_settled = t_success + Duration::from_millis(TOOL_STATUS_FLUID_MS as u64 + 20);
        let success_settled = compute_tool_card_visuals(
            &p,
            &card,
            t_success_settled,
            ShellMotionMode::Fluid,
            false,
        );
        assert!(!success_settled.progress_layout.visible);
        assert_eq!(success_settled.progress_layout.fill_fraction, 0.0);
        assert!(!success_settled.progress_layout.reserves_flow_height);
        assert!(!card.is_animating(t_success_settled, ShellMotionMode::Fluid, false));

        // Running -> Stopped hides immediately with no false full-width completion flash.
        let t_replay = t_success_settled + Duration::from_millis(100);
        let _ = card.start_replay(t_replay, ShellMotionMode::Fluid, false);
        let t_stopped = t_replay + Duration::from_millis(100);
        assert!(card.stop_replay(t_stopped, ShellMotionMode::Fluid, false));
        let stopped_vis =
            compute_tool_card_visuals(&p, &card, t_stopped, ShellMotionMode::Fluid, false);
        assert!(!stopped_vis.progress_layout.visible);
        assert_eq!(stopped_vis.progress_layout.fill_fraction, 0.0);
        assert!(!stopped_vis.progress_layout.reserves_flow_height);

        // Crisp and reduced motion render a deterministic fractional width without extra frames,
        // and hide immediately on Running -> Success with no Fluid completion flash.
        let mut running_static = ToolCardState::new_running(t0, ShellMotionMode::Crisp, false);
        let crisp_vis = compute_tool_card_visuals(
            &p,
            &running_static,
            t0,
            ShellMotionMode::Crisp,
            false,
        );
        assert!(crisp_vis.progress_layout.visible);
        assert!((crisp_vis.progress_layout.fill_fraction - 0.55).abs() < 1e-4);
        assert!(!running_static.is_animating(t0, ShellMotionMode::Crisp, false));

        let reduced_vis = compute_tool_card_visuals(
            &p,
            &running_static,
            t0,
            ShellMotionMode::Fluid,
            true,
        );
        assert!(reduced_vis.progress_layout.visible);
        assert!((reduced_vis.progress_layout.fill_fraction - 0.55).abs() < 1e-4);
        assert!(!running_static.is_animating(t0, ShellMotionMode::Fluid, true));

        assert!(running_static.set_status(
            ToolCardStatus::Success,
            t0 + Duration::from_millis(200),
            ShellMotionMode::Crisp,
            false,
        ));
        let crisp_done = compute_tool_card_visuals(
            &p,
            &running_static,
            t0 + Duration::from_millis(200),
            ShellMotionMode::Crisp,
            false,
        );
        assert!(!crisp_done.progress_layout.visible);
        assert_eq!(crisp_done.progress_layout.fill_fraction, 0.0);

        let mut reduced_card = ToolCardState::new_running(t0, ShellMotionMode::Fluid, true);
        assert!(reduced_card.set_status(
            ToolCardStatus::Success,
            t0 + Duration::from_millis(200),
            ShellMotionMode::Fluid,
            true,
        ));
        let reduced_done = compute_tool_card_visuals(
            &p,
            &reduced_card,
            t0 + Duration::from_millis(200),
            ShellMotionMode::Fluid,
            true,
        );
        assert!(!reduced_done.progress_layout.visible);
        assert_eq!(reduced_done.progress_layout.fill_fraction, 0.0);
    }

    #[test]
    fn earlier_latest_smooth_scroll_is_interruptible_wheel_cancels_and_preserves_per_session_auto_follow()
    {
        // Visibility logic at edges and mid-scroll.
        assert_eq!(
            compute_scroll_nav_visibility(0.0, 0.0),
            ScrollNavVisibility {
                show_earlier: false,
                show_latest: false
            }
        );
        assert_eq!(
            compute_scroll_nav_visibility(0.0, 600.0),
            ScrollNavVisibility {
                show_earlier: false,
                show_latest: true
            }
        );
        assert_eq!(
            compute_scroll_nav_visibility(-600.0, 600.0),
            ScrollNavVisibility {
                show_earlier: true,
                show_latest: false
            }
        );
        assert_eq!(
            compute_scroll_nav_visibility(-240.0, 600.0),
            ScrollNavVisibility {
                show_earlier: true,
                show_latest: true
            }
        );

        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        lab.shell_scroll_handle.set_offset(point(px(0.), px(-500.)));

        // Smooth scroll to Earlier from -500 -> 0 detaches auto-follow and animates smoothly.
        let start_up = lab.start_transcript_scroll_nav_with_metrics(
            ScrollNavTarget::Earlier,
            -500.0,
            600.0,
            t0,
            false,
        );
        let SmoothScrollStart::Animating { generation: gen_up, .. } = start_up else {
            panic!("Fluid scroll should animate");
        };
        assert!(!lab.shell_auto_follow);
        assert!(!lab.shell_sessions[0].auto_follow);

        let t_mid = t0 + Duration::from_millis(80);
        assert!(lab.should_request_display_frame(t_mid, false));
        let (y_mid, finished_mid) = lab
            .step_transcript_scroll_nav_with_metrics(600.0, t_mid, false)
            .expect("should sample mid-flight scroll");
        assert!(!finished_mid);
        assert!(y_mid > -500.0 && y_mid < 0.0);

        // Interrupt mid-flight toward Latest: preserves continuity, enables auto-follow, and
        // streaming ticks during flight keep auto-follow intact without queuing a competing snap.
        let start_down = lab.start_transcript_scroll_nav_with_metrics(
            ScrollNavTarget::Latest,
            y_mid,
            600.0,
            t_mid,
            false,
        );
        let SmoothScrollStart::Animating {
            generation: gen_down,
            ..
        } = start_down
        else {
            panic!("Mid-flight reversal should animate");
        };
        assert_ne!(gen_down, gen_up);
        assert!(lab.shell_auto_follow);
        let (y_rev_start, _) = lab
            .step_transcript_scroll_nav_with_metrics(600.0, t_mid, false)
            .unwrap();
        assert!((y_rev_start - y_mid).abs() < 0.5);

        lab.note_shell_streaming_scroll(y_rev_start, 600.0);
        assert!(lab.shell_auto_follow);
        assert!(!lab.pending_shell_scroll_bottom);

        // Manual wheel cancels smooth scroll immediately and stops display frames.
        let t_wheel = t_mid + Duration::from_millis(40);
        lab.on_shell_user_scroll(-260.0, 600.0, 24.0);
        assert!(!lab.transcript.smooth_scroll.active);
        assert!(!lab.shell_auto_follow);
        assert!(!lab.should_request_display_frame(t_wheel, false));
        assert!(!lab.finish_transcript_scroll_nav(gen_down, 600.0));

        // Per-session preservation across switch: session 0 stays at -260 / auto_follow=false,
        // session 1 starts its own smooth scroll and restores cleanly.
        lab.shell_scroll_handle.set_offset(point(px(0.), px(-260.)));
        assert!(lab.select_shell_session(1, t_wheel, false));
        let _ = lab.start_transcript_scroll_nav_with_metrics(
            ScrollNavTarget::Latest,
            -80.0,
            500.0,
            t_wheel,
            false,
        );
        assert!(lab.shell_auto_follow);
        assert!(lab.select_shell_session(0, t_wheel + Duration::from_millis(30), false));
        assert!(!lab.transcript.smooth_scroll.active);
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-260.)));
        assert!(!lab.shell_auto_follow);

        // Crisp and reduced motion snap immediately with zero display frames.
        let t_snap = t_wheel + Duration::from_millis(300);
        lab.set_shell_mode(ShellMotionMode::Crisp, t_snap, false);
        assert_eq!(
            lab.start_transcript_scroll_nav_with_metrics(
                ScrollNavTarget::Latest,
                -260.0,
                600.0,
                t_snap,
                false,
            ),
            SmoothScrollStart::Instant { target_y: -600.0 }
        );
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-600.)));
        assert!(lab.shell_auto_follow);
        assert!(!lab.should_request_display_frame(t_snap, false));

        lab.set_shell_mode(ShellMotionMode::Fluid, t_snap, true);
        assert_eq!(
            lab.start_transcript_scroll_nav_with_metrics(
                ScrollNavTarget::Earlier,
                -600.0,
                600.0,
                t_snap,
                true,
            ),
            SmoothScrollStart::Instant { target_y: 0.0 }
        );
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(0.)));
        assert!(!lab.shell_auto_follow);
        assert!(!lab.should_request_display_frame(t_snap, true));
    }
}
