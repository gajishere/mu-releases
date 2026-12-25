//! Fluid-only transcript message and tool activity card motion state, timing constants,
//! visual math, and progress bar renderer.
//!
//! Ported from Motion Lab (`examples/playground/motion_lab_transcript.rs` and `motion_lab.rs`)
//! with exact timing constants and `cubic-bezier(0.16, 1.0, 0.3, 1.0)` easing.
//! Every helper gates strictly on `is_fluid_active(motion)` (`AnimationFeel::Fluid` and
//! `!motion.is_reduced()`) so Instant and reduced motion render and time
//! identically to their static baseline with zero idle frames.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, Div, IntoElement as _, ParentElement as _, Rgba, Styled, div, px, relative,
};

use crate::model::FlightEntry;
use crate::ui::fluid_composer::{fluid_ease, is_fluid_active, lerp_rgba};
use crate::ui::fluid_controls::ScalarTrack;
use crate::ui::live_layer::{
    pulse_progress_sweep, pulse_sine, scene_pulse_since, scene_pulse_until,
};
use crate::ui::motion::MotionSpec;
use crate::ui::palette::OledPalette;

/// Newly appended message arrival duration (Motion Lab `SHELL_TURN_ENTER_MS`).
pub const TURN_ENTER_FLUID_MS: f32 = 260.0;
/// Message removal collapse + fade duration (Motion Lab `TURN_REMOVE_FLUID_MS`).
pub const TURN_REMOVE_FLUID_MS: f32 = 200.0;
/// Message hover-action reveal duration (Motion Lab `TURN_HOVER_FLUID_MS`).
pub const TURN_HOVER_FLUID_MS: f32 = 130.0;
/// Tool activity card expand/collapse duration (Motion Lab `TOOL_EXPAND_FLUID_MS`).
pub const TOOL_EXPAND_FLUID_MS: f32 = 200.0;
/// Tool activity card status change duration (Motion Lab `TOOL_STATUS_FLUID_MS`).
pub const TOOL_STATUS_FLUID_MS: f32 = 220.0;
/// Maximum continuous running progress animation duration (Motion Lab `TOOL_RUNNING_MAX_ANIM`).
pub const TOOL_RUNNING_MAX_ANIM: Duration = Duration::from_secs(12);
/// Running progress bar left-to-right sweep duration (Motion Lab `TOOL_PROGRESS_SWEEP_SECS`).
pub const TOOL_PROGRESS_SWEEP_SECS: f32 = 1.18;
/// Running progress bar full-width hold duration before looping (Motion Lab `TOOL_PROGRESS_HOLD_SECS`).
pub const TOOL_PROGRESS_HOLD_SECS: f32 = 0.12;
/// Full running progress cycle duration (`1.18s + 0.12s = 1.30s`).
pub const TOOL_PROGRESS_CYCLE_SECS: f32 = TOOL_PROGRESS_SWEEP_SECS + TOOL_PROGRESS_HOLD_SECS;
/// Tool activity card outer corner radius (shared by Fluid and non-Fluid paths).
pub const TOOL_CARD_CORNER_RADIUS_PX: f32 = 10.0;
/// Tool activity card border thickness (Motion Lab `TOOL_CARD_BORDER_PX`).
pub const TOOL_CARD_BORDER_PX: f32 = 1.0;
/// Full-width bottom progress strip height, flush to the inner bottom border (Motion Lab `TOOL_PROGRESS_HEIGHT_PX`).
pub const TOOL_PROGRESS_HEIGHT_PX: f32 = 2.0;
/// Full-height rounded backing painted inside the 2px overflow-hidden bottom strip so only the
/// bottom 2px slice of the rounded corner arc is visible without GPUI clamping the corner radius.
#[allow(dead_code)]
pub const TOOL_PROGRESS_ARC_HEIGHT_PX: f32 = TOOL_CARD_CORNER_RADIUS_PX * 2.0;
/// Inner corner radius inside the card's 1px border so the progress arc stays concentric with the
/// outer card corners without sticking out or leaving a gap.
#[allow(dead_code)]
pub const TOOL_PROGRESS_INNER_RADIUS_PX: f32 = TOOL_CARD_CORNER_RADIUS_PX - TOOL_CARD_BORDER_PX;

/// Visual outputs for a newly appended message's Fluid arrival transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnArrivalVisuals {
    pub opacity: f32,
    pub offset_y_px: f32,
}

impl TurnArrivalVisuals {
    pub const SETTLED: Self = Self {
        opacity: 1.0,
        offset_y_px: 0.0,
    };
}

/// Computes exact Motion Lab message arrival visuals (`opacity: 0.20..=1.0`, `offset_y_px: 6.0..=0.0`).
/// Returns static `(1.0, 0.0)` for non-Fluid feels or reduced motion.
pub fn compute_turn_arrival_visuals(enter_t: f32, motion: MotionSpec) -> TurnArrivalVisuals {
    if !is_fluid_active(motion) {
        return TurnArrivalVisuals::SETTLED;
    }
    let t = enter_t.clamp(0.0, 1.0);
    if t >= 0.999 {
        return TurnArrivalVisuals::SETTLED;
    }
    TurnArrivalVisuals {
        opacity: 0.20 + 0.80 * t,
        offset_y_px: 6.0 * (1.0 - t),
    }
}

/// Visual outputs for a message's Fluid 200ms removal transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnRemovalVisuals {
    pub visible: bool,
    pub opacity: f32,
    pub offset_y_px: f32,
    pub max_h_px: f32,
}

/// Computes exact Motion Lab message removal visuals over 200ms.
/// Snaps to hidden immediately for non-Fluid feels or reduced motion.
#[allow(dead_code)]
pub fn compute_turn_removal_visuals(
    removing: bool,
    remove_t: f32,
    collapse_ceiling_px: f32,
    motion: MotionSpec,
) -> TurnRemovalVisuals {
    if !removing {
        return TurnRemovalVisuals {
            visible: true,
            opacity: 1.0,
            offset_y_px: 0.0,
            max_h_px: collapse_ceiling_px,
        };
    }
    if !is_fluid_active(motion) {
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

/// Lifecycle status for a Fluid tool activity card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCardStatus {
    Running,
    Success,
    Failed,
}

impl ToolCardStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Success => "Done",
            Self::Failed => "Failed",
        }
    }
}

/// Per-tool-card Fluid animation state (only stored while actively animating or running).
#[derive(Debug, Clone)]
pub struct ToolCardMotionState {
    pub expanded: bool,
    pub expand_track: ScalarTrack,
    pub status: ToolCardStatus,
    pub prev_status: ToolCardStatus,
    pub status_track: ScalarTrack,
    pub running_started_at: Option<Instant>,
    pub turn_id: Option<String>,
}

impl ToolCardMotionState {
    pub fn settled(expanded: bool, status: ToolCardStatus) -> Self {
        Self {
            expanded,
            expand_track: ScalarTrack::settled(if expanded { 1.0 } else { 0.0 }),
            status,
            prev_status: status,
            status_track: ScalarTrack::settled(1.0),
            running_started_at: None,
            turn_id: None,
        }
    }

    pub fn new_running(
        expanded: bool,
        turn_id: Option<String>,
        now: Instant,
        motion: MotionSpec,
    ) -> Self {
        let fluid = is_fluid_active(motion);
        let mut status_track = ScalarTrack::settled(1.0);
        if fluid {
            status_track.restart(0.0, 1.0, now, TOOL_STATUS_FLUID_MS, false);
        }
        Self {
            expanded,
            expand_track: ScalarTrack::settled(if expanded { 1.0 } else { 0.0 }),
            status: ToolCardStatus::Running,
            prev_status: ToolCardStatus::Running,
            status_track,
            running_started_at: Some(now),
            turn_id,
        }
    }

    pub fn set_expanded(&mut self, expanded: bool, now: Instant, motion: MotionSpec) {
        self.expanded = expanded;
        let target = if expanded { 1.0 } else { 0.0 };
        if is_fluid_active(motion) {
            self.expand_track
                .set(target, now, TOOL_EXPAND_FLUID_MS, false);
        } else {
            self.expand_track.snap_to(target);
        }
    }

    pub fn set_status(
        &mut self,
        next: ToolCardStatus,
        now: Instant,
        motion: MotionSpec,
    ) -> bool {
        if self.status == next {
            return false;
        }
        self.prev_status = self.status;
        self.status = next;
        self.running_started_at = if next == ToolCardStatus::Running {
            Some(now)
        } else {
            None
        };
        if is_fluid_active(motion) {
            self.status_track
                .restart(0.0, 1.0, now, TOOL_STATUS_FLUID_MS, false);
        } else {
            self.status_track.snap_to(1.0);
        }
        true
    }

    /// When the running dot and progress line started, while they move at all.
    fn run_clock(&self, motion: MotionSpec) -> Option<Instant> {
        (is_fluid_active(motion) && self.status == ToolCardStatus::Running)
            .then_some(self.running_started_at)
            .flatten()
    }

    /// True if any finite track (expand/collapse or status transition) is still mid-flight.
    pub fn is_finite_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !is_fluid_active(motion) {
            return false;
        }
        self.expand_track.is_animating(now, false) || self.status_track.is_animating(now, false)
    }

    /// True when settled in a non-running state and safe to prune from the sparse map.
    pub fn is_prunable(&self, now: Instant, motion: MotionSpec) -> bool {
        if !is_fluid_active(motion) {
            return true;
        }
        self.status != ToolCardStatus::Running && !self.is_finite_animating(now, motion)
    }
}

/// Geometry and fill fraction for the flush full-width bottom running progress line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolCardProgressLayout {
    pub visible: bool,
    pub height_px: f32,
    pub arc_height_px: f32,
    pub corner_radius_px: f32,
    pub fill_fraction: f32,
}

/// Computes the bottom progress line layout for a card with the given outer corner radius and
/// border thickness. For standard tool cards (`8px` radius, `1px` border), inner radius is `7px`
/// and arc backing height is `16px`.
pub fn compute_tool_card_progress_layout_for(
    visible: bool,
    progress_fraction: f32,
    card_corner_radius_px: f32,
    card_border_px: f32,
) -> ToolCardProgressLayout {
    ToolCardProgressLayout {
        visible,
        height_px: TOOL_PROGRESS_HEIGHT_PX,
        arc_height_px: card_corner_radius_px * 2.0,
        corner_radius_px: (card_corner_radius_px - card_border_px).max(0.0),
        fill_fraction: if visible {
            progress_fraction.clamp(0.0, 1.0)
        } else {
            0.0
        },
    }
}

/// Default progress layout for an 8px-radius, 1px-border tool card (exact Motion Lab constants).
#[allow(dead_code)]
pub fn compute_tool_card_progress_layout(
    visible: bool,
    progress_fraction: f32,
) -> ToolCardProgressLayout {
    compute_tool_card_progress_layout_for(
        visible,
        progress_fraction,
        crate::ui::palette::corner_px(TOOL_CARD_CORNER_RADIUS_PX),
        TOOL_CARD_BORDER_PX,
    )
}

/// Computed visuals for a Fluid tool activity card on the current frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolCardVisuals {
    pub expand_t: f32,
    pub status_t: f32,
    pub chevron_angle_rad: f32,
    pub body_visible: bool,
    pub body_opacity: f32,
    pub body_offset_y_px: f32,
    pub running_pulse: f32,
    pub progress_fraction: f32,
    pub progress_layout: ToolCardProgressLayout,
    pub badge_bg: Rgba,
    pub badge_fg: Rgba,
    pub border_color: Rgba,
    pub show_status_badge: bool,
}

fn tool_status_colors(p: &OledPalette, status: ToolCardStatus) -> (Rgba, Rgba, Rgba) {
    match status {
        ToolCardStatus::Running => (p.signal_soft, p.signal_soft_fg, p.signal),
        ToolCardStatus::Success => (p.diff_add_bg, p.diff_add_fg, p.line),
        ToolCardStatus::Failed => (p.warn_bg, p.warn_fg, p.warn_fg),
    }
}

/// Computes exact Motion Lab tool activity card visuals for the given state and card corner radius.
fn running_pulse_and_progress(started_at: Instant, now: Instant) -> (f32, f32) {
    let elapsed = now
        .saturating_duration_since(started_at)
        .min(TOOL_RUNNING_MAX_ANIM)
        .as_secs_f32();
    let pulse = 0.45 + 0.55 * (0.5 + 0.5 * (elapsed * 4.8).sin());
    let phase = elapsed % TOOL_PROGRESS_CYCLE_SECS;
    let progress = if phase >= TOOL_PROGRESS_SWEEP_SECS {
        1.0
    } else {
        (phase / TOOL_PROGRESS_SWEEP_SECS).clamp(0.0, 1.0)
    };
    (pulse, progress)
}

pub fn compute_tool_card_visuals_for(
    p: &OledPalette,
    state: &ToolCardMotionState,
    now: Instant,
    motion: MotionSpec,
    card_corner_radius_px: f32,
    card_border_px: f32,
) -> ToolCardVisuals {
    let fluid = is_fluid_active(motion);
    let expand_t = if fluid {
        state.expand_track.sample(now, false).clamp(0.0, 1.0)
    } else if state.expanded {
        1.0
    } else {
        0.0
    };
    let status_t = if fluid {
        state.status_track.sample(now, false).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let (prev_bg, prev_fg, prev_border) = tool_status_colors(p, state.prev_status);
    let (curr_bg, curr_fg, curr_border) = tool_status_colors(p, state.status);
    let badge_bg = lerp_rgba(prev_bg, curr_bg, status_t);
    let badge_fg = lerp_rgba(prev_fg, curr_fg, status_t);
    let raw_border = lerp_rgba(prev_border, curr_border, status_t);
    let border_color = if fluid {
        match state.status {
            ToolCardStatus::Running => lerp_rgba(p.line, raw_border, 0.55),
            ToolCardStatus::Failed => lerp_rgba(p.line, raw_border, 0.45),
            ToolCardStatus::Success => lerp_rgba(raw_border, p.line, status_t),
        }
    } else {
        p.line
    };

    let completing_from_running = fluid
        && state.status == ToolCardStatus::Success
        && state.prev_status == ToolCardStatus::Running
        && status_t < 0.999;

    let (running_pulse, progress_fraction) = if state.status == ToolCardStatus::Running {
        if fluid {
            running_pulse_and_progress(state.running_started_at.unwrap_or(now), now)
        } else {
            (0.85, 0.55)
        }
    } else {
        (1.0, 1.0)
    };

    let progress_visible =
        fluid && (state.status == ToolCardStatus::Running || completing_from_running);
    let progress_layout = compute_tool_card_progress_layout_for(
        progress_visible,
        progress_fraction,
        card_corner_radius_px,
        card_border_px,
    );

    let show_status_badge = fluid
        && (state.status == ToolCardStatus::Running
            || state.status == ToolCardStatus::Failed
            || status_t < 0.999);

    ToolCardVisuals {
        expand_t,
        status_t,
        chevron_angle_rad: expand_t * std::f32::consts::FRAC_PI_2,
        body_visible: state.expanded || (fluid && expand_t > 0.005),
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
        show_status_badge,
    }
}

/// Computes tool card visuals using the standard 8px-radius / 1px-border tool card constants.
pub fn compute_tool_card_visuals(
    p: &OledPalette,
    state: &ToolCardMotionState,
    now: Instant,
    motion: MotionSpec,
) -> ToolCardVisuals {
    compute_tool_card_visuals_for(
        p,
        state,
        now,
        motion,
        crate::ui::palette::corner_px(TOOL_CARD_CORNER_RADIUS_PX),
        TOOL_CARD_BORDER_PX,
    )
}

/// Estimates natural height (px) of an inline diff body for clipping during Fluid expand/collapse.
pub fn estimate_tool_body_height_px(line_count: usize) -> f32 {
    (line_count as f32 * 18.0 + 16.0).clamp(32.0, 640.0)
}

/// Renders the Motion Lab flush full-width bottom progress line that follows the card's rounded
/// bottom corners without sticking out or reserving flow height.
///
/// While the card runs (`run_clock`), the line moves on the live layer.
pub fn render_tool_progress_bar(
    p: &OledPalette,
    _card_id: &str,
    progress: ToolCardProgressLayout,
    running_pulse: f32,
    run_clock: Option<Instant>,
    motion: MotionSpec,
) -> Option<Div> {
    if !progress.visible {
        return None;
    }
    let (track, signal) = (p.bg_3, p.signal);
    let track_el = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(progress.arc_height_px))
        .rounded(px(progress.corner_radius_px))
        .bg(track);
    let fill_el: Option<AnyElement> = match run_clock {
        Some(since) if motion.allow_ambient_pulse() => {
            let full_fill = div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(progress.arc_height_px))
                .rounded(px(progress.corner_radius_px))
                .bg(signal);
            Some(scene_pulse_since(
                pulse_progress_sweep(
                    TOOL_PROGRESS_CYCLE_SECS,
                    TOOL_PROGRESS_SWEEP_SECS,
                    0.45,
                    1.0,
                ),
                since,
                TOOL_RUNNING_MAX_ANIM,
                full_fill,
            ))
        }
        _ => (progress.fill_fraction > 0.0).then(|| {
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
                        .bg(signal)
                        .opacity(running_pulse),
                )
                .into_any_element()
        }),
    };
    Some(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(progress.height_px))
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(track_el)
                    .children(fill_el),
            ),
    )
}

/// The dot in a running card's status badge.
pub fn render_running_dot(
    _card_id: &str,
    color: Rgba,
    running_pulse: f32,
    run_clock: Option<Instant>,
    motion: MotionSpec,
) -> AnyElement {
    let dot = div().size(px(5.5)).rounded_full().bg(color);
    match run_clock {
        Some(since) if motion.allow_ambient_pulse() => scene_pulse_until(
            pulse_sine(1400, 0.0, 0.35, 1.0, 0.0),
            Some(since + TOOL_RUNNING_MAX_ANIM),
            dot,
        ),
        _ => dot.opacity(running_pulse).into_any_element(),
    }
}

/// Extracts a stable identifier for animatable transcript entries (user prompts and agent turns).
/// Returns `None` for `SystemNote`, which does not use message arrival motion.
fn animatable_entry_id(entry: &FlightEntry) -> Option<&str> {
    match entry {
        FlightEntry::Prompt { id, .. } | FlightEntry::AgentTurn { id, .. } => Some(id.as_str()),
        FlightEntry::SystemNote { .. } => None,
    }
}

#[derive(Debug, Clone)]
struct EntryArrivalTrack {
    entry_id: String,
    track: ScalarTrack,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct EntryRemovalTrack {
    entry_id: String,
    track: ScalarTrack,
}

/// Sparse per-window Fluid motion controller for transcript message arrivals, hover action
/// reveals, message removals, and tool activity cards.
///
/// Designed for 100,000-entry virtualised transcripts:
/// - Zero per-entry state for settled entries (pruned every frame).
/// - O(1) steady-state per-frame sync; visibility checks scan only the bounded `visible_range`.
/// - Zero frames requested when idle, when running cards are off screen, after the 12s cutoff,
///   or under non-Fluid / reduced motion.
#[derive(Debug, Clone, Default)]
pub struct FluidTranscriptState {
    active_session_id: Option<String>,
    observed_entry_len: usize,
    promoted_session_id: Option<String>,
    arrivals: HashMap<usize, EntryArrivalTrack>,
    hovers: HashMap<usize, ScalarTrack>,
    hover_pulses: HashMap<usize, (f32, f32, Instant)>,
    hover_gen: u64,
    removals: HashMap<usize, EntryRemovalTrack>,
    tool_cards: HashMap<String, ToolCardMotionState>,
    activity_card: Option<ToolCardMotionState>,
}

impl FluidTranscriptState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks `session_id` as a freshly promoted draft session so its first live-sent prompt
    /// animates cleanly on arrival even though the session id changed from the blank draft id.
    pub fn note_session_promoted(&mut self, session_id: &str) {
        self.promoted_session_id = Some(session_id.to_string());
    }

    /// Synchronises transcript motion state once per render frame for the active session.
    ///
    /// - Detects live-appended entries (`entries.len() > observed_entry_len`) on the already-active
    ///   session and starts their 260ms Fluid arrival track.
    /// - Session open / switch / disk load seeds `observed_entry_len` without animating.
    /// - Scrolling the virtualised transcript leaves `entries.len()` unchanged and never animates.
    /// - Prunes all settled tracks so memory and idle per-frame work stay O(1).
    #[allow(clippy::too_many_arguments)]
    pub fn sync_frame(
        &mut self,
        active_session_id: &str,
        entries: &[FlightEntry],
        activity_status: Option<ToolCardStatus>,
        activity_tools_expanded: bool,
        now: Instant,
        motion: MotionSpec,
    ) {
        let fluid = is_fluid_active(motion);
        let session_changed = self.active_session_id.as_deref() != Some(active_session_id);

        if session_changed {
            let promoted = self.promoted_session_id.take().as_deref() == Some(active_session_id);
            self.active_session_id = Some(active_session_id.to_string());
            self.arrivals.clear();
            self.hovers.clear();
            self.hover_pulses.clear();
            self.removals.clear();
            self.tool_cards.clear();
            self.activity_card = None;

            if promoted && fluid && entries.len() <= 4 {
                self.observed_entry_len = 0;
                self.start_arrivals_for_tail(entries, now);
            } else {
                self.observed_entry_len = entries.len();
            }
        } else if entries.len() > self.observed_entry_len {
            if fluid {
                self.start_arrivals_for_tail(entries, now);
            }
            self.observed_entry_len = entries.len();
        } else if entries.len() < self.observed_entry_len {
            self.observed_entry_len = entries.len();
            self.arrivals.retain(|&idx, _| idx < entries.len());
            self.hovers.retain(|&idx, _| idx < entries.len());
            self.hover_pulses.retain(|&idx, _| idx < entries.len());
            self.removals.retain(|&idx, _| idx < entries.len());
        }

        if !fluid {
            self.arrivals.clear();
            self.hovers.clear();
            self.hover_pulses.clear();
            self.removals.clear();
            self.tool_cards.clear();
            self.activity_card = None;
            return;
        }

        // Sync run-dock activity card status and tools expand state.
        if let Some(status) = activity_status {
            match &mut self.activity_card {
                Some(card) => {
                    card.set_status(status, now, motion);
                    if card.expanded != activity_tools_expanded {
                        card.set_expanded(activity_tools_expanded, now, motion);
                    }
                }
                None => {
                    if status == ToolCardStatus::Running {
                        self.activity_card = Some(ToolCardMotionState::new_running(
                            activity_tools_expanded,
                            None,
                            now,
                            motion,
                        ));
                    } else if activity_tools_expanded {
                        self.activity_card = Some(ToolCardMotionState::settled(true, status));
                    }
                }
            }
        } else {
            self.activity_card = None;
        }

        self.prune_settled(now, motion);
    }

    fn start_arrivals_for_tail(&mut self, entries: &[FlightEntry], now: Instant) {
        let start = self.observed_entry_len.min(entries.len());
        for (offset, entry) in entries[start..].iter().enumerate() {
            if let Some(entry_id) = animatable_entry_id(entry) {
                let mut track = ScalarTrack::settled(1.0);
                track.restart(0.0, 1.0, now, TURN_ENTER_FLUID_MS, false);
                self.arrivals.insert(
                    start + offset,
                    EntryArrivalTrack {
                        entry_id: entry_id.to_string(),
                        track,
                    },
                );
            }
        }
    }

    /// Prunes all settled tracks so idle entries occupy zero memory.
    pub fn prune_settled(&mut self, now: Instant, motion: MotionSpec) {
        if !is_fluid_active(motion) {
            self.arrivals.clear();
            self.hovers.clear();
            self.hover_pulses.clear();
            self.removals.clear();
            self.tool_cards.clear();
            self.activity_card = None;
            return;
        }
        self.arrivals
            .retain(|_, entry| entry.track.is_animating(now, false));
        self.hovers
            .retain(|_, track| track.is_animating(now, false) || track.target() > 1e-4);
        self.hover_pulses.retain(|_, (_, _, started_at)| {
            now.saturating_duration_since(*started_at).as_secs_f32() * 1000.0 < TURN_HOVER_FLUID_MS
        });
        self.removals
            .retain(|_, entry| entry.track.is_animating(now, false));
        self.tool_cards
            .retain(|_, card| !card.is_prunable(now, motion));
        if self
            .activity_card
            .as_ref()
            .is_some_and(|c| c.is_prunable(now, motion) && !c.expanded)
        {
            self.activity_card = None;
        }
    }

    /// Samples arrival visuals for `(entry_idx, entry_id)`.
    pub fn arrival_visuals(
        &self,
        entry_idx: usize,
        entry_id: &str,
        now: Instant,
        motion: MotionSpec,
    ) -> TurnArrivalVisuals {
        if !is_fluid_active(motion) {
            return TurnArrivalVisuals::SETTLED;
        }
        match self.arrivals.get(&entry_idx) {
            Some(entry) if entry.entry_id == entry_id => {
                let t = entry.track.sample(now, false);
                compute_turn_arrival_visuals(t, motion)
            }
            _ => TurnArrivalVisuals::SETTLED,
        }
    }

    /// Updates hover state for a transcript entry's action bar (130ms Fluid reveal).
    /// Returns `true` if state changed and caller should notify.
    pub fn set_entry_hovered(
        &mut self,
        entry_idx: usize,
        hovered: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> bool {
        if !is_fluid_active(motion) {
            if !self.hovers.is_empty() {
                self.hovers.clear();
            }
            return false;
        }
        let target = if hovered { 1.0 } else { 0.0 };
        if !hovered && !self.hovers.contains_key(&entry_idx) {
            return false;
        }
        let track = self
            .hovers
            .entry(entry_idx)
            .or_insert_with(|| ScalarTrack::settled(0.0));
        if (track.target() - target).abs() >= 1e-4 {
            let cur = track.sample(now, false).clamp(0.0, 1.0);
            track.set(target, now, TURN_HOVER_FLUID_MS, false);
            self.hover_pulses.insert(entry_idx, (cur, target, now));
            self.hover_gen = self.hover_gen.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Monotonic generation bumped whenever any entry's hover target changes (for cache keys).
    pub fn hover_gen(&self) -> u64 {
        self.hover_gen
    }

    /// Returns `Some((from_opacity, to_opacity, started_at))` while entry `entry_idx`'s action
    /// bar should animate via zero-draw `ScenePulse` (`OneShotEaseOut`).
    pub fn entry_action_pulse(
        &self,
        entry_idx: usize,
        force_visible: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> Option<(f32, f32, Instant)> {
        if force_visible || !is_fluid_active(motion) {
            return None;
        }
        let &(from, to, started_at) = self.hover_pulses.get(&entry_idx)?;
        if now.saturating_duration_since(started_at).as_secs_f32() * 1000.0 < TURN_HOVER_FLUID_MS {
            Some((from, to, started_at))
        } else {
            None
        }
    }

    /// Samples hover-reveal opacity (`0.0..=1.0`) for an entry's action buttons.
    /// Always `1.0` when `force_visible` is true or outside active Fluid mode.
    pub fn entry_action_opacity(
        &self,
        entry_idx: usize,
        force_visible: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> f32 {
        if force_visible || !is_fluid_active(motion) {
            return 1.0;
        }
        self.hovers
            .get(&entry_idx)
            .map_or(0.0, |track| track.sample(now, false).clamp(0.0, 1.0))
    }

    /// Starts a Fluid 200ms removal animation for `(entry_idx, entry_id)`.
    #[allow(dead_code)]
    pub fn start_entry_removal(
        &mut self,
        entry_idx: usize,
        entry_id: &str,
        now: Instant,
        motion: MotionSpec,
    ) -> bool {
        if !is_fluid_active(motion) {
            return false;
        }
        self.hovers.remove(&entry_idx);
        self.hover_pulses.remove(&entry_idx);
        let mut track = ScalarTrack::settled(0.0);
        track.restart(0.0, 1.0, now, TURN_REMOVE_FLUID_MS, false);
        self.removals.insert(
            entry_idx,
            EntryRemovalTrack {
                entry_id: entry_id.to_string(),
                track,
            },
        );
        true
    }

    /// Samples removal visuals for `(entry_idx, entry_id)`.
    #[allow(dead_code)]
    pub fn removal_visuals(
        &self,
        entry_idx: usize,
        entry_id: &str,
        collapse_ceiling_px: f32,
        now: Instant,
        motion: MotionSpec,
    ) -> TurnRemovalVisuals {
        match self.removals.get(&entry_idx) {
            Some(entry) if entry.entry_id == entry_id => {
                let t = entry.track.sample(now, !is_fluid_active(motion));
                compute_turn_removal_visuals(true, t, collapse_ceiling_px, motion)
            }
            _ => compute_turn_removal_visuals(false, 0.0, collapse_ceiling_px, motion),
        }
    }

    /// Records that a tool card has started running on `session_id`.
    /// Repeated upserts for an already-running tool preserve `running_started_at` so the
    /// progress phase and 12s cutoff are never reset by preview updates.
    pub fn note_tool_running(
        &mut self,
        session_id: &str,
        turn_id: &str,
        tool_id: &str,
        expanded: bool,
        now: Instant,
        motion: MotionSpec,
    ) {
        if !is_fluid_active(motion)
            || self.active_session_id.as_deref() != Some(session_id)
        {
            return;
        }
        match self.tool_cards.get_mut(tool_id) {
            Some(card) => {
                if card.status != ToolCardStatus::Running {
                    card.set_status(ToolCardStatus::Running, now, motion);
                }
                if card.expanded != expanded {
                    card.set_expanded(expanded, now, motion);
                }
            }
            None => {
                self.tool_cards.insert(
                    tool_id.to_string(),
                    ToolCardMotionState::new_running(
                        expanded,
                        Some(turn_id.to_string()),
                        now,
                        motion,
                    ),
                );
            }
        }
    }

    /// Transitions a single tool card's status (e.g. `Running -> Success` or `Failed`).
    pub fn note_tool_status(
        &mut self,
        session_id: &str,
        tool_id: &str,
        status: ToolCardStatus,
        now: Instant,
        motion: MotionSpec,
    ) {
        if !is_fluid_active(motion)
            || self.active_session_id.as_deref() != Some(session_id)
        {
            return;
        }
        if let Some(card) = self.tool_cards.get_mut(tool_id) {
            card.set_status(status, now, motion);
        }
    }

    /// Settles all running tool cards belonging to `turn_id` on `session_id`.
    pub fn settle_turn_tools(
        &mut self,
        session_id: &str,
        turn_id: &str,
        status: ToolCardStatus,
        now: Instant,
        motion: MotionSpec,
    ) {
        if !is_fluid_active(motion)
            || self.active_session_id.as_deref() != Some(session_id)
        {
            return;
        }
        for card in self.tool_cards.values_mut() {
            if card.status == ToolCardStatus::Running && card.turn_id.as_deref() == Some(turn_id) {
                card.set_status(status, now, motion);
            }
        }
    }

    /// Settles all remaining running tool cards on `session_id` (e.g. on `RunCompleted`).
    pub fn settle_session_tools(
        &mut self,
        session_id: &str,
        status: ToolCardStatus,
        now: Instant,
        motion: MotionSpec,
    ) {
        if !is_fluid_active(motion)
            || self.active_session_id.as_deref() != Some(session_id)
        {
            return;
        }
        for card in self.tool_cards.values_mut() {
            if card.status == ToolCardStatus::Running {
                card.set_status(status, now, motion);
            }
        }
    }

    /// Starts or reverses a tool card's 200ms Fluid expand/collapse transition.
    pub fn set_tool_expanded(
        &mut self,
        session_id: &str,
        tool_id: &str,
        expanded: bool,
        now: Instant,
        motion: MotionSpec,
    ) {
        if !is_fluid_active(motion)
            || self.active_session_id.as_deref() != Some(session_id)
        {
            return;
        }
        let card = self
            .tool_cards
            .entry(tool_id.to_string())
            .or_insert_with(|| ToolCardMotionState::settled(!expanded, ToolCardStatus::Success));
        card.set_expanded(expanded, now, motion);
    }

    /// Samples visuals for a tool card in `render_tool_card`.
    /// Untracked settled cards return static settled visuals without allocating map state.
    pub fn tool_card_visuals(
        &self,
        p: &OledPalette,
        tool_id: &str,
        expanded: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> (ToolCardVisuals, ToolCardStatus) {
        if let Some(card) = self.tool_cards.get(tool_id) {
            (compute_tool_card_visuals(p, card, now, motion), card.status)
        } else {
            let settled = ToolCardMotionState::settled(expanded, ToolCardStatus::Success);
            (
                compute_tool_card_visuals(p, &settled, now, motion),
                ToolCardStatus::Success,
            )
        }
    }

    /// When tool card `tool_id` started its running animation, if it has one.
    pub fn tool_card_run_clock(&self, tool_id: &str, motion: MotionSpec) -> Option<Instant> {
        self.tool_cards.get(tool_id)?.run_clock(motion)
    }

    /// Same for the run-dock activity card.
    pub fn activity_card_run_clock(&self, motion: MotionSpec) -> Option<Instant> {
        self.activity_card.as_ref()?.run_clock(motion)
    }

    /// Starts or reverses the run-dock activity card's tool-list expand/collapse transition.
    pub fn set_activity_tools_expanded(
        &mut self,
        expanded: bool,
        live: bool,
        now: Instant,
        motion: MotionSpec,
    ) {
        if !is_fluid_active(motion) {
            return;
        }
        let status = if live {
            ToolCardStatus::Running
        } else {
            ToolCardStatus::Success
        };
        let card = self
            .activity_card
            .get_or_insert_with(|| ToolCardMotionState::settled(!expanded, status));
        card.set_expanded(expanded, now, motion);
    }

    /// Samples visuals for the run-dock activity card (`surface_card` uses 10px radius, 1px border).
    pub fn activity_card_visuals(
        &self,
        p: &OledPalette,
        expanded: bool,
        live: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> ToolCardVisuals {
        if let Some(card) = &self.activity_card {
            compute_tool_card_visuals_for(p, card, now, motion, 10.0, 1.0)
        } else {
            let status = if live {
                ToolCardStatus::Running
            } else {
                ToolCardStatus::Success
            };
            let settled = ToolCardMotionState::settled(expanded, status);
            compute_tool_card_visuals_for(p, &settled, now, motion, 10.0, 1.0)
        }
    }

    /// True only while at least one layout-affecting Fluid transcript transition (entry arrival,
    /// removal, or tool card expand/status transition) is mid-flight. Entry hover action-bar
    /// fades run zero-draw via `ScenePulse` so hovering/scrolling never wakes the transcript view.
    pub fn any_layout_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !is_fluid_active(motion) {
            return false;
        }
        if self.arrivals.values().any(|e| e.track.is_animating(now, false))
            || self.removals.values().any(|e| e.track.is_animating(now, false))
        {
            return true;
        }
        self.tool_cards
            .values()
            .chain(&self.activity_card)
            .any(|card| card.is_finite_animating(now, motion))
    }

    /// True only while at least one Fluid transcript transition is actively mid-flight. A running
    /// card's dot and progress line are not included: they play on the live layer.
    #[allow(dead_code)]
    pub fn any_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !is_fluid_active(motion) {
            return false;
        }
        if self.arrivals.values().any(|e| e.track.is_animating(now, false))
            || self.hovers.values().any(|t| t.is_animating(now, false))
            || self.removals.values().any(|e| e.track.is_animating(now, false))
        {
            return true;
        }
        self.tool_cards
            .values()
            .chain(&self.activity_card)
            .any(|card| card.is_finite_animating(now, motion))
    }

    #[cfg(test)]
    pub(crate) fn tracked_counts(&self) -> (usize, usize, usize, usize) {
        (
            self.arrivals.len(),
            self.hovers.len(),
            self.removals.len(),
            self.tool_cards.len(),
        )
    }
}

/// Convenience helper for easing curves in tests/callers.
#[allow(dead_code)]
#[inline]
pub fn transcript_ease(t: f32) -> f32 {
    fluid_ease(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AnimationFeel, AppearanceSettings};
    use crate::model::{AgentRoleKind, EffortLevel, ModelSpec, TokenUsage, ToolCallEntry};
    use chrono::Local;

    fn fluid() -> MotionSpec {
        MotionSpec::new(AnimationFeel::Fluid, false)
    }

    fn fluid_reduced() -> MotionSpec {
        MotionSpec::new(AnimationFeel::Fluid, true)
    }

    fn palette() -> OledPalette {
        OledPalette::from_appearance(&AppearanceSettings::default())
    }

    fn make_prompt(id: &str) -> FlightEntry {
        FlightEntry::Prompt {
            id: id.to_string(),
            text: "hello".into(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: None,
        }
    }

    fn make_turn(id: &str, tools: Vec<ToolCallEntry>, details_expanded: bool) -> FlightEntry {
        FlightEntry::AgentTurn {
            id: id.to_string(),
            role: "Lead".into(),
            kind: AgentRoleKind::Lead,
            model: ModelSpec::sonnet(),
            effort: EffortLevel::Medium,
            ultracode: false,
            worker_badge: None,
            body: "reply".into(),
            duration_label: "1.0s".into(),
            tokens: TokenUsage::default(),
            tokens_per_sec: None,
            tools,
            streaming: false,
            thinking: false,
            thinking_ms: 0,
            thinking_started_at: None,
            thought_text: String::new(),
            details_expanded,
            parsed_segments: Vec::new(),
            parsed_body_len: 0,
        }
    }

    fn make_tool(id: &str, expanded: bool) -> ToolCallEntry {
        ToolCallEntry {
            id: id.to_string(),
            verb: "edit".into(),
            target: "src/main.rs".into(),
            added: 2,
            removed: 1,
            lines: vec!["+line1".into(), "-line2".into()],
            expanded,
        }
    }

    #[test]
    fn arrival_animates_only_live_appended_entries_not_loaded_switched_or_scrolled() {
        let mut st = FluidTranscriptState::new();
        let t0 = Instant::now();
        let m = fluid();

        // 1. Opening a session loaded from disk with 3 existing entries: NONE animate.
        let mut entries = vec![
            make_prompt("p0"),
            make_turn("t0", vec![], false),
            make_prompt("p1"),
        ];
        st.sync_frame("s1", &entries, None, false, t0, m);
        assert!(!st.any_animating(t0, m));
        assert_eq!(st.tracked_counts().0, 0);
        assert_eq!(st.arrival_visuals(0, "p0", t0, m), TurnArrivalVisuals::SETTLED);
        assert_eq!(st.arrival_visuals(2, "p1", t0, m), TurnArrivalVisuals::SETTLED);

        // 2. Scrolling the virtualised transcript (changing visible_range only): NONE animate.
        st.sync_frame(
            "s1",
            &entries,
            None,
            false,
            t0 + Duration::from_millis(16),
            m,
        );
        assert!(!st.any_animating(t0 + Duration::from_millis(16), m));
        assert_eq!(st.tracked_counts().0, 0);

        // 3. Live append of a new agent turn on the active session: animates over 260ms.
        let t1 = t0 + Duration::from_millis(40);
        entries.push(make_turn("t1", vec![], false));
        st.sync_frame("s1", &entries, None, false, t1, m);
        assert!(st.any_animating(t1, m));
        assert_eq!(st.tracked_counts().0, 1);
        // Existing entries remain settled.
        assert_eq!(st.arrival_visuals(0, "p0", t1, m), TurnArrivalVisuals::SETTLED);
        // Newly appended entry starts at opacity 0.20, offset_y +6.0px.
        let start_vis = st.arrival_visuals(3, "t1", t1, m);
        assert!((start_vis.opacity - 0.20).abs() < 1e-4);
        assert!((start_vis.offset_y_px - 6.0).abs() < 1e-4);

        let t_mid = t1 + Duration::from_millis(80);
        let mid_vis = st.arrival_visuals(3, "t1", t_mid, m);
        assert!(mid_vis.opacity > 0.20 && mid_vis.opacity < 1.0);
        assert!(mid_vis.offset_y_px > 0.0 && mid_vis.offset_y_px < 6.0);

        // 4. Settled after 260ms -> pruned cleanly, zero idle frames.
        let t_done = t1 + Duration::from_millis(TURN_ENTER_FLUID_MS as u64 + 5);
        st.sync_frame("s1", &entries, None, false, t_done, m);
        assert!(!st.any_animating(t_done, m));
        assert_eq!(st.tracked_counts().0, 0);
        assert_eq!(st.arrival_visuals(3, "t1", t_done, m), TurnArrivalVisuals::SETTLED);

        // 5. Switching to another session with existing entries: NONE animate.
        let s2_entries = vec![make_prompt("s2-p0"), make_turn("s2-t0", vec![], false)];
        st.sync_frame("s2", &s2_entries, None, false, t_done, m);
        assert!(!st.any_animating(t_done, m));
        assert_eq!(st.tracked_counts().0, 0);
        assert_eq!(st.arrival_visuals(0, "s2-p0", t_done, m), TurnArrivalVisuals::SETTLED);
    }

    #[test]
    fn hover_reveal_and_removal_animate_and_prune_cleanly() {
        let mut st = FluidTranscriptState::new();
        let t0 = Instant::now();
        let m = fluid();
        let entries = vec![make_prompt("p0")];
        st.sync_frame("s1", &entries, None, false, t0, m);

        // Rest action opacity is 0.0 in Fluid unless force_visible.
        assert_eq!(st.entry_action_opacity(0, false, t0, m), 0.0);
        assert_eq!(st.entry_action_opacity(0, true, t0, m), 1.0);

        // Hover-in over 130ms.
        assert!(st.set_entry_hovered(0, true, t0, m));
        assert!(st.any_animating(t0 + Duration::from_millis(40), m));
        let mid_op = st.entry_action_opacity(0, false, t0 + Duration::from_millis(40), m);
        assert!(mid_op > 0.0 && mid_op < 1.0);
        let t_in = t0 + Duration::from_millis(TURN_HOVER_FLUID_MS as u64 + 5);
        assert_eq!(st.entry_action_opacity(0, false, t_in, m), 1.0);
        assert!(!st.any_animating(t_in, m));

        // Hover-out settles to 0.0 and prunes from map.
        assert!(st.set_entry_hovered(0, false, t_in, m));
        let t_out = t_in + Duration::from_millis(TURN_HOVER_FLUID_MS as u64 + 5);
        st.prune_settled(t_out, m);
        assert_eq!(st.tracked_counts().1, 0);
        assert!(!st.any_animating(t_out, m));

        // Removal animates collapse + fade over 200ms and prunes when done.
        assert!(st.start_entry_removal(0, "p0", t_out, m));
        let t_rem_mid = t_out + Duration::from_millis(70);
        assert!(st.any_animating(t_rem_mid, m));
        let rem_mid = st.removal_visuals(0, "p0", 200.0, t_rem_mid, m);
        assert!(rem_mid.visible);
        assert!(rem_mid.opacity > 0.0 && rem_mid.opacity < 1.0);
        assert!(rem_mid.max_h_px > 0.0 && rem_mid.max_h_px < 200.0);
        assert!(rem_mid.offset_y_px < 0.0 && rem_mid.offset_y_px > -8.0);

        let t_rem_done = t_out + Duration::from_millis(TURN_REMOVE_FLUID_MS as u64 + 5);
        let rem_done = st.removal_visuals(0, "p0", 200.0, t_rem_done, m);
        assert!(!rem_done.visible);
        assert_eq!(rem_done.max_h_px, 0.0);
        st.prune_settled(t_rem_done, m);
        assert_eq!(st.tracked_counts().2, 0);
        assert!(!st.any_animating(t_rem_done, m));
    }

    #[test]
    fn tool_card_expand_collapse_interrupt_and_status_transitions() {
        let p = palette();
        let mut st = FluidTranscriptState::new();
        let t0 = Instant::now();
        let m = fluid();
        let entries = vec![make_turn("t1", vec![make_tool("tc1", false)], true)];
        st.sync_frame("s1", &entries, None, false, t0, m);

        // Start expand (200ms).
        st.set_tool_expanded("s1", "tc1", true, t0, m);
        let t_mid = t0 + Duration::from_millis(60);
        assert!(st.any_animating(t_mid, m));
        let (vis_mid, _) = st.tool_card_visuals(&p, "tc1", true, t_mid, m);
        assert!(vis_mid.body_visible);
        assert!(vis_mid.expand_t > 0.0 && vis_mid.expand_t < 1.0);
        assert!(vis_mid.chevron_angle_rad > 0.0 && vis_mid.chevron_angle_rad < std::f32::consts::FRAC_PI_2);

        // Mid-flight collapse reversal preserves continuity with zero jump.
        st.set_tool_expanded("s1", "tc1", false, t_mid, m);
        let (vis_rev, _) = st.tool_card_visuals(&p, "tc1", false, t_mid, m);
        assert!((vis_rev.expand_t - vis_mid.expand_t).abs() < 1e-4);

        let t_closed = t_mid + Duration::from_millis(TOOL_EXPAND_FLUID_MS as u64 + 20);
        st.prune_settled(t_closed, m);
        assert!(!st.any_animating(t_closed, m));
        assert_eq!(st.tracked_counts().3, 0);

        // Running -> Success (220ms) holds full-width progress flash then hides and prunes.
        st.note_tool_running("s1", "t1", "tc1", false, t_closed, m);
        st.sync_frame("s1", &entries, None, false, t_closed, m);
        assert!(st.any_animating(t_closed + Duration::from_millis(50), m));

        let t_ok = t_closed + Duration::from_millis(400);
        st.note_tool_status("s1", "tc1", ToolCardStatus::Success, t_ok, m);
        let (vis_flash, status_ok) = st.tool_card_visuals(&p, "tc1", false, t_ok, m);
        assert_eq!(status_ok, ToolCardStatus::Success);
        assert!(vis_flash.progress_layout.visible);
        assert_eq!(vis_flash.progress_layout.fill_fraction, 1.0);

        let t_ok_settled = t_ok + Duration::from_millis(TOOL_STATUS_FLUID_MS as u64 + 10);
        let (vis_done, _) = st.tool_card_visuals(&p, "tc1", false, t_ok_settled, m);
        assert!(!vis_done.progress_layout.visible);
        assert_eq!(vis_done.progress_layout.fill_fraction, 0.0);
        st.prune_settled(t_ok_settled, m);
        assert_eq!(st.tracked_counts().3, 0);
        assert!(!st.any_animating(t_ok_settled, m));

        // Running -> Failed hides progress immediately with no false full-width flash.
        let t_run2 = t_ok_settled + Duration::from_millis(50);
        st.note_tool_running("s1", "t1", "tc1", false, t_run2, m);
        let t_fail = t_run2 + Duration::from_millis(120);
        st.note_tool_status("s1", "tc1", ToolCardStatus::Failed, t_fail, m);
        let (vis_fail, status_fail) = st.tool_card_visuals(&p, "tc1", false, t_fail, m);
        assert_eq!(status_fail, ToolCardStatus::Failed);
        assert!(!vis_fail.progress_layout.visible);
        assert_eq!(vis_fail.progress_layout.fill_fraction, 0.0);
    }

    #[test]
    fn progress_sweep_reaches_full_width_holds_120ms_loops_and_stops_at_12s() {
        let p = palette();
        let t0 = Instant::now();
        let m = fluid();
        let card = ToolCardMotionState::new_running(false, Some("t1".into()), t0, m);

        // 0ms -> 0.0
        let v0 = compute_tool_card_visuals(&p, &card, t0, m);
        assert!(v0.progress_layout.visible);
        assert_eq!(v0.progress_layout.fill_fraction, 0.0);
        assert_eq!(v0.progress_layout.height_px, TOOL_PROGRESS_HEIGHT_PX);
        assert_eq!(v0.progress_layout.arc_height_px, TOOL_PROGRESS_ARC_HEIGHT_PX);
        assert_eq!(v0.progress_layout.corner_radius_px, TOOL_PROGRESS_INNER_RADIUS_PX);

        // 590ms -> 0.5
        let v_half = compute_tool_card_visuals(&p, &card, t0 + Duration::from_millis(590), m);
        assert!((v_half.progress_layout.fill_fraction - 0.5).abs() < 1e-4);

        // 1180ms -> reaches 1.0
        let v_end = compute_tool_card_visuals(&p, &card, t0 + Duration::from_millis(1180), m);
        assert_eq!(v_end.progress_layout.fill_fraction, 1.0);

        // 1240ms and 1299ms -> holds at 1.0 during 120ms hold
        let v_hold_mid = compute_tool_card_visuals(&p, &card, t0 + Duration::from_millis(1240), m);
        assert_eq!(v_hold_mid.progress_layout.fill_fraction, 1.0);
        let v_hold_end = compute_tool_card_visuals(&p, &card, t0 + Duration::from_millis(1299), m);
        assert_eq!(v_hold_end.progress_layout.fill_fraction, 1.0);

        // 1300ms -> loops cleanly back to 0.0
        let v_loop = compute_tool_card_visuals(&p, &card, t0 + Duration::from_millis(1300), m);
        assert_eq!(v_loop.progress_layout.fill_fraction, 0.0);

        // The line stops at the 12s cutoff.
        let v_12 = compute_tool_card_visuals(&p, &card, t0 + TOOL_RUNNING_MAX_ANIM, m);
        let v_late = compute_tool_card_visuals(&p, &card, t0 + Duration::from_secs(60), m);
        assert_eq!(v_12.progress_layout, v_late.progress_layout);

        // Once its status intro is over, a running card asks for no full window redraws:
        // its dot and line play on the live layer.
        let mut st = FluidTranscriptState::new();
        let entries = vec![
            make_prompt("p0"),
            make_turn("t1", vec![make_tool("tc1", false)], true),
        ];
        st.sync_frame("s1", &entries, None, false, t0, m);
        st.note_tool_running("s1", "t1", "tc1", false, t0, m);
        assert_eq!(st.tool_card_run_clock("tc1", m), Some(t0));
        let t_1s = t0 + Duration::from_secs(1);
        st.sync_frame("s1", &entries, None, false, t_1s, m);
        assert!(!st.any_animating(t_1s, m));
    }

    #[test]
    fn non_fluid_and_reduced_motion_are_strictly_static_with_zero_frames() {
        let p = palette();
        let t0 = Instant::now();
        for m in [
            MotionSpec::new(AnimationFeel::Instant, false),
            fluid_reduced(),
        ] {
            let mut st = FluidTranscriptState::new();
            let mut entries = vec![make_prompt("p0")];
            st.sync_frame("s1", &entries, None, false, t0, m);
            entries.push(make_turn("t1", vec![make_tool("tc1", false)], true));
            st.sync_frame("s1", &entries, None, false, t0, m);
            assert!(!st.any_animating(t0, m));
            assert_eq!(st.arrival_visuals(1, "t1", t0, m), TurnArrivalVisuals::SETTLED);

            assert!(!st.set_entry_hovered(0, true, t0, m));
            assert_eq!(st.entry_action_opacity(0, false, t0, m), 1.0);

            assert!(!st.start_entry_removal(0, "p0", t0, m));
            let rem = compute_turn_removal_visuals(true, 0.3, 200.0, m);
            assert!(!rem.visible);
            assert_eq!(rem.max_h_px, 0.0);

            st.note_tool_running("s1", "t1", "tc1", false, t0, m);
            st.set_tool_expanded("s1", "tc1", true, t0, m);
            assert!(!st.any_animating(t0, m));
            assert_eq!(st.tracked_counts(), (0, 0, 0, 0));

            let (vis, _) = st.tool_card_visuals(&p, "tc1", true, t0, m);
            assert!(vis.body_visible);
            assert_eq!(vis.expand_t, 1.0);
            assert_eq!(vis.body_opacity, 1.0);
            assert_eq!(vis.body_offset_y_px, 0.0);
            assert!(!vis.progress_layout.visible);
            assert_eq!(vis.border_color, p.line);
        }
    }
}
