//! Fluid-only composer and reply motion state, timing constants, and visual helpers.
//!
//! Ported from Motion Lab (`examples/playground/motion_lab.rs`) with exact timing constants
//! and `cubic-bezier(0.16, 1.0, 0.3, 1.0)` easing. Every helper gates strictly on
//! `motion.is_fluid_family() && !motion.is_reduced()` so Instant and system reduced
//! motion render and time identically to their static baseline.

use std::time::{Duration, Instant};

use gpui_kit::{
    Rgba,
    base::{Easing, animation::cubic_bezier},
    component::text::TextViewMotion,
};

use crate::ui::motion::{ComposerHeightTrack, MotionSpec};
use crate::ui::palette::OledPalette;

/// Composer auto-grow bounds matching `TextareaState::auto_grow(1, 5)`.
pub const COMPOSER_MIN_ROWS: usize = 1;
pub const COMPOSER_MAX_ROWS: usize = 5;
/// Default line height (px) before the first `TextareaState::line_height()` measurement.
pub const COMPOSER_DEFAULT_LINE_HEIGHT_PX: f32 = 20.0;
/// Total vertical padding around the textarea's text lines:
/// wrapper `.py_1p5()` (6px × 2 = 12px) + `gpui-component` medium Textarea internal `input_py` (8px × 2 = 16px).
pub const COMPOSER_INPUT_TOTAL_PAD_Y_PX: f32 = 28.0;
/// Minimum height (px) of the composer input row.
pub const COMPOSER_INPUT_MIN_HEIGHT_PX: f32 = 44.0;
/// Composer upward-grow/contract transition duration (Motion Lab `COMPOSER_GROW_FLUID_MS`).
pub const COMPOSER_GROW_FLUID_MS: f32 = 220.0;
/// Composer focus border/tint/depth transition duration (Motion Lab `COMPOSER_FOCUS_FLUID_MS`).
pub const COMPOSER_FOCUS_FLUID_MS: f32 = 220.0;
/// Empty-to-ready Send button color emphasis transition duration (Motion Lab `COMPOSER_READY_FLUID_MS`).
pub const COMPOSER_READY_FLUID_MS: f32 = 180.0;
/// Send-to-Stop morph duration (Motion Lab `COMPOSER_WORKING_FLUID_MS`).
pub const COMPOSER_WORKING_FLUID_MS: f32 = 240.0;
/// Thinking-to-first-words hand-off fade duration (Motion Lab `SHELL_HANDOFF_FLUID_MS`).
pub const STREAM_HANDOFF_FLUID_MS: f32 = 200.0;
/// Newly arrived streamed word/chunk settle duration (Motion Lab `SHELL_CHUNK_SETTLE_FLUID_MS`).
pub const STREAM_CHUNK_FADE_FLUID_MS: u64 = 140;
/// Per-word stagger within a newly arrived streamed chunk (matches gpui-component's 10ms cadence
/// so a burst lights up smoothly within one 140ms settle window).
pub const STREAM_WORD_STAGGER_FLUID_MS: u64 = 10;

/// Thinking indicator gentle dot wave period (`TAU / 4.4 rad/s ≈ 1428ms`, Motion Lab).
pub const THINKING_DOT_PERIOD_MS: u64 = 1428;
/// Thinking indicator phase offset between adjacent dots (Motion Lab `0.75 rad`).
pub const THINKING_DOT_PHASE_RAD: f32 = 0.75;
/// Thinking indicator label breathing period (`TAU / 3.8 rad/s ≈ 1653ms`, Motion Lab).
pub const THINKING_LABEL_PERIOD_MS: u64 = 1653;
/// Streaming live cursor breathing period (`1.05s`, Motion Lab).
pub const STREAM_CURSOR_PERIOD_MS: u64 = 1050;

/// Production Send/Stop button is 28×28 (`rounded_full()` = 14px radius).
pub const SEND_CORNER_RADIUS_PX: f32 = 14.0;
/// Rounded-square Stop corner radius during/after Fluid morph (matches Motion Lab `9.0`).
pub const STOP_CORNER_RADIUS_PX: f32 = 9.0;

/// Returns true only when `Fluid` is active and reduced motion is off.
#[inline]
pub fn is_fluid_active(motion: MotionSpec) -> bool {
    motion.is_fluid_family() && !motion.is_reduced()
}

/// Expo-out curve shared by Motion Lab Fluid transitions (`cubic-bezier(0.16, 1.0, 0.3, 1.0)`).
#[inline]
pub fn fluid_ease(t: f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0)(t.clamp(0.0, 1.0))
}

#[inline]
pub fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Finite, monotonic expo-out scalar track with smooth mid-flight reversals.
/// Snaps immediately when Fluid is inactive or reduced motion is enabled, and stops
/// animating as soon as its duration elapses (zero idle redraws).
#[derive(Debug, Clone, Copy, Default)]
pub struct FluidScalarTrack {
    start: Option<Instant>,
    from: f32,
    target: f32,
    duration_ms: f32,
}

impl FluidScalarTrack {
    #[allow(dead_code)]
    pub const fn settled(value: f32) -> Self {
        Self {
            start: None,
            from: value,
            target: value,
            duration_ms: 0.0,
        }
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn sample(&self, now: Instant, fluid_active: bool) -> f32 {
        if !fluid_active {
            return self.target;
        }
        let Some(start) = self.start else {
            return self.target;
        };
        if self.duration_ms <= 0.0 {
            return self.target;
        }
        let raw_t = (now.saturating_duration_since(start).as_secs_f32() * 1000.0
            / self.duration_ms)
            .clamp(0.0, 1.0);
        if raw_t >= 1.0 {
            return self.target;
        }
        self.from + (self.target - self.from) * fluid_ease(raw_t)
    }

    pub fn is_animating(&self, now: Instant, fluid_active: bool) -> bool {
        if !fluid_active || self.duration_ms <= 0.0 {
            return false;
        }
        self.start.is_some_and(|s| {
            now.saturating_duration_since(s).as_secs_f32() * 1000.0 < self.duration_ms
        })
    }

    pub fn set(&mut self, new_target: f32, now: Instant, duration_ms: f32, fluid_active: bool) {
        let clamped = new_target.clamp(0.0, 1.0);
        let current = self.sample(now, fluid_active);
        if !fluid_active || duration_ms <= 0.0 || (clamped - current).abs() < 1e-4 {
            self.from = clamped;
            self.target = clamped;
            self.duration_ms = 0.0;
            self.start = None;
            return;
        }
        let distance = (clamped - current).abs().clamp(0.0, 1.0);
        self.from = current;
        self.target = clamped;
        // Exact `duration_ms` on full 0<->1 travel; proportionally tighter on mid-flight reversal.
        self.duration_ms = duration_ms * crate::ui::motion::speed() * (0.45 + 0.55 * distance);
        self.start = Some(now);
    }

    pub fn snap_to(&mut self, value: f32) {
        let clamped = value.clamp(0.0, 1.0);
        self.from = clamped;
        self.target = clamped;
        self.duration_ms = 0.0;
        self.start = None;
    }
}

/// Computes the exact native auto-grow composer input-row height (px) from
/// `TextareaState::display_map().wrap_row_count()` and laid-out line height.
/// Returns whole logical pixels so animated composer growth never shimmers or jumps on settle.
pub fn compute_composer_input_target_height_px(
    wrap_row_count: usize,
    line_height_px: Option<f32>,
) -> f32 {
    let clamped_rows = wrap_row_count.clamp(COMPOSER_MIN_ROWS, COMPOSER_MAX_ROWS);
    let lh = line_height_px
        .filter(|v| v.is_finite() && *v > 1.0)
        .unwrap_or(COMPOSER_DEFAULT_LINE_HEIGHT_PX);
    let text_h = (clamped_rows as f32 * lh).ceil();
    (text_h + COMPOSER_INPUT_TOTAL_PAD_Y_PX)
        .max(COMPOSER_INPUT_MIN_HEIGHT_PX)
        .round()
}

/// Per-window Fluid motion state for composer height, focus, empty->ready Send, Send-to-Stop morph, and thinking->stream hand-off.
#[derive(Debug, Clone)]
pub struct FluidComposerState {
    height_track: ComposerHeightTrack,
    focus_track: FluidScalarTrack,
    ready_track: FluidScalarTrack,
    working_track: FluidScalarTrack,
    height_initialized: bool,
    focus_initialized: bool,
    ready_initialized: bool,
    working_initialized: bool,
    last_height_px: f32,
    last_focus_t: f32,
    last_ready_t: f32,
    last_working_t: f32,
    handoff_turn: Option<(String, String, Instant)>,
}

impl Default for FluidComposerState {
    fn default() -> Self {
        Self {
            height_track: ComposerHeightTrack::settled(COMPOSER_INPUT_MIN_HEIGHT_PX),
            focus_track: FluidScalarTrack::default(),
            ready_track: FluidScalarTrack::default(),
            working_track: FluidScalarTrack::default(),
            height_initialized: false,
            focus_initialized: false,
            ready_initialized: false,
            working_initialized: false,
            last_height_px: COMPOSER_INPUT_MIN_HEIGHT_PX,
            last_focus_t: 0.0,
            last_ready_t: 0.0,
            last_working_t: 0.0,
            handoff_turn: None,
        }
    }
}

impl FluidComposerState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Synchronises the bottom-anchored composer height track with the textarea's measured wrapped
    /// row count and line height. Returns `true` if the target height changed.
    pub fn sync_height(
        &mut self,
        wrap_row_count: usize,
        line_height_px: Option<f32>,
        now: Instant,
        motion: MotionSpec,
    ) -> bool {
        let target = compute_composer_input_target_height_px(wrap_row_count, line_height_px);
        let fluid = is_fluid_active(motion);
        let changed = if !self.height_initialized {
            self.height_initialized = true;
            self.height_track.snap_to(target);
            true
        } else if !fluid {
            let prev = self.height_track.target();
            self.height_track.snap_to(target);
            (prev - target).abs() >= 0.25
        } else {
            self.height_track
                .set(target, now, COMPOSER_GROW_FLUID_MS, false)
        };
        self.last_height_px = self.height_track.sample(now, !fluid);
        changed
    }

    /// Immediately snaps the composer height track (e.g. on session switch) without animating.
    pub fn snap_height(&mut self, wrap_row_count: usize, line_height_px: Option<f32>) {
        let target = compute_composer_input_target_height_px(wrap_row_count, line_height_px);
        self.height_initialized = true;
        self.height_track.snap_to(target);
        self.last_height_px = target;
    }

    pub fn last_height_px(&self) -> f32 {
        self.last_height_px
    }

    pub fn target_height_px(&self) -> f32 {
        self.height_track.target()
    }

    /// Synchronises the composer focus track with the current focus state and caches this frame's sample.
    pub fn sync_focus(&mut self, focused: bool, now: Instant, motion: MotionSpec) -> f32 {
        let target = if focused { 1.0 } else { 0.0 };
        let fluid = is_fluid_active(motion);
        if !self.focus_initialized {
            self.focus_initialized = true;
            self.focus_track.snap_to(target);
        } else if !fluid {
            self.focus_track.snap_to(target);
        } else if (self.focus_track.target() - target).abs() > 1e-4 {
            self.focus_track
                .set(target, now, COMPOSER_FOCUS_FLUID_MS, true);
        }
        self.last_focus_t = self.focus_track.sample(now, fluid);
        self.last_focus_t
    }

    /// Synchronises the empty-to-ready Send button track with actual sendability and caches this frame's sample.
    pub fn sync_ready(&mut self, ready: bool, now: Instant, motion: MotionSpec) -> f32 {
        let target = if ready { 1.0 } else { 0.0 };
        let fluid = is_fluid_active(motion);
        if !self.ready_initialized {
            self.ready_initialized = true;
            self.ready_track.snap_to(target);
        } else if !fluid {
            self.ready_track.snap_to(target);
        } else if (self.ready_track.target() - target).abs() > 1e-4 {
            self.ready_track
                .set(target, now, COMPOSER_READY_FLUID_MS, true);
        }
        self.last_ready_t = self.ready_track.sample(now, fluid);
        self.last_ready_t
    }

    /// Immediately snaps the empty-to-ready Send track (e.g. on session switch) without animating.
    pub fn snap_ready(&mut self, ready: bool) {
        let target = if ready { 1.0 } else { 0.0 };
        self.ready_initialized = true;
        self.ready_track.snap_to(target);
        self.last_ready_t = target;
    }

    /// Synchronises the Send-to-Stop morph track with the current run state and caches this frame's sample.
    pub fn sync_working(
        &mut self,
        running: bool,
        showing_continue: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> f32 {
        let target = if running { 1.0 } else { 0.0 };
        let fluid = is_fluid_active(motion);
        if !self.working_initialized {
            self.working_initialized = true;
            self.working_track.snap_to(target);
        } else if !fluid || (!running && showing_continue) {
            self.working_track.snap_to(target);
        } else if (self.working_track.target() - target).abs() > 1e-4 {
            self.working_track
                .set(target, now, COMPOSER_WORKING_FLUID_MS, true);
        }
        self.last_working_t = self.working_track.sample(now, fluid);
        self.last_working_t
    }

    /// Records the instant a turn transitions from thinking/empty into its first visible streamed text.
    pub fn note_first_streamed_text(
        &mut self,
        session_id: &str,
        turn_id: &str,
        now: Instant,
        motion: MotionSpec,
    ) {
        if is_fluid_active(motion) {
            self.handoff_turn = Some((session_id.to_string(), turn_id.to_string(), now));
        } else {
            self.handoff_turn = None;
        }
    }

    /// True while a thinking-to-first-words hand-off fade is actively running.
    pub fn has_active_handoff(&self, now: Instant, motion: MotionSpec) -> bool {
        if !is_fluid_active(motion) {
            return false;
        }
        self.handoff_turn.as_ref().is_some_and(|(_, _, started_at)| {
            now.saturating_duration_since(*started_at).as_secs_f32() * 1000.0
                < STREAM_HANDOFF_FLUID_MS
        })
    }

    /// Prunes the hand-off entry once its 200ms window has elapsed or Fluid is disabled.
    pub fn prune_handoff(&mut self, now: Instant, motion: MotionSpec) {
        if !is_fluid_active(motion) {
            self.handoff_turn = None;
            return;
        }
        if let Some((_, _, started_at)) = &self.handoff_turn {
            let elapsed_ms = now.saturating_duration_since(*started_at).as_secs_f32() * 1000.0;
            if elapsed_ms >= STREAM_HANDOFF_FLUID_MS {
                self.handoff_turn = None;
            }
        }
    }

    /// Returns the hand-off opacity for a turn's body (`0.28..=1.0` over 200ms in Fluid, `1.0` otherwise).
    pub fn handoff_opacity_for(
        &self,
        session_id: &str,
        turn_id: &str,
        streaming: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> f32 {
        if !streaming || !is_fluid_active(motion) {
            return 1.0;
        }
        if let Some((sid, tid, started_at)) = &self.handoff_turn {
            if sid == session_id && tid == turn_id {
                let elapsed_ms = now.saturating_duration_since(*started_at).as_secs_f32() * 1000.0;
                return compute_stream_handoff_opacity(elapsed_ms, motion);
            }
        }
        1.0
    }

    pub fn last_focus_t(&self) -> f32 {
        self.last_focus_t
    }

    pub fn last_ready_t(&self) -> f32 {
        self.last_ready_t
    }

    pub fn last_working_t(&self) -> f32 {
        self.last_working_t
    }

    /// True only while a finite Fluid track or hand-off is actively mid-flight.
    /// Returns `false` when idle, non-Fluid, or under reduced motion.
    pub fn any_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        let fluid = is_fluid_active(motion);
        if !fluid {
            return false;
        }
        let handoff_active = self.handoff_turn.as_ref().is_some_and(|(_, _, started_at)| {
            now.saturating_duration_since(*started_at).as_secs_f32() * 1000.0
                < STREAM_HANDOFF_FLUID_MS
        });
        self.height_track.is_animating(now, false)
            || self.focus_track.is_animating(now, true)
            || self.ready_track.is_animating(now, true)
            || self.working_track.is_animating(now, true)
            || handoff_active
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComposerFocusVisuals {
    pub surface_bg: Rgba,
    pub border_color: Rgba,
    pub shadow_color: Rgba,
    pub shadow_offset_y_px: f32,
    pub shadow_blur_px: f32,
    pub shadow_spread_px: f32,
}

/// Computes composer surface tint, border colour, and subtle neutral directional focus depth.
/// For non-Fluid or reduced motion, returns the exact static production surface and border with zero shadow.
pub fn compute_composer_focus_visuals(
    p: &OledPalette,
    focus_t: f32,
    focused: bool,
    plan_mode: bool,
    motion: MotionSpec,
) -> ComposerFocusVisuals {
    if !is_fluid_active(motion) {
        return ComposerFocusVisuals {
            surface_bg: p.bg_1,
            border_color: if plan_mode {
                p.signal
            } else if focused {
                p.line_strong
            } else {
                p.line
            },
            shadow_color: Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            },
            shadow_offset_y_px: 0.0,
            shadow_blur_px: 0.0,
            shadow_spread_px: 0.0,
        };
    }
    let t = focus_t.clamp(0.0, 1.0);
    // Match Motion Lab's subtle focus surface tint and calmer border weight.
    let focused_bg = if p.is_light {
        lerp_rgba(lerp_rgba(p.bg_1, p.bg_0, 0.65), p.signal, 0.025)
    } else {
        lerp_rgba(lerp_rgba(p.bg_1, p.bg_2, 0.58), p.signal, 0.03)
    };
    let border_weight = if p.is_light { 0.50 } else { 0.55 };
    let shadow_color = if p.is_light {
        Rgba {
            r: 0.22,
            g: 0.18,
            b: 0.12,
            a: 0.05 * t,
        }
    } else {
        Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.24 * t,
        }
    };
    ComposerFocusVisuals {
        surface_bg: lerp_rgba(p.bg_1, focused_bg, t),
        border_color: if plan_mode {
            p.signal
        } else {
            lerp_rgba(p.line, lerp_rgba(p.line_strong, p.signal, border_weight), t)
        },
        shadow_color,
        shadow_offset_y_px: 4.0 * t,
        shadow_blur_px: 14.0 * t,
        shadow_spread_px: 0.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SendStopMorphVisuals {
    pub show_stop_icon: bool,
    pub corner_radius_px: f32,
    pub icon_scale: f32,
    pub bg_color: Rgba,
    pub icon_color: Rgba,
}

/// Computes Send-to-Stop button morph and empty->ready Send color visuals while keeping
/// production colours and 28×28 geometry.
/// For non-Fluid or reduced motion, returns the exact static production Send or Stop appearance.
fn send_ink(p: &OledPalette) -> Rgba {
    if p.ui.main.is_some() { p.ui.accent_fg } else { p.ui.base }
}

pub fn compute_send_stop_morph_visuals(
    p: &OledPalette,
    working_t: f32,
    ready_t: f32,
    running: bool,
    motion: MotionSpec,
) -> SendStopMorphVisuals {
    if !is_fluid_active(motion) {
        return if running {
            SendStopMorphVisuals {
                show_stop_icon: true,
                corner_radius_px: SEND_CORNER_RADIUS_PX,
                icon_scale: 1.0,
                bg_color: p.signal,
                icon_color: p.signal_fg,
            }
        } else {
            SendStopMorphVisuals {
                show_stop_icon: false,
                corner_radius_px: SEND_CORNER_RADIUS_PX,
                icon_scale: 1.0,
                bg_color: p.ink_1,
                icon_color: send_ink(p),
            }
        };
    }
    let w = working_t.clamp(0.0, 1.0);
    let r = ready_t.clamp(0.0, 1.0);
    let show_stop_icon = w >= 0.5;
    let corner_radius_px =
        SEND_CORNER_RADIUS_PX + (STOP_CORNER_RADIUS_PX - SEND_CORNER_RADIUS_PX) * w;
    let icon_scale = 1.0 - 0.18 * (1.0 - (2.0 * w - 1.0).abs());
    let send_bg = lerp_rgba(p.bg_2, p.ink_1, r);
    let send_icon = lerp_rgba(p.ink_3, send_ink(p), r);
    SendStopMorphVisuals {
        show_stop_icon,
        corner_radius_px,
        icon_scale,
        bg_color: lerp_rgba(send_bg, p.signal, w),
        icon_color: lerp_rgba(send_icon, p.signal_fg, w),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThinkingDotFrame {
    pub opacity: f32,
    pub offset_y_px: f32,
}

/// Computes one dot's opacity and vertical offset for the Fluid gentle thinking wave.
/// Matches Motion Lab's `compute_thinking_visuals`: `wave = sin(delta * TAU - i * 0.75)`.
pub fn compute_thinking_dot_frame(
    cycle_delta: f32,
    dot_index: usize,
    motion: MotionSpec,
) -> ThinkingDotFrame {
    if !is_fluid_active(motion) {
        return ThinkingDotFrame {
            opacity: 0.65,
            offset_y_px: 0.0,
        };
    }
    let angle = cycle_delta.rem_euclid(1.0) * std::f32::consts::TAU
        - (dot_index as f32) * THINKING_DOT_PHASE_RAD;
    let wave = angle.sin();
    ThinkingDotFrame {
        opacity: 0.38 + 0.58 * (0.5 + 0.5 * wave),
        offset_y_px: -1.4 * wave,
    }
}

/// Computes the Fluid thinking label breathing opacity (`0.78..=0.98`, Motion Lab).
pub fn compute_thinking_label_opacity(cycle_delta: f32, motion: MotionSpec) -> f32 {
    if !is_fluid_active(motion) {
        return 1.0;
    }
    0.78 + 0.20 * (0.5 + 0.5 * (cycle_delta.rem_euclid(1.0) * std::f32::consts::TAU).cos())
}

/// Computes the Fluid thinking-to-first-words hand-off opacity (`0.28..=1.0` over 200ms).
pub fn compute_stream_handoff_opacity(elapsed_ms: f32, motion: MotionSpec) -> f32 {
    if !is_fluid_active(motion) {
        return 1.0;
    }
    let raw = (elapsed_ms.max(0.0) / STREAM_HANDOFF_FLUID_MS).clamp(0.0, 1.0);
    if raw >= 1.0 {
        1.0
    } else {
        0.28 + 0.72 * fluid_ease(raw)
    }
}

/// Computes the Fluid subtle live streaming cursor opacity (`0.28..=0.92` over 1.05s).
/// Returns `0.0` when not streaming, non-Fluid, or under reduced motion.
pub fn compute_stream_cursor_opacity(cycle_delta: f32, streaming: bool, motion: MotionSpec) -> f32 {
    if !streaming || !is_fluid_active(motion) {
        return 0.0;
    }
    let wave = 0.5 + 0.5 * (cycle_delta.rem_euclid(1.0) * std::f32::consts::TAU).cos();
    0.28 + 0.64 * wave
}

/// Word-fade timing schedule for Fluid streaming prose inside `TextView::markdown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFadeSchedule {
    pub fade_ms: u64,
    pub stagger_ms: u64,
    pub use_fluid_bezier: bool,
}

/// Returns the Fluid word-fade schedule when streaming in non-reduced Fluid mode,
/// or `None` so non-Fluid/reduced modes keep their existing `.stream_fade(fade)` behaviour untouched.
pub fn compute_stream_fade_schedule(
    streaming: bool,
    motion: MotionSpec,
) -> Option<StreamFadeSchedule> {
    if !streaming || !is_fluid_active(motion) {
        return None;
    }
    Some(StreamFadeSchedule {
        fade_ms: STREAM_CHUNK_FADE_FLUID_MS,
        stagger_ms: STREAM_WORD_STAGGER_FLUID_MS,
        use_fluid_bezier: true,
    })
}

/// Builds the `TextViewMotion` for Fluid streaming prose, or `None` for non-Fluid/reduced/idle.
pub fn fluid_text_view_motion(streaming: bool, motion: MotionSpec) -> Option<TextViewMotion> {
    let sched = compute_stream_fade_schedule(streaming, motion)?;
    Some(
        TextViewMotion::default()
            .with_stream_fade(Duration::from_millis(sched.fade_ms))
            .with_stream_fade_stagger(Duration::from_millis(sched.stagger_ms))
            .with_stream_fade_easing(Easing::CubicBezier {
                x1: 0.16,
                y1: 1.0,
                x2: 0.3,
                y2: 1.0,
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AnimationFeel, AppearanceSettings};

    fn fluid_spec() -> MotionSpec {
        MotionSpec::new(AnimationFeel::Fluid, false)
    }

    fn fluid_reduced_spec() -> MotionSpec {
        MotionSpec::new(AnimationFeel::Fluid, true)
    }

    fn test_palette() -> OledPalette {
        OledPalette::from_appearance(&AppearanceSettings::default())
    }

    #[test]
    fn focus_in_and_out_timing_fluid_only() {
        let mut state = FluidComposerState::new();
        let t0 = Instant::now();
        let fluid = fluid_spec();

        // First sync seeds cleanly without animating.
        assert_eq!(state.sync_focus(false, t0, fluid), 0.0);
        assert!(!state.any_animating(t0, fluid));

        // Focus gained: animates over 220ms.
        let t_start = state.sync_focus(true, t0, fluid);
        assert!(t_start <= 0.01);
        assert!(state.any_animating(t0, fluid));

        let t_mid = t0 + Duration::from_millis(110);
        let mid_val = state.sync_focus(true, t_mid, fluid);
        assert!(mid_val > 0.5 && mid_val < 1.0, "expected eased mid value, got {mid_val}");
        assert!(state.any_animating(t_mid, fluid));

        // Settled at 220ms: stops animating (zero idle frames).
        let t_done = t0 + Duration::from_millis(220);
        assert_eq!(state.sync_focus(true, t_done, fluid), 1.0);
        assert!(!state.any_animating(t_done, fluid));

        // Focus lost: animates back to 0.0 over 220ms.
        assert_eq!(state.sync_focus(false, t_done, fluid), 1.0);
        assert!(state.any_animating(t_done, fluid));
        let t_blur_mid = t_done + Duration::from_millis(80);
        let blur_mid = state.sync_focus(false, t_blur_mid, fluid);
        assert!(blur_mid > 0.0 && blur_mid < 1.0, "expected mid blur, got {blur_mid}");
        let t_blur_done = t_done + Duration::from_millis(220);
        assert_eq!(state.sync_focus(false, t_blur_done, fluid), 0.0);
        assert!(!state.any_animating(t_blur_done, fluid));
    }

    #[test]
    fn focus_visuals_static_for_non_fluid_and_reduced() {
        let p = test_palette();
        let light_p = OledPalette::from_appearance(&AppearanceSettings {
            theme: crate::config::SurfaceTheme::PaperLight,
            ..AppearanceSettings::default()
        });
        for spec in [
            MotionSpec::new(AnimationFeel::Instant, false),
            fluid_reduced_spec(),
        ] {
            let focused_vis = compute_composer_focus_visuals(&p, 0.5, true, false, spec);
            assert_eq!(focused_vis.surface_bg, p.bg_1);
            assert_eq!(focused_vis.border_color, p.line_strong);
            assert_eq!(focused_vis.shadow_color.a, 0.0);
            assert_eq!(focused_vis.shadow_offset_y_px, 0.0);
            assert_eq!(focused_vis.shadow_blur_px, 0.0);
            assert_eq!(focused_vis.shadow_spread_px, 0.0);

            let unfocused_vis = compute_composer_focus_visuals(&p, 0.5, false, false, spec);
            assert_eq!(unfocused_vis.surface_bg, p.bg_1);
            assert_eq!(unfocused_vis.border_color, p.line);
            assert_eq!(unfocused_vis.shadow_color.a, 0.0);

            let plan_vis = compute_composer_focus_visuals(&p, 0.5, false, true, spec);
            assert_eq!(plan_vis.surface_bg, p.bg_1);
            assert_eq!(plan_vis.border_color, p.signal);
            assert_eq!(plan_vis.shadow_color.a, 0.0);
        }

        // Fluid produces Motion Lab focus tint + neutral directional depth (no accent halo) and preserves plan mode.
        let fluid = fluid_spec();
        let rest_vis = compute_composer_focus_visuals(&p, 0.0, false, false, fluid);
        assert_eq!(rest_vis.surface_bg, p.bg_1);
        assert_eq!(rest_vis.border_color, p.line);
        assert_eq!(rest_vis.shadow_color.a, 0.0);

        let vis = compute_composer_focus_visuals(&p, 1.0, true, false, fluid);
        assert_ne!(vis.surface_bg, p.bg_1);
        assert_eq!(vis.border_color, lerp_rgba(p.line_strong, p.signal, 0.55));
        assert_eq!(vis.shadow_color.r, 0.0);
        assert_eq!(vis.shadow_color.g, 0.0);
        assert_eq!(vis.shadow_color.b, 0.0);
        assert!((vis.shadow_color.a - 0.24).abs() < 1e-5);
        assert!((vis.shadow_offset_y_px - 4.0).abs() < 1e-5);
        assert!((vis.shadow_blur_px - 14.0).abs() < 1e-5);
        assert_eq!(vis.shadow_spread_px, 0.0);

        let plan_fluid = compute_composer_focus_visuals(&p, 1.0, true, true, fluid);
        assert_eq!(plan_fluid.border_color, p.signal);

        let light_vis = compute_composer_focus_visuals(&light_p, 1.0, true, false, fluid);
        assert_ne!(light_vis.surface_bg, light_p.bg_1);
        assert_eq!(
            light_vis.border_color,
            lerp_rgba(light_p.line_strong, light_p.signal, 0.50)
        );
        assert!((light_vis.shadow_color.a - 0.05).abs() < 1e-5);
        assert!((light_vis.shadow_offset_y_px - 4.0).abs() < 1e-5);
        assert_eq!(light_vis.shadow_spread_px, 0.0);
    }

    #[test]
    fn send_stop_morph_forward_back_and_interrupted() {
        let mut state = FluidComposerState::new();
        let t0 = Instant::now();
        let fluid = fluid_spec();
        let p = test_palette();

        // Seed idle.
        assert_eq!(state.sync_working(false, false, t0, fluid), 0.0);
        assert!(!state.any_animating(t0, fluid));

        // Run starts: morph forward 0.0 -> 1.0 over 240ms.
        let w0 = state.sync_working(true, false, t0, fluid);
        assert_eq!(w0, 0.0);
        assert!(state.any_animating(t0, fluid));

        // Mid-flight at 60ms.
        let t_mid = t0 + Duration::from_millis(60);
        let w_mid = state.sync_working(true, false, t_mid, fluid);
        assert!(w_mid > 0.2 && w_mid < 0.95, "expected mid morph, got {w_mid}");

        // Interrupt mid-flight (stop before settling): preserves continuity, no snap.
        let w_rev_start = state.sync_working(false, false, t_mid, fluid);
        assert!((w_rev_start - w_mid).abs() < 1e-4, "interruption must preserve position");
        assert!(state.any_animating(t_mid, fluid));

        // Settles back to 0.0 after full budget.
        let t_rev_done = t_mid + Duration::from_millis(240);
        assert_eq!(state.sync_working(false, false, t_rev_done, fluid), 0.0);
        assert!(!state.any_animating(t_rev_done, fluid));

        // Check morph visuals: icon swaps at w = 0.5 with 0.82 scale dip, circle 14 -> square 9.
        let vis_send_empty = compute_send_stop_morph_visuals(&p, 0.0, 0.0, false, fluid);
        assert!(!vis_send_empty.show_stop_icon);
        assert_eq!(vis_send_empty.corner_radius_px, SEND_CORNER_RADIUS_PX);
        assert_eq!(vis_send_empty.icon_scale, 1.0);
        assert_eq!(vis_send_empty.bg_color, p.bg_2);
        assert_eq!(vis_send_empty.icon_color, p.ink_3);

        let vis_send = compute_send_stop_morph_visuals(&p, 0.0, 1.0, false, fluid);
        assert!(!vis_send.show_stop_icon);
        assert_eq!(vis_send.corner_radius_px, SEND_CORNER_RADIUS_PX);
        assert_eq!(vis_send.icon_scale, 1.0);
        assert_eq!(vis_send.bg_color, p.ink_1);
        assert_eq!(vis_send.icon_color, send_ink(&p));

        let vis_half = compute_send_stop_morph_visuals(&p, 0.5, 1.0, true, fluid);
        assert!(vis_half.show_stop_icon);
        assert!((vis_half.icon_scale - 0.82).abs() < 1e-4);

        let vis_stop = compute_send_stop_morph_visuals(&p, 1.0, 0.0, true, fluid);
        assert!(vis_stop.show_stop_icon);
        assert_eq!(vis_stop.corner_radius_px, STOP_CORNER_RADIUS_PX);
        assert_eq!(vis_stop.icon_scale, 1.0);
        assert_eq!(vis_stop.bg_color, p.signal);
        assert_eq!(vis_stop.icon_color, p.signal_fg);
    }

    #[test]
    fn send_ready_color_interpolates_over_180ms_and_preserves_disabled_and_non_fluid() {
        let mut state = FluidComposerState::new();
        let t0 = Instant::now();
        let fluid = fluid_spec();
        let p = test_palette();

        // Seed empty (disabled) without animating.
        assert_eq!(state.sync_ready(false, t0, fluid), 0.0);
        assert!(!state.any_animating(t0, fluid));

        // Transition empty -> ready over 180ms.
        assert_eq!(state.sync_ready(true, t0, fluid), 0.0);
        assert!(state.any_animating(t0, fluid));

        let t_mid = t0 + Duration::from_millis(90);
        let r_mid = state.sync_ready(true, t_mid, fluid);
        assert!(r_mid > 0.5 && r_mid < 1.0, "expected eased mid ready_t, got {r_mid}");
        let vis_mid = compute_send_stop_morph_visuals(&p, 0.0, r_mid, false, fluid);
        assert_ne!(vis_mid.bg_color, p.bg_2);
        assert_ne!(vis_mid.bg_color, p.ink_1);

        let t_done = t0 + Duration::from_millis(180);
        assert_eq!(state.sync_ready(true, t_done, fluid), 1.0);
        assert!(!state.any_animating(t_done, fluid));

        // Session switch snap resets cleanly without animating.
        state.snap_ready(false);
        assert_eq!(state.last_ready_t(), 0.0);
        assert!(!state.any_animating(t_done, fluid));

        // Non-Fluid and reduced motion snap immediately without animating.
        for spec in [
            MotionSpec::new(AnimationFeel::Instant, false),
            fluid_reduced_spec(),
        ] {
            let mut static_state = FluidComposerState::new();
            assert_eq!(static_state.sync_ready(false, t0, spec), 0.0);
            assert_eq!(static_state.sync_ready(true, t0, spec), 1.0);
            assert!(!static_state.any_animating(t0, spec));
        }
    }

    #[test]
    fn send_stop_morph_static_for_non_fluid_and_reduced() {
        let p = test_palette();
        let t0 = Instant::now();
        for spec in [
            MotionSpec::new(AnimationFeel::Instant, false),
            fluid_reduced_spec(),
        ] {
            let mut state = FluidComposerState::new();
            assert_eq!(state.sync_working(false, false, t0, spec), 0.0);
            assert_eq!(state.sync_working(true, false, t0, spec), 1.0);
            assert!(!state.any_animating(t0, spec));

            let stop_vis = compute_send_stop_morph_visuals(&p, 0.3, 0.0, true, spec);
            assert!(stop_vis.show_stop_icon);
            assert_eq!(stop_vis.corner_radius_px, SEND_CORNER_RADIUS_PX);
            assert_eq!(stop_vis.icon_scale, 1.0);
            assert_eq!(stop_vis.bg_color, p.signal);

            let send_vis = compute_send_stop_morph_visuals(&p, 0.7, 0.0, false, spec);
            assert!(!send_vis.show_stop_icon);
            assert_eq!(send_vis.corner_radius_px, SEND_CORNER_RADIUS_PX);
            assert_eq!(send_vis.icon_scale, 1.0);
            assert_eq!(send_vis.bg_color, p.ink_1);
        }
    }

    #[test]
    fn thinking_wave_and_handoff_fluid_vs_static() {
        let fluid = fluid_spec();
        let d0 = compute_thinking_dot_frame(0.25, 0, fluid);
        let d1 = compute_thinking_dot_frame(0.25, 1, fluid);
        assert!(d0.opacity >= 0.38 && d0.opacity <= 0.96);
        assert!(d0.offset_y_px.abs() <= 1.41);
        assert_ne!(d0, d1, "adjacent dots must be phase-shifted");

        let lbl = compute_thinking_label_opacity(0.0, fluid);
        assert!((lbl - 0.98).abs() < 1e-4);

        // Handoff fades 0.28 -> 1.0 over 200ms.
        assert!((compute_stream_handoff_opacity(0.0, fluid) - 0.28).abs() < 1e-4);
        let mid = compute_stream_handoff_opacity(100.0, fluid);
        assert!(mid > 0.5 && mid < 1.0);
        assert_eq!(compute_stream_handoff_opacity(200.0, fluid), 1.0);

        // Handoff state prunes cleanly and stops requesting frames after 200ms.
        let mut state = FluidComposerState::new();
        let t0 = Instant::now();
        state.note_first_streamed_text("s1", "turn-1", t0, fluid);
        assert!(state.any_animating(t0, fluid));
        assert!(state.handoff_opacity_for("s1", "turn-1", true, t0, fluid) < 0.35);
        assert_eq!(state.handoff_opacity_for("s1", "other", true, t0, fluid), 1.0);
        let t_done = t0 + Duration::from_millis(200);
        state.prune_handoff(t_done, fluid);
        assert!(!state.any_animating(t_done, fluid));
        assert_eq!(state.handoff_opacity_for("s1", "turn-1", true, t_done, fluid), 1.0);

        // Non-Fluid and reduced motion return static values.
        for spec in [
            MotionSpec::new(AnimationFeel::Instant, false),
            fluid_reduced_spec(),
        ] {
            assert_eq!(
                compute_thinking_dot_frame(0.25, 0, spec),
                ThinkingDotFrame {
                    opacity: 0.65,
                    offset_y_px: 0.0
                }
            );
            assert_eq!(compute_thinking_label_opacity(0.5, spec), 1.0);
            assert_eq!(compute_stream_handoff_opacity(0.0, spec), 1.0);
        }
    }

    #[test]
    fn word_fade_schedule_and_live_cursor_fluid_only() {
        let fluid = fluid_spec();
        assert_eq!(
            compute_stream_fade_schedule(true, fluid),
            Some(StreamFadeSchedule {
                fade_ms: STREAM_CHUNK_FADE_FLUID_MS,
                stagger_ms: STREAM_WORD_STAGGER_FLUID_MS,
                use_fluid_bezier: true,
            })
        );
        assert_eq!(compute_stream_fade_schedule(false, fluid), None);

        let cur0 = compute_stream_cursor_opacity(0.0, true, fluid);
        let cur_half = compute_stream_cursor_opacity(0.5, true, fluid);
        assert!((cur0 - 0.92).abs() < 1e-4);
        assert!((cur_half - 0.28).abs() < 1e-4);
        assert_eq!(compute_stream_cursor_opacity(0.0, false, fluid), 0.0);

        for spec in [
            MotionSpec::new(AnimationFeel::Instant, false),
            fluid_reduced_spec(),
        ] {
            assert_eq!(compute_stream_fade_schedule(true, spec), None);
            assert_eq!(compute_stream_cursor_opacity(0.0, true, spec), 0.0);
        }
    }

    #[test]
    fn composer_height_grows_smoothly_in_fluid_and_snaps_in_instant_or_reduced() {
        let t0 = Instant::now();
        let h1 = compute_composer_input_target_height_px(1, Some(20.0));
        let h3 = compute_composer_input_target_height_px(3, Some(20.0));
        let h5 = compute_composer_input_target_height_px(5, Some(20.0));
        let h8 = compute_composer_input_target_height_px(8, Some(20.0));
        assert_eq!(h1, 48.0);
        assert_eq!(h3, 88.0);
        assert_eq!(h5, 128.0);
        assert_eq!(h8, h5);

        let spec = MotionSpec::new(AnimationFeel::Fluid, false);
        let mut state = FluidComposerState::new();
        state.sync_height(1, Some(20.0), t0, spec);
        assert_eq!(state.last_height_px(), h1);
        assert!(!state.any_animating(t0, spec));

        assert!(state.sync_height(3, Some(20.0), t0, spec));
        assert!(state.any_animating(t0, spec));
        assert_eq!(state.target_height_px(), h3);

        let t_mid = t0 + Duration::from_millis(80);
        state.sync_height(3, Some(20.0), t_mid, spec);
        assert!(state.last_height_px() > h1 && state.last_height_px() < h3);
        assert_eq!(state.last_height_px().fract(), 0.0);

        let t_done = t0 + Duration::from_millis(220);
        state.sync_height(3, Some(20.0), t_done, spec);
        assert_eq!(state.last_height_px(), h3);
        assert!(!state.any_animating(t_done, spec));

        for spec in [
            MotionSpec::new(AnimationFeel::Instant, false),
            fluid_reduced_spec(),
        ] {
            let mut state = FluidComposerState::new();
            state.sync_height(1, Some(20.0), t0, spec);
            assert!(state.sync_height(3, Some(20.0), t0, spec));
            assert_eq!(state.last_height_px(), h3);
            assert!(!state.any_animating(t0, spec));
        }
    }
}
