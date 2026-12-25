//! Fluid-only feedback motion helpers ported from Motion Lab
//! (`examples/playground/motion_lab_feedback.rs` and `examples/playground/motion_lab_panels.rs`).
//!
//! Includes:
//! - [`FluidToastStack`] & [`FluidNoticeState`]: 180ms enter, 140ms exit, 175ms slot reflow.
//! - [`FluidStartupSchedule`]: exact non-overlapping startup skeleton -> clean fade -> workspace
//!   reveal schedule (`120 / 440 / 620 / 640 / 920` ms).
//! - [`FluidPanelLoadState`]: real-flag-driven panel loading shimmer -> 180ms content reveal
//!   (never delays readiness; zero idle frames when settled).
//!
//! Policy:
//! - Active only for `Fluid`. `Instant` snaps immediately
//!   with zero animation frames.
//! - Under `AnimationFeel::Fluid` + system reduced motion, spatial travel and ambient shimmer
//!   are disabled while keeping gentle opacity-only transitions where applicable.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::Rgba;

#[cfg(test)]
use crate::config::{AnimationFeel, AppearanceSettings};
use crate::ui::fluid_controls::lerp_rgba;
use crate::ui::motion::{MotionSpec, fluid_overlay_ease};
use crate::ui::palette::OledPalette;

// --- Motion Lab toast / notice constants ---

pub const TOAST_ENTER_FLUID_MS: u64 = 180;
pub const TOAST_EXIT_FLUID_MS: u64 = 140;
pub const TOAST_REFLOW_FLUID_MS: u64 = 175;
pub const TOAST_ENTER_SLIDE_PX: f32 = 10.0;
pub const TOAST_EXIT_SLIDE_X_PX: f32 = 12.0;
pub const NOTICE_SLIDE_PX: f32 = 6.0;

// --- Motion Lab startup reveal schedule constants ---

pub const STARTUP_SKELETON_ENTER_MS: f32 = 120.0;
pub const STARTUP_LOADING_END_MS: f32 = 440.0;
pub const STARTUP_SKELETON_FADE_END_MS: f32 = 620.0;
pub const STARTUP_REVEAL_START_MS: f32 = 640.0;
pub const STARTUP_REVEAL_FLUID_MS: f32 = 920.0;

// --- Motion Lab panel loading / reveal constants ---

/// One slow breath. Much faster reads as flashing (more than three flashes a second is unsafe).
pub const PANEL_LOAD_SHIMMER_CYCLE_MS: f32 = 1_800.0;
pub const PANEL_CONTENT_REVEAL_FLUID_MS: u64 = 180;
pub const PANEL_REVEAL_SLIDE_Y_PX: f32 = 6.0;
pub const INSPECTOR_CARD_SETTLE_SLOTS: usize = 4;
pub const INSPECTOR_CARD_SETTLE_STAGGER: f32 = 0.12;
pub const INSPECTOR_PREVIEW_SYNC_FLUID_MS: u64 = 210;
pub const SETTINGS_TOGGLE_FLUID_MS: u64 = 150;

#[derive(Debug, Clone, Copy)]
struct ScalarTrack {
    start: Option<Instant>,
    from: f32,
    target: f32,
    duration: Duration,
}

impl Default for ScalarTrack {
    fn default() -> Self {
        Self::settled(0.0)
    }
}

impl ScalarTrack {
    const fn settled(value: f32) -> Self {
        Self {
            start: None,
            from: value,
            target: value,
            duration: Duration::ZERO,
        }
    }

    fn snap_to(&mut self, value: f32) {
        self.start = None;
        self.from = value;
        self.target = value;
        self.duration = Duration::ZERO;
    }

    fn restart(&mut self, from: f32, target: f32, now: Instant, duration: Duration) {
        if duration.is_zero() || (target - from).abs() < 1e-4 {
            self.snap_to(target);
            return;
        }
        self.from = from;
        self.target = target;
        self.duration = duration;
        self.start = Some(now);
    }

    fn set(&mut self, target: f32, now: Instant, duration: Duration) {
        let current = self.sample(now);
        self.restart(current, target, now, duration);
    }

    fn sample(&self, now: Instant) -> f32 {
        let Some(start) = self.start else {
            return self.target;
        };
        if self.duration.is_zero() {
            return self.target;
        }
        let raw_t = (now.saturating_duration_since(start).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0.0, 1.0);
        if raw_t >= 1.0 {
            return self.target;
        }
        self.from + (self.target - self.from) * fluid_overlay_ease(raw_t)
    }

    fn is_animating(&self, now: Instant) -> bool {
        if self.duration.is_zero() {
            return false;
        }
        self.start
            .is_some_and(|s| now.saturating_duration_since(s) < self.duration)
    }
}

// ============================================================================
// 1. Stacked Toasts & Single Transient Notice
// ============================================================================

#[allow(dead_code)]
#[derive(Debug, Clone)]
struct FluidToastItem<T> {
    id: u64,
    payload: T,
    dismissing: bool,
    opacity_track: ScalarTrack,
    y_from_px: f32,
    y_target_px: f32,
    y_track: ScalarTrack,
}

#[allow(dead_code)]
impl<T> FluidToastItem<T> {
    fn sample_y(&self, now: Instant, motion: MotionSpec) -> f32 {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return self.y_target_px;
        }
        let t = self.y_track.sample(now);
        self.y_from_px + (self.y_target_px - self.y_from_px) * t
    }

    fn sample_opacity(&self, now: Instant, motion: MotionSpec) -> f32 {
        if !motion.is_fluid_family() {
            return if self.dismissing { 0.0 } else { 1.0 };
        }
        self.opacity_track.sample(now).clamp(0.0, 1.0)
    }

    fn animate_y_to(&mut self, target_y: f32, now: Instant, motion: MotionSpec) {
        let current = self.sample_y(now, motion);
        if !motion.is_fluid_family()
            || motion.is_reduced()
            || (target_y - current).abs() < 0.1
        {
            self.y_from_px = target_y;
            self.y_target_px = target_y;
            self.y_track.snap_to(1.0);
            return;
        }
        self.y_from_px = current;
        self.y_target_px = target_y;
        self.y_track
            .restart(0.0, 1.0, now, Duration::from_millis(TOAST_REFLOW_FLUID_MS));
    }

    fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() {
            return false;
        }
        let y_moving = !motion.is_reduced() && self.y_track.is_animating(now);
        self.opacity_track.is_animating(now) || y_moving
    }

    fn is_settled_dismissed(&self, now: Instant, motion: MotionSpec) -> bool {
        if !self.dismissing {
            return false;
        }
        if !motion.is_fluid_family() {
            return true;
        }
        !self.opacity_track.is_animating(now) && self.opacity_track.sample(now) <= 0.001
    }
}

/// Per-frame visual state for a single item in [`FluidToastStack`].
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidToastVisuals<T> {
    pub id: u64,
    pub payload: T,
    pub opacity: f32,
    pub y_px: f32,
    pub enter_dy_px: f32,
    pub exit_dx_px: f32,
    pub dismissing: bool,
    pub animating: bool,
}

/// Pure Fluid toast stack with 180ms entrance, 140ms exit, and 175ms slot reflow.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct FluidToastStack<T> {
    items: Vec<FluidToastItem<T>>,
    next_id: u64,
    slot_step_px: f32,
    max_visible: usize,
}

#[allow(dead_code)]
impl<T> FluidToastStack<T> {
    pub fn new(slot_step_px: f32, max_visible: usize) -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            slot_step_px: slot_step_px.max(1.0),
            max_visible: max_visible.max(1),
        }
    }

    pub fn push(&mut self, payload: T, now: Instant, motion: MotionSpec) -> u64 {
        self.prune_settled(now, motion);
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);

        let enter_dur = toast_enter_duration(motion);
        let mut opacity_track = ScalarTrack::settled(if enter_dur.is_zero() { 1.0 } else { 0.0 });
        if !enter_dur.is_zero() {
            opacity_track.restart(0.0, 1.0, now, enter_dur);
        }

        self.items.push(FluidToastItem {
            id,
            payload,
            dismissing: false,
            opacity_track,
            y_from_px: 0.0,
            y_target_px: 0.0,
            y_track: ScalarTrack::settled(1.0),
        });

        let active_ids: Vec<u64> = self
            .items
            .iter()
            .filter(|t| !t.dismissing)
            .map(|t| t.id)
            .collect();
        if active_ids.len() > self.max_visible {
            let overflow = active_ids.len() - self.max_visible;
            for excess_id in &active_ids[..overflow] {
                self.mark_dismissing(*excess_id, now, motion);
            }
        }
        self.recompute_slots(now, motion);
        id
    }

    pub fn dismiss(&mut self, id: u64, now: Instant, motion: MotionSpec) -> bool {
        if !self.mark_dismissing(id, now, motion) {
            return false;
        }
        self.recompute_slots(now, motion);
        true
    }

    pub fn prune_settled(&mut self, now: Instant, motion: MotionSpec) -> bool {
        let before = self.items.len();
        self.items.retain(|t| !t.is_settled_dismissed(now, motion));
        self.items.len() != before
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() {
            return false;
        }
        self.items.iter().any(|t| t.is_animating(now, motion))
    }

    pub fn active_count(&self) -> usize {
        self.items.iter().filter(|t| !t.dismissing).count()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn visuals(&self, now: Instant, motion: MotionSpec) -> Vec<FluidToastVisuals<&T>> {
        let allow_travel = motion.is_fluid_family() && !motion.is_reduced();
        self.items
            .iter()
            .filter_map(|item| {
                let opacity = item.sample_opacity(now, motion);
                if item.dismissing && opacity <= 0.002 {
                    return None;
                }
                let y_px = item.sample_y(now, motion);
                let enter_dy_px = if allow_travel && !item.dismissing {
                    TOAST_ENTER_SLIDE_PX * (1.0 - opacity)
                } else {
                    0.0
                };
                let exit_dx_px = if allow_travel && item.dismissing {
                    TOAST_EXIT_SLIDE_X_PX * (1.0 - opacity)
                } else {
                    0.0
                };
                Some(FluidToastVisuals {
                    id: item.id,
                    payload: &item.payload,
                    opacity,
                    y_px,
                    enter_dy_px,
                    exit_dx_px,
                    dismissing: item.dismissing,
                    animating: item.is_animating(now, motion),
                })
            })
            .collect()
    }

    fn mark_dismissing(&mut self, id: u64, now: Instant, motion: MotionSpec) -> bool {
        let Some(pos) = self.items.iter().position(|t| t.id == id && !t.dismissing) else {
            return false;
        };
        let exit_dur = toast_exit_duration(motion);
        if exit_dur.is_zero() {
            self.items.remove(pos);
        } else {
            let item = &mut self.items[pos];
            item.dismissing = true;
            item.opacity_track.set(0.0, now, exit_dur);
        }
        true
    }

    fn recompute_slots(&mut self, now: Instant, motion: MotionSpec) {
        let mut slot = 0usize;
        for item in self.items.iter_mut().rev() {
            if item.dismissing {
                continue;
            }
            let target_y = slot as f32 * self.slot_step_px;
            item.animate_y_to(target_y, now, motion);
            slot += 1;
        }
    }
}

fn toast_enter_duration(motion: MotionSpec) -> Duration {
    if !motion.is_fluid_family() {
        return Duration::ZERO;
    }
    if motion.is_reduced() {
        motion.popover_duration()
    } else {
        Duration::from_millis(TOAST_ENTER_FLUID_MS)
    }
}

fn toast_exit_duration(motion: MotionSpec) -> Duration {
    if !motion.is_fluid_family() {
        return Duration::ZERO;
    }
    if motion.is_reduced() {
        motion.popover_duration()
    } else {
        Duration::from_millis(TOAST_EXIT_FLUID_MS)
    }
}

/// Per-frame visual state for production's single top-bar transient notice (`status_notice`).
#[derive(Debug, Clone, PartialEq)]
pub struct FluidNoticeVisuals {
    pub visible: bool,
    pub animating: bool,
    pub text: Option<String>,
    pub opacity: f32,
    pub slide_y_px: f32,
}

impl Default for FluidNoticeVisuals {
    fn default() -> Self {
        Self {
            visible: false,
            animating: false,
            text: None,
            opacity: 0.0,
            slide_y_px: 0.0,
        }
    }
}

/// Pure Fluid enter/exit tracker for production's single `status_notice: Option<String>`.
///
/// Retains the last notice text through the 140ms exit fade so the notice smoothly fades out
/// instead of snapping away, then releases it and stops requesting frames.
#[derive(Debug, Clone, Default)]
pub struct FluidNoticeState {
    logical_text: Option<String>,
    retained_text: Option<String>,
    opacity_track: ScalarTrack,
    last_visuals: FluidNoticeVisuals,
}

impl FluidNoticeState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sync(
        &mut self,
        current: Option<&str>,
        now: Instant,
        motion: MotionSpec,
    ) -> FluidNoticeVisuals {
        if !motion.is_fluid_family() {
            self.logical_text = current.map(str::to_string);
            self.retained_text = self.logical_text.clone();
            let visible = self.logical_text.is_some();
            self.opacity_track.snap_to(if visible { 1.0 } else { 0.0 });
            let vis = FluidNoticeVisuals {
                visible,
                animating: false,
                text: self.logical_text.clone(),
                opacity: if visible { 1.0 } else { 0.0 },
                slide_y_px: 0.0,
            };
            self.last_visuals = vis.clone();
            return vis;
        }

        if current != self.logical_text.as_deref() {
            match current {
                Some(new_text) => {
                    let was_visible = self.logical_text.is_some();
                    self.logical_text = Some(new_text.to_string());
                    self.retained_text = Some(new_text.to_string());
                    let enter_dur = toast_enter_duration(motion);
                    if was_visible {
                        // Text replaced while visible: gentle subtle pulse-in without dropping to 0.
                        self.opacity_track.restart(0.35, 1.0, now, enter_dur);
                    } else {
                        self.opacity_track.set(1.0, now, enter_dur);
                    }
                }
                None => {
                    self.logical_text = None;
                    let exit_dur = toast_exit_duration(motion);
                    let cur = self.opacity_track.sample(now);
                    if exit_dur.is_zero() || cur <= 1e-4 {
                        self.opacity_track.snap_to(0.0);
                        self.retained_text = None;
                    } else {
                        self.opacity_track.set(0.0, now, exit_dur);
                    }
                }
            }
        }

        let opacity = self.opacity_track.sample(now).clamp(0.0, 1.0);
        let animating = self.opacity_track.is_animating(now);
        if !animating && self.opacity_track.start.is_some() {
            self.opacity_track.snap_to(self.opacity_track.target);
        }

        let visible = self.logical_text.is_some() || (animating && opacity > 0.002);
        if !visible && self.logical_text.is_none() {
            self.retained_text = None;
        }

        let slide_y_px = if motion.is_reduced() {
            0.0
        } else {
            NOTICE_SLIDE_PX * (1.0 - opacity)
        };

        let vis = FluidNoticeVisuals {
            visible,
            animating,
            text: if visible {
                self.logical_text.clone().or_else(|| self.retained_text.clone())
            } else {
                None
            },
            opacity,
            slide_y_px,
        };
        self.last_visuals = vis.clone();
        vis
    }

    pub fn last_visuals(&self) -> &FluidNoticeVisuals {
        &self.last_visuals
    }
}

// ============================================================================
// 2. Startup Reveal Phase Schedule (zero overlap between skeleton and workspace)
// ============================================================================

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupRevealPhase {
    Loading,
    SkeletonFadeOut,
    WorkspaceReveal,
    Settled,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartupRevealVisuals {
    pub visible: bool,
    pub phase: StartupRevealPhase,
    pub progress: f32,
    /// Opaque themed surface opacity (`1.0` during Loading and SkeletonFadeOut; fades `1.0 -> 0.0`
    /// strictly during WorkspaceReveal).
    pub surface_opacity: f32,
    /// Skeleton opacity (strictly `0.0` throughout WorkspaceReveal and Settled).
    pub skeleton_opacity: f32,
    pub card_slide_y_px: f32,
    pub shimmer_phase: f32,
}

#[allow(dead_code)]
impl StartupRevealVisuals {
    pub const fn settled() -> Self {
        Self {
            visible: false,
            phase: StartupRevealPhase::Settled,
            progress: 1.0,
            surface_opacity: 0.0,
            skeleton_opacity: 0.0,
            card_slide_y_px: 0.0,
            shimmer_phase: 0.0,
        }
    }

    pub fn show_skeleton(self) -> bool {
        self.skeleton_opacity > 0.002
    }
}

/// Pure Fluid startup reveal schedule ported verbatim from Motion Lab.
///
/// Guarantees:
/// - Skeleton fades in (`0..120ms`), holds (`120..440ms`), and fades out COMPLETELY (`440..620ms`)
///   while the opaque loading surface stays at `1.0`.
/// - Clean gap (`620..640ms`) with `skeleton_opacity == 0.0` and `surface_opacity == 1.0`.
/// - Workspace reveals (`640..920ms`) with `skeleton_opacity == 0.0` so placeholders NEVER overlap
///   live workspace content, then settles cleanly at `920ms` with no lingering dimmer.
/// - Non-Fluid feels and system reduced motion settle immediately with zero frames.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FluidStartupSchedule {
    started_at: Option<Instant>,
}

#[allow(dead_code)]
impl FluidStartupSchedule {
    pub fn start(&mut self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() {
            self.started_at = None;
            return false;
        }
        self.started_at = Some(now);
        true
    }

    pub fn snap_to_done(&mut self) {
        self.started_at = None;
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return false;
        }
        self.started_at.is_some_and(|start| {
            now.saturating_duration_since(start).as_secs_f32() * 1000.0 < STARTUP_REVEAL_FLUID_MS
        })
    }

    pub fn visuals(&self, now: Instant, motion: MotionSpec) -> StartupRevealVisuals {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return StartupRevealVisuals::settled();
        }
        let Some(start) = self.started_at else {
            return StartupRevealVisuals::settled();
        };
        let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
        if elapsed_ms >= STARTUP_REVEAL_FLUID_MS {
            return StartupRevealVisuals::settled();
        }
        let progress = (elapsed_ms / STARTUP_REVEAL_FLUID_MS).clamp(0.0, 1.0);
        let shimmer_phase =
            0.5 + 0.5 * ((elapsed_ms / STARTUP_LOADING_END_MS) * std::f32::consts::TAU * 1.1).sin();

        if elapsed_ms < STARTUP_LOADING_END_MS {
            let enter =
                fluid_overlay_ease((elapsed_ms / STARTUP_SKELETON_ENTER_MS).clamp(0.0, 1.0));
            return StartupRevealVisuals {
                visible: true,
                phase: StartupRevealPhase::Loading,
                progress,
                surface_opacity: 1.0,
                skeleton_opacity: enter,
                card_slide_y_px: 6.0 * (1.0 - enter),
                shimmer_phase,
            };
        }

        if elapsed_ms < STARTUP_REVEAL_START_MS {
            let fade_span = (STARTUP_SKELETON_FADE_END_MS - STARTUP_LOADING_END_MS).max(1.0);
            let fade_t = ((elapsed_ms - STARTUP_LOADING_END_MS) / fade_span).clamp(0.0, 1.0);
            let eased_fade = fluid_overlay_ease(fade_t);
            let skeleton_opacity = if elapsed_ms >= STARTUP_SKELETON_FADE_END_MS {
                0.0
            } else {
                (1.0 - eased_fade).clamp(0.0, 1.0)
            };
            return StartupRevealVisuals {
                visible: true,
                phase: StartupRevealPhase::SkeletonFadeOut,
                progress,
                surface_opacity: 1.0,
                skeleton_opacity,
                card_slide_y_px: -4.0 * eased_fade,
                shimmer_phase,
            };
        }

        let reveal_span = (STARTUP_REVEAL_FLUID_MS - STARTUP_REVEAL_START_MS).max(1.0);
        let reveal_t = ((elapsed_ms - STARTUP_REVEAL_START_MS) / reveal_span).clamp(0.0, 1.0);
        let surface_opacity = (1.0 - fluid_overlay_ease(reveal_t)).clamp(0.0, 1.0);
        StartupRevealVisuals {
            visible: surface_opacity > 0.002,
            phase: StartupRevealPhase::WorkspaceReveal,
            progress,
            surface_opacity,
            skeleton_opacity: 0.0,
            card_slide_y_px: 0.0,
            shimmer_phase: 0.0,
        }
    }
}

// ============================================================================
// 3. Real-Flag-Driven Panel Loading & Content Reveal Feedback
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelLoadPhase {
    Loading,
    Revealing,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelLoadVisuals {
    pub phase: PanelLoadPhase,
    pub animating: bool,
    pub shimmer_t: f32,
    pub content_opacity: f32,
    pub content_offset_y_px: f32,
}

impl PanelLoadVisuals {
    pub const fn ready() -> Self {
        Self {
            phase: PanelLoadPhase::Ready,
            animating: false,
            shimmer_t: 0.0,
            content_opacity: 1.0,
            content_offset_y_px: 0.0,
        }
    }

    /// Opacity of a busy indicator: a smooth breath from 1.0 down to `lo` and back while loading.
    pub fn breath(&self, lo: f32) -> f32 {
        if self.phase != PanelLoadPhase::Loading || !self.animating {
            return 1.0;
        }
        lo + (1.0 - lo) * (0.5 + 0.5 * (self.shimmer_t * std::f32::consts::TAU).cos())
    }
}

impl Default for PanelLoadVisuals {
    fn default() -> Self {
        Self::ready()
    }
}

/// Tracks a real production loading flag (`workspace_index_in_flight`, `live_view_busy`,
/// `provider_catalog_refreshing`, etc.) and produces Fluid shimmer while loading followed by
/// an immediate 180ms content reveal when loading completes.
#[derive(Debug, Clone, Default)]
pub struct FluidPanelLoadState {
    was_loading: bool,
    load_started_at: Option<Instant>,
    reveal_started_at: Option<Instant>,
    last_visuals: PanelLoadVisuals,
}

impl FluidPanelLoadState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sync(&mut self, is_loading: bool, now: Instant, motion: MotionSpec) -> PanelLoadVisuals {
        if !motion.is_fluid_family() {
            self.was_loading = is_loading;
            self.load_started_at = None;
            self.reveal_started_at = None;
            let vis = PanelLoadVisuals::ready();
            self.last_visuals = vis;
            return vis;
        }

        if is_loading && !self.was_loading {
            self.load_started_at = Some(now);
            self.reveal_started_at = None;
        } else if !is_loading && self.was_loading {
            self.load_started_at = None;
            self.reveal_started_at = Some(now);
        }
        self.was_loading = is_loading;

        let vis = if is_loading {
            if motion.allow_ambient_pulse() {
                let start = self.load_started_at.unwrap_or(now);
                let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
                let shimmer_t = (elapsed_ms / PANEL_LOAD_SHIMMER_CYCLE_MS) % 1.0;
                PanelLoadVisuals {
                    phase: PanelLoadPhase::Loading,
                    animating: true,
                    shimmer_t,
                    content_opacity: 0.0,
                    content_offset_y_px: PANEL_REVEAL_SLIDE_Y_PX,
                }
            } else {
                // Reduced motion: static loading state, zero ambient pulse frames.
                PanelLoadVisuals {
                    phase: PanelLoadPhase::Loading,
                    animating: false,
                    shimmer_t: 0.0,
                    content_opacity: 0.0,
                    content_offset_y_px: 0.0,
                }
            }
        } else if let Some(reveal_start) = self.reveal_started_at {
            let reveal_dur = if motion.is_reduced() {
                motion.popover_duration()
            } else {
                Duration::from_millis(PANEL_CONTENT_REVEAL_FLUID_MS)
            };
            if reveal_dur.is_zero() {
                self.reveal_started_at = None;
                PanelLoadVisuals::ready()
            } else {
                let raw_t = (now.saturating_duration_since(reveal_start).as_secs_f32()
                    / reveal_dur.as_secs_f32())
                .clamp(0.0, 1.0);
                if raw_t >= 1.0 {
                    self.reveal_started_at = None;
                    PanelLoadVisuals::ready()
                } else {
                    let eased = fluid_overlay_ease(raw_t);
                    let offset_y = if motion.is_reduced() {
                        0.0
                    } else {
                        PANEL_REVEAL_SLIDE_Y_PX * (1.0 - eased)
                    };
                    PanelLoadVisuals {
                        phase: PanelLoadPhase::Revealing,
                        animating: true,
                        shimmer_t: 1.0,
                        content_opacity: eased,
                        content_offset_y_px: offset_y,
                    }
                }
            }
        } else {
            PanelLoadVisuals::ready()
        };

        self.last_visuals = vis;
        vis
    }

    pub fn last_visuals(&self) -> PanelLoadVisuals {
        self.last_visuals
    }
}

/// Computes the shimmer bar color for a loading skeleton band (exact Motion Lab formula).
pub fn skeleton_bar_color(p: &OledPalette, shimmer_t: f32, band_idx: usize) -> Rgba {
    let phase =
        (shimmer_t * std::f32::consts::TAU - band_idx as f32 * 0.45).sin() * 0.5 + 0.5;
    let t = (0.25 + 0.55 * phase).clamp(0.0, 1.0);
    Rgba {
        r: p.bg_2.r + (p.hover.r - p.bg_2.r) * t,
        g: p.bg_2.g + (p.hover.g - p.bg_2.g) * t,
        b: p.bg_2.b + (p.hover.b - p.bg_2.b) * t,
        a: p.bg_2.a + (p.hover.a - p.bg_2.a) * t,
    }
}

// ============================================================================
// 4. Inspector Card Settle on Open (in-place contrast + depth settle) &
//    File Preview Header Selection Tint (restrained 210ms accent sync)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectorCardSettleVisuals {
    /// Coordinated card settle progress (`0.0` at reveal start -> `1.0` settled).
    pub progress: f32,
    /// Card surface background settling in place from lifted contrast to `p.bg_0`
    /// (preserving custom `panel_bg` when the caller sets `p.bg_0 = p.panel_bg`).
    pub bg_color: Rgba,
    /// Card border color settling in place from subtly emphasized contrast to `p.line_strong`.
    pub border_color: Rgba,
    /// Subtle depth shadow alpha (`0.0` once settled).
    pub shadow_alpha: f32,
    /// Subtle depth shadow vertical offset in px (`0.0` once settled).
    pub shadow_offset_y_px: f32,
    /// Subtle depth shadow blur radius in px (`0.0` once settled).
    pub shadow_blur_px: f32,
}

impl InspectorCardSettleVisuals {
    pub fn settled(p: &OledPalette) -> Self {
        Self {
            progress: 1.0,
            bg_color: p.bg_0,
            border_color: p.line_strong,
            shadow_alpha: 0.0,
            shadow_offset_y_px: 0.0,
            shadow_blur_px: 0.0,
        }
    }
}

/// Short staggered in-place card contrast/depth settle triggered when the Workspace Inspector
/// transitions from closed to open under Fluid (with reduced motion off). Snaps
/// immediately for Instant and reduced motion, and stops requesting frames once settled.
#[derive(Debug, Clone, Copy, Default)]
pub struct InspectorCardSettleState {
    started_at: Option<Instant>,
    was_open: bool,
}

impl InspectorCardSettleState {
    pub const fn new(initially_open: bool) -> Self {
        Self {
            started_at: None,
            was_open: initially_open,
        }
    }

    pub fn sync(&mut self, is_open: bool, now: Instant, motion: MotionSpec) {
        let active = motion.is_fluid_family() && !motion.is_reduced();
        if !active {
            self.started_at = None;
            self.was_open = is_open;
            return;
        }
        if is_open && !self.was_open {
            self.started_at = Some(now);
        } else if !is_open {
            self.started_at = None;
        } else if let Some(start) = self.started_at {
            if now.saturating_duration_since(start)
                >= Duration::from_millis(PANEL_CONTENT_REVEAL_FLUID_MS)
            {
                self.started_at = None;
            }
        }
        self.was_open = is_open;
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return false;
        }
        self.started_at.is_some_and(|start| {
            now.saturating_duration_since(start)
                < Duration::from_millis(PANEL_CONTENT_REVEAL_FLUID_MS)
        })
    }

    pub fn sample_card(
        &self,
        p: &OledPalette,
        card_idx: usize,
        now: Instant,
        motion: MotionSpec,
    ) -> InspectorCardSettleVisuals {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return InspectorCardSettleVisuals::settled(p);
        }
        let Some(start) = self.started_at else {
            return InspectorCardSettleVisuals::settled(p);
        };
        let total_ms = PANEL_CONTENT_REVEAL_FLUID_MS as f32;
        let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
        if elapsed_ms >= total_ms {
            return InspectorCardSettleVisuals::settled(p);
        }
        let raw_t = (elapsed_ms / total_ms).clamp(0.0, 1.0);
        let slot = card_idx.min(INSPECTOR_CARD_SETTLE_SLOTS - 1) as f32;
        let stagger_start = slot * INSPECTOR_CARD_SETTLE_STAGGER;
        let span = 1.0 - (INSPECTOR_CARD_SETTLE_SLOTS - 1) as f32 * INSPECTOR_CARD_SETTLE_STAGGER;
        let local_t = ((raw_t - stagger_start) / span).clamp(0.0, 1.0);
        let progress = fluid_overlay_ease(local_t).clamp(0.0, 1.0);
        let energy = 1.0 - progress;
        if energy <= 0.005 {
            return InspectorCardSettleVisuals::settled(p);
        }
        let max_shadow_alpha = if p.is_light { 0.045 } else { 0.20 };
        InspectorCardSettleVisuals {
            progress,
            bg_color: lerp_rgba(p.bg_0, p.bg_2, energy * 0.42),
            border_color: lerp_rgba(p.line_strong, p.ink_3, energy * 0.24),
            shadow_alpha: max_shadow_alpha * energy,
            shadow_offset_y_px: 1.0 + 1.5 * energy,
            shadow_blur_px: 4.0 + 6.0 * energy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InspectorPreviewHeaderVisuals {
    pub bg_color: Rgba,
    pub border_color: Rgba,
    pub title_color: Rgba,
}

/// Computes restrained preview-header tint colors matching Motion Lab's 210ms selection sync,
/// settling cleanly back to production's resting `(p.bg_1, p.line, p.ink_1)` at `accent_t == 0.0`.
pub fn compute_inspector_preview_header_visuals(
    p: &OledPalette,
    accent_t: f32,
) -> InspectorPreviewHeaderVisuals {
    let t = accent_t.clamp(0.0, 1.0);
    InspectorPreviewHeaderVisuals {
        bg_color: lerp_rgba(p.bg_1, p.signal_soft, t * 0.55),
        border_color: lerp_rgba(p.line, p.signal, t * 0.45),
        title_color: lerp_rgba(p.ink_1, p.signal_soft_fg, t * 0.65),
    }
}

/// Tracks selected-file changes in the file tree and drives a finite 210ms preview-header tint
/// under Fluid (with reduced motion off). Snaps to 0 when the drawer closes, in Instant
/// mode, or under reduced motion, with zero idle frames once settled.
#[derive(Debug, Clone, Default)]
pub struct InspectorPreviewTintState {
    last_path: Option<String>,
    accent_track: ScalarTrack,
}

impl InspectorPreviewTintState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sync(
        &mut self,
        current_path: Option<&str>,
        drawer_open: bool,
        now: Instant,
        motion: MotionSpec,
    ) {
        let active = motion.is_fluid_family() && !motion.is_reduced();
        if !active || !drawer_open {
            self.last_path = current_path.map(str::to_string);
            self.accent_track.snap_to(0.0);
            return;
        }
        if current_path != self.last_path.as_deref() {
            self.last_path = current_path.map(str::to_string);
            if current_path.is_some() {
                self.accent_track.restart(
                    1.0,
                    0.0,
                    now,
                    Duration::from_millis(INSPECTOR_PREVIEW_SYNC_FLUID_MS),
                );
            } else {
                self.accent_track.snap_to(0.0);
            }
        } else if !self.accent_track.is_animating(now) && self.accent_track.start.is_some() {
            self.accent_track.snap_to(0.0);
        }
    }

    pub fn sample(&self, now: Instant, motion: MotionSpec) -> f32 {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return 0.0;
        }
        self.accent_track.sample(now).clamp(0.0, 1.0)
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return false;
        }
        self.accent_track.is_animating(now)
    }
}

// ============================================================================
// 5. Settings Toggle Switch Tracks (150ms Fluid thumb glide + color blend)
// ============================================================================

/// Per-toggle animated scalar tracks (`0.0` = off, `1.0` = on) for Settings switches.
/// Seeds settled on first sight so opening Settings never animates already-on toggles;
/// animates smoothly over 150ms in Fluid and snaps immediately in Instant/reduced.
#[derive(Debug, Clone, Default)]
pub struct FluidToggleTracks {
    tracks: HashMap<String, ScalarTrack>,
}

impl FluidToggleTracks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
    }

    pub fn sample_or_sync(
        &mut self,
        key: &str,
        is_on: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> f32 {
        let target = if is_on { 1.0 } else { 0.0 };
        if !motion.is_fluid_family() || motion.is_reduced() {
            if let Some(track) = self.tracks.get_mut(key) {
                track.snap_to(target);
            }
            return target;
        }
        if let Some(track) = self.tracks.get_mut(key) {
            if (track.target - target).abs() > 1e-4 {
                track.set(target, now, Duration::from_millis(SETTINGS_TOGGLE_FLUID_MS));
            }
            track.sample(now).clamp(0.0, 1.0)
        } else {
            self.tracks
                .insert(key.to_string(), ScalarTrack::settled(target));
            target
        }
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return false;
        }
        self.tracks.values().any(|t| t.is_animating(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_stack_enters_exits_and_reflows_smoothly_in_fluid() {
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut stack: FluidToastStack<&'static str> = FluidToastStack::new(66.0, 4);

        let id1 = stack.push("first", t0, fluid);
        assert!(stack.is_animating(t0, fluid));
        let v0 = stack.visuals(t0, fluid);
        assert_eq!(v0.len(), 1);
        assert_eq!(v0[0].id, id1);
        assert!(v0[0].enter_dy_px > 0.0);

        // Mid-entrance (180ms total)
        let t_mid = t0 + Duration::from_millis(60);
        let v_mid = stack.visuals(t_mid, fluid);
        assert!(v_mid[0].opacity > 0.0 && v_mid[0].opacity < 1.0);
        assert!(v_mid[0].enter_dy_px > 0.0 && v_mid[0].enter_dy_px < TOAST_ENTER_SLIDE_PX);

        // Settled open after 180ms
        let t_settled = t0 + Duration::from_millis(TOAST_ENTER_FLUID_MS);
        assert!(!stack.is_animating(t_settled, fluid));
        let v_set = stack.visuals(t_settled, fluid);
        assert_eq!(v_set[0].opacity, 1.0);
        assert_eq!(v_set[0].y_px, 0.0);

        // Push second toast -> first toast reflows to slot 1 (66px) over 175ms
        let id2 = stack.push("second", t_settled, fluid);
        let t_reflow_mid = t_settled + Duration::from_millis(50);
        let v_reflow = stack.visuals(t_reflow_mid, fluid);
        let first_mid = v_reflow.iter().find(|v| v.id == id1).unwrap();
        assert!(first_mid.y_px > 0.0 && first_mid.y_px < 66.0);

        let t_reflow_done = t_settled + Duration::from_millis(TOAST_ENTER_FLUID_MS);
        let v_reflow_done = stack.visuals(t_reflow_done, fluid);
        assert_eq!(v_reflow_done.iter().find(|v| v.id == id1).unwrap().y_px, 66.0);
        assert_eq!(v_reflow_done.iter().find(|v| v.id == id2).unwrap().y_px, 0.0);

        // Dismiss newest toast -> exits over 140ms while first toast reflows back to slot 0 over 175ms
        assert!(stack.dismiss(id2, t_reflow_done, fluid));
        let t_dismiss_mid = t_reflow_done + Duration::from_millis(50);
        let v_dis = stack.visuals(t_dismiss_mid, fluid);
        let second_dis = v_dis.iter().find(|v| v.id == id2).unwrap();
        assert!(second_dis.dismissing && second_dis.opacity > 0.0 && second_dis.opacity < 1.0);
        assert!(second_dis.exit_dx_px > 0.0);
        let first_back = v_dis.iter().find(|v| v.id == id1).unwrap();
        assert!(first_back.y_px > 0.0 && first_back.y_px < 66.0);

        // After 140ms dismissed toast is pruned; after 175ms remaining toast settles at y=0
        let t_exit_done = t_reflow_done + Duration::from_millis(TOAST_EXIT_FLUID_MS);
        assert!(stack.prune_settled(t_exit_done, fluid));
        assert_eq!(stack.len(), 1);
        let t_all_done = t_reflow_done + Duration::from_millis(TOAST_REFLOW_FLUID_MS);
        assert!(!stack.is_animating(t_all_done, fluid));
        assert_eq!(stack.visuals(t_all_done, fluid)[0].y_px, 0.0);
    }

    #[test]
    fn toast_stack_is_instant_for_non_fluid_and_zero_travel_for_reduced() {
        let t0 = Instant::now();
        for feel in [AnimationFeel::Instant] {
            let m = MotionSpec::new(feel, false);
            let mut stack: FluidToastStack<&'static str> = FluidToastStack::new(66.0, 4);
            let id1 = stack.push("a", t0, m);
            let id2 = stack.push("b", t0, m);
            assert!(!stack.is_animating(t0, m));
            let vis = stack.visuals(t0, m);
            assert_eq!(vis.len(), 2);
            assert_eq!(vis.iter().find(|v| v.id == id1).unwrap().y_px, 66.0);
            assert_eq!(vis.iter().find(|v| v.id == id2).unwrap().y_px, 0.0);
            assert!(stack.dismiss(id2, t0, m));
            assert_eq!(stack.len(), 1);
            assert_eq!(stack.visuals(t0, m)[0].y_px, 0.0);
        }

        // Fluid + reduced motion: opacity fades, zero travel, instant reflow
        let reduced = MotionSpec::new(AnimationFeel::Fluid, true);
        let mut stack: FluidToastStack<&'static str> = FluidToastStack::new(66.0, 4);
        let id1 = stack.push("a", t0, reduced);
        let vis = stack.visuals(t0 + Duration::from_millis(30), reduced);
        assert!(vis[0].opacity > 0.0 && vis[0].opacity < 1.0);
        assert_eq!(vis[0].enter_dy_px, 0.0);
        let _id2 = stack.push("b", t0 + Duration::from_millis(30), reduced);
        let vis2 = stack.visuals(t0 + Duration::from_millis(30), reduced);
        assert_eq!(vis2.iter().find(|v| v.id == id1).unwrap().y_px, 66.0);
    }

    #[test]
    fn notice_state_enters_retains_text_on_exit_and_respects_policies() {
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut notice = FluidNoticeState::new();

        let v_enter = notice.sync(Some("Copied snippet"), t0, fluid);
        assert!(v_enter.visible && v_enter.animating);
        assert_eq!(v_enter.text.as_deref(), Some("Copied snippet"));
        assert!(v_enter.slide_y_px > 0.0);

        let t_open = t0 + Duration::from_millis(TOAST_ENTER_FLUID_MS);
        let v_open = notice.sync(Some("Copied snippet"), t_open, fluid);
        assert!(v_open.visible && !v_open.animating);
        assert_eq!(v_open.opacity, 1.0);
        assert_eq!(v_open.slide_y_px, 0.0);

        // Exit keeps text visible while fading over 140ms
        let v_exit_mid = notice.sync(None, t_open, fluid);
        assert!(v_exit_mid.visible && v_exit_mid.animating);
        assert_eq!(v_exit_mid.text.as_deref(), Some("Copied snippet"));

        let t_gone = t_open + Duration::from_millis(TOAST_EXIT_FLUID_MS);
        let v_gone = notice.sync(None, t_gone, fluid);
        assert!(!v_gone.visible && !v_gone.animating);
        assert!(v_gone.text.is_none());

        // Non-Fluid is strictly instant
        let instant = MotionSpec::new(AnimationFeel::Instant, false);
        let v_instant = notice.sync(Some("Instant"), t0, instant);
        assert!(v_instant.visible && !v_instant.animating && v_instant.opacity == 1.0 && v_instant.slide_y_px == 0.0);
        let v_instant_off = notice.sync(None, t0, instant);
        assert!(!v_instant_off.visible && !v_instant_off.animating && v_instant_off.text.is_none());

        // Fluid + reduced motion: opacity-only, zero slide
        let reduced = MotionSpec::new(AnimationFeel::Fluid, true);
        let v_red = notice.sync(Some("Reduced"), t0, reduced);
        assert!(v_red.visible && v_red.animating && v_red.slide_y_px == 0.0);
    }

    #[test]
    fn startup_schedule_has_zero_overlap_between_skeleton_and_workspace_reveal() {
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut sched = FluidStartupSchedule::default();
        assert!(sched.start(t0, fluid));

        // Check every millisecond from 0..=1000: skeleton and reveal must NEVER overlap.
        for ms in 0..=1000u64 {
            let v = sched.visuals(t0 + Duration::from_millis(ms), fluid);
            assert!(
                !(v.skeleton_opacity > 0.0 && v.surface_opacity < 1.0),
                "overlap at {ms}ms: skeleton_opacity={}, surface_opacity={}, phase={:?}",
                v.skeleton_opacity,
                v.surface_opacity,
                v.phase
            );
        }

        // Verify phase boundaries
        let v_load = sched.visuals(t0 + Duration::from_millis(200), fluid);
        assert_eq!(v_load.phase, StartupRevealPhase::Loading);
        assert_eq!(v_load.surface_opacity, 1.0);
        assert!(v_load.show_skeleton());

        let v_fade = sched.visuals(t0 + Duration::from_millis(500), fluid);
        assert_eq!(v_fade.phase, StartupRevealPhase::SkeletonFadeOut);
        assert_eq!(v_fade.surface_opacity, 1.0);
        assert!(v_fade.skeleton_opacity < 1.0);

        // Clean gap at 625ms: skeleton completely gone, surface still opaque
        let v_gap = sched.visuals(t0 + Duration::from_millis(625), fluid);
        assert_eq!(v_gap.phase, StartupRevealPhase::SkeletonFadeOut);
        assert_eq!(v_gap.skeleton_opacity, 0.0);
        assert_eq!(v_gap.surface_opacity, 1.0);

        // Workspace reveal at 750ms: surface fading out, skeleton strictly 0
        let v_rev = sched.visuals(t0 + Duration::from_millis(750), fluid);
        assert_eq!(v_rev.phase, StartupRevealPhase::WorkspaceReveal);
        assert_eq!(v_rev.skeleton_opacity, 0.0);
        assert!(v_rev.surface_opacity > 0.0 && v_rev.surface_opacity < 1.0);

        // Settled at 920ms: no lingering dimmer
        let v_done = sched.visuals(t0 + Duration::from_millis(920), fluid);
        assert_eq!(v_done.phase, StartupRevealPhase::Settled);
        assert!(!v_done.visible);
        assert_eq!(v_done.surface_opacity, 0.0);
        assert_eq!(v_done.skeleton_opacity, 0.0);
        assert!(!sched.is_animating(t0 + Duration::from_millis(920), fluid));

        // Non-Fluid & reduced motion settle immediately
        for motion in [
            MotionSpec::new(AnimationFeel::Instant, false),
            MotionSpec::new(AnimationFeel::Fluid, true),
        ] {
            let mut s = FluidStartupSchedule::default();
            assert!(!s.start(t0, motion));
            assert_eq!(s.visuals(t0, motion), StartupRevealVisuals::settled());
            assert!(!s.is_animating(t0, motion));
        }
    }

    #[test]
    fn busy_indicators_breathe_instead_of_flashing() {
        let at = |ms: f32| PanelLoadVisuals {
            phase: PanelLoadPhase::Loading,
            animating: true,
            shimmer_t: (ms / PANEL_LOAD_SHIMMER_CYCLE_MS) % 1.0,
            ..PanelLoadVisuals::ready()
        };
        assert_eq!(at(0.0).breath(0.6), 1.0);
        assert_eq!(PanelLoadVisuals::ready().breath(0.6), 1.0);
        // Counts the dimmest points in three seconds, and the largest change between 60 Hz frames.
        let o: Vec<f32> = (0..180).map(|f| at(f as f32 * 1000.0 / 60.0).breath(0.6)).collect();
        let dips = o.windows(3).filter(|w| w[1] < w[0] && w[1] <= w[2]).count();
        assert!(dips <= 3, "{dips} dips");
        assert!(o.windows(2).all(|w| (w[1] - w[0]).abs() < 0.02 && w[0] >= 0.6 - 1e-5));
    }

    #[test]
    fn panel_load_state_tracks_real_flag_and_reveals_without_delay() {
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut load = FluidPanelLoadState::new();

        // Idle -> Ready with zero frames
        let v_idle = load.sync(false, t0, fluid);
        assert_eq!(v_idle, PanelLoadVisuals::ready());

        // Real loading flag true -> shimmering Loading
        let v_load = load.sync(true, t0, fluid);
        assert_eq!(v_load.phase, PanelLoadPhase::Loading);
        assert!(v_load.animating);

        // Flag flips false -> immediately enters 180ms Revealing (never delays readiness)
        let t_done = t0 + Duration::from_millis(90);
        let v_rev0 = load.sync(false, t_done, fluid);
        assert_eq!(v_rev0.phase, PanelLoadPhase::Revealing);
        assert!(v_rev0.animating);

        let v_rev_mid = load.sync(false, t_done + Duration::from_millis(60), fluid);
        assert_eq!(v_rev_mid.phase, PanelLoadPhase::Revealing);
        assert!(v_rev_mid.content_opacity > 0.0 && v_rev_mid.content_opacity < 1.0);
        assert!(v_rev_mid.content_offset_y_px > 0.0 && v_rev_mid.content_offset_y_px < PANEL_REVEAL_SLIDE_Y_PX);

        let v_ready = load.sync(false, t_done + Duration::from_millis(PANEL_CONTENT_REVEAL_FLUID_MS), fluid);
        assert_eq!(v_ready, PanelLoadVisuals::ready());

        // Non-Fluid is always Ready
        for feel in [AnimationFeel::Instant] {
            let m = MotionSpec::new(feel, false);
            let mut s = FluidPanelLoadState::new();
            assert_eq!(s.sync(true, t0, m), PanelLoadVisuals::ready());
            assert_eq!(s.sync(false, t0 + Duration::from_millis(50), m), PanelLoadVisuals::ready());
        }

        // Fluid + reduced: static Loading (no ambient pulse), opacity-only reveal with 0 offset
        let reduced = MotionSpec::new(AnimationFeel::Fluid, true);
        let mut s = FluidPanelLoadState::new();
        let vr_load = s.sync(true, t0, reduced);
        assert_eq!(vr_load.phase, PanelLoadPhase::Loading);
        assert!(!vr_load.animating);
        let vr_rev = s.sync(false, t0 + Duration::from_millis(40), reduced);
        assert_eq!(vr_rev.phase, PanelLoadPhase::Revealing);
        assert_eq!(vr_rev.content_offset_y_px, 0.0);
    }

    #[test]
    fn inspector_card_settle_staggers_in_fluid_and_snaps_in_instant_or_reduced() {
        let t0 = Instant::now();
        let mut custom_app = AppearanceSettings::default();
        custom_app.panel_bg_hex = Some("#101820".into());
        let mut p = OledPalette::from_appearance(&custom_app);
        p.bg_0 = p.panel_bg;

        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let mut settle = InspectorCardSettleState::new(true);
        // Already open at startup -> no spurious settle, preserves custom panel_bg.
        settle.sync(true, t0, motion);
        assert!(!settle.is_animating(t0, motion));
        let s0 = settle.sample_card(&p, 0, t0, motion);
        assert_eq!(s0, InspectorCardSettleVisuals::settled(&p));
        assert_eq!(s0.bg_color, p.panel_bg);
        assert_eq!(s0.border_color, p.line_strong);
        assert_eq!(s0.shadow_alpha, 0.0);

        // Close then reopen -> staggered in-place contrast/depth settle.
        settle.sync(false, t0, motion);
        settle.sync(true, t0, motion);
        assert!(settle.is_animating(t0, motion));

        let t_mid = t0 + Duration::from_millis(55);
        let c0 = settle.sample_card(&p, 0, t_mid, motion);
        let c1 = settle.sample_card(&p, 1, t_mid, motion);
        let c2 = settle.sample_card(&p, 2, t_mid, motion);
        assert!(c0.progress > c1.progress && c1.progress > c2.progress);
        assert!(c0.shadow_alpha < c1.shadow_alpha && c1.shadow_alpha < c2.shadow_alpha);
        assert!(c2.shadow_alpha > 0.0 && c2.shadow_blur_px > 4.0);
        assert_ne!(c2.bg_color, p.panel_bg);
        assert_ne!(c2.border_color, p.line_strong);

        let t_done = t0 + Duration::from_millis(PANEL_CONTENT_REVEAL_FLUID_MS);
        settle.sync(true, t_done, motion);
        assert!(!settle.is_animating(t_done, motion));
        let settled = settle.sample_card(&p, 2, t_done, motion);
        assert_eq!(settled, InspectorCardSettleVisuals::settled(&p));
        assert_eq!(settled.bg_color, p.panel_bg);

        for motion in [
            MotionSpec::new(AnimationFeel::Instant, false),
            MotionSpec::new(AnimationFeel::Fluid, true),
        ] {
            let mut settle = InspectorCardSettleState::new(false);
            settle.sync(true, t0, motion);
            assert!(!settle.is_animating(t0, motion));
            let s = settle.sample_card(&p, 0, t0, motion);
            assert_eq!(s, InspectorCardSettleVisuals::settled(&p));
            assert_eq!(s.bg_color, p.panel_bg);
        }
    }

    #[test]
    fn inspector_preview_tint_pulses_on_file_change_and_settles_cleanly() {
        let t0 = Instant::now();
        let p = OledPalette::from_appearance(&AppearanceSettings::default());
        let resting = compute_inspector_preview_header_visuals(&p, 0.0);
        assert_eq!(resting.bg_color, p.bg_1);
        assert_eq!(resting.border_color, p.line);
        assert_eq!(resting.title_color, p.ink_1);

        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let mut tint = InspectorPreviewTintState::new();
        tint.sync(None, true, t0, motion);
        assert!(!tint.is_animating(t0, motion));
        assert_eq!(tint.sample(t0, motion), 0.0);

        // Selecting a file triggers a 210ms restrained tint.
        tint.sync(Some("src/main.rs"), true, t0, motion);
        assert!(tint.is_animating(t0, motion));
        let t_mid = t0 + Duration::from_millis(70);
        let mid = tint.sample(t_mid, motion);
        assert!(mid > 0.0 && mid < 1.0);
        let hdr_mid = compute_inspector_preview_header_visuals(&p, mid);
        assert_ne!(hdr_mid.bg_color, p.bg_1);
        assert_ne!(hdr_mid.border_color, p.line);

        // Settles cleanly at 210ms with zero idle loop.
        let t_done = t0 + Duration::from_millis(INSPECTOR_PREVIEW_SYNC_FLUID_MS);
        tint.sync(Some("src/main.rs"), true, t_done, motion);
        assert!(!tint.is_animating(t_done, motion));
        assert_eq!(tint.sample(t_done, motion), 0.0);

        // Switching to another file restarts; closing drawer snaps immediately.
        tint.sync(Some("src/lib.rs"), true, t_done, motion);
        assert!(tint.is_animating(t_done, motion));
        tint.sync(Some("src/lib.rs"), false, t_done + Duration::from_millis(20), motion);
        assert!(!tint.is_animating(t_done + Duration::from_millis(20), motion));
        assert_eq!(tint.sample(t_done + Duration::from_millis(20), motion), 0.0);

        for motion in [
            MotionSpec::new(AnimationFeel::Instant, false),
            MotionSpec::new(AnimationFeel::Fluid, true),
        ] {
            let mut tint = InspectorPreviewTintState::new();
            tint.sync(Some("src/main.rs"), true, t0, motion);
            assert!(!tint.is_animating(t0, motion));
            assert_eq!(tint.sample(t0, motion), 0.0);
        }
    }

    #[test]
    fn settings_toggle_tracks_animate_on_change_and_snap_when_instant_or_reduced() {
        let t0 = Instant::now();
        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let mut toggles = FluidToggleTracks::new();
        // First sight seeds settled without animating.
        assert_eq!(toggles.sample_or_sync("tog-a", true, t0, motion), 1.0);
        assert!(!toggles.is_animating(t0, motion));

        // Flip off -> animates 1.0 -> 0.0 over 150ms.
        let v0 = toggles.sample_or_sync("tog-a", false, t0, motion);
        assert_eq!(v0, 1.0);
        assert!(toggles.is_animating(t0, motion));

        let t_mid = t0 + Duration::from_millis(50);
        let v_mid = toggles.sample_or_sync("tog-a", false, t_mid, motion);
        assert!(v_mid > 0.0 && v_mid < 1.0);

        let t_done = t0 + Duration::from_millis(SETTINGS_TOGGLE_FLUID_MS);
        assert_eq!(toggles.sample_or_sync("tog-a", false, t_done, motion), 0.0);
        assert!(!toggles.is_animating(t_done, motion));

        for motion in [
            MotionSpec::new(AnimationFeel::Instant, false),
            MotionSpec::new(AnimationFeel::Fluid, true),
        ] {
            let mut toggles = FluidToggleTracks::new();
            assert_eq!(toggles.sample_or_sync("tog-a", false, t0, motion), 0.0);
            assert_eq!(toggles.sample_or_sync("tog-a", true, t0, motion), 1.0);
            assert!(!toggles.is_animating(t0, motion));
        }
    }
}
