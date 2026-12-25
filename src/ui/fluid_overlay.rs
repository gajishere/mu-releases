//! Reusable Fluid-only open/close/reverse state machine for anchored popovers, menus, and
//! the command palette.
//!
//! Ported from Motion Lab (`examples/playground/motion_lab_popovers.rs`) with production
//! reduced-motion policy:
//! - Only active when `motion.is_fluid_family()`. For `Instant`,
//!   every method snaps immediately with zero animation frames and drops any close
//!   snapshot so callers retain their exact existing behaviour.
//! - Under system reduced motion with `AnimationFeel::Fluid`, transitions downgrade to an
//!   opacity-only fade with zero spatial travel (`slide_y_px == 0.0`).
//! - Mid-flight reversals preserve exact progress continuity and scale duration by
//!   `0.45 + 0.55 * remaining_distance`, using `cubic-bezier(0.16, 1.0, 0.3, 1.0)`.
//! - While playing an exit transition (`visible && !interactive`), an optional `close_snapshot`
//!   keeps the overlay's last content rendered until the fade finishes, then releases it.

use std::time::{Duration, Instant};

use gpui_kit::{BoxShadow, Rgba, point, px};

#[cfg(test)]
use crate::config::AnimationFeel;
use crate::ui::motion::{MotionSpec, fluid_overlay_ease};

/// Timing and travel profile for a Fluid overlay surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    /// Anchored popover / dropdown menu (150ms open, 115ms close, 6px slide).
    Popover,
    /// Command palette modal overlay (160ms open, 120ms close, 8px slide).
    Palette,
    /// Modal dialog overlay (175ms open, 135ms close, 8px rise).
    Dialog,
}

impl OverlayKind {
    pub fn duration(self, motion: MotionSpec, opening: bool) -> Duration {
        match (self, opening) {
            (Self::Popover, true) => motion.fluid_popover_open_duration(),
            (Self::Popover, false) => motion.fluid_popover_close_duration(),
            (Self::Palette, true) => motion.fluid_palette_open_duration(),
            (Self::Palette, false) => motion.fluid_palette_close_duration(),
            (Self::Dialog, true) => motion.fluid_dialog_open_duration(),
            (Self::Dialog, false) => motion.fluid_dialog_close_duration(),
        }
    }

    pub fn slide_px(self, motion: MotionSpec) -> f32 {
        match self {
            Self::Popover => motion.fluid_popover_slide_px(),
            Self::Palette => motion.fluid_palette_slide_px(),
            Self::Dialog => motion.fluid_dialog_slide_px(),
        }
    }
}

/// Direction of vertical slide travel relative to the resting anchor (`0.0` when settled open).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideDirection {
    /// Starts below resting position (`+slide_px`) and rises into place on open; reverses
    /// downward on close. Used for popovers anchored above the composer.
    UpFromBelow,
    /// Starts above resting position (`-slide_px`) and settles downward on open; reverses
    /// upward on close. Used for the top-anchored command palette.
    DownFromAbove,
}

/// Per-frame visual state sampled from a [`FluidOverlayState`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidOverlayVisuals {
    /// Whether the overlay must stay in the element tree (logically open, or playing its exit).
    pub visible: bool,
    /// Whether the overlay may accept clicks, keys, or focus (`true` only while logically open).
    pub interactive: bool,
    /// Whether another paced animation frame should be requested.
    pub animating: bool,
    /// Eased progress in `0.0..=1.0` (`0.0` = closed, `1.0` = open).
    pub progress: f32,
    /// Surface opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Signed vertical offset (px) relative to the resting anchor (`0.0` when settled open or
    /// under reduced motion).
    pub slide_y_px: f32,
    /// Backdrop dim opacity multiplier in `0.0..=1.0`.
    pub backdrop_opacity_scale: f32,
}

impl FluidOverlayVisuals {
    pub const fn instant(open: bool) -> Self {
        let p = if open { 1.0 } else { 0.0 };
        Self {
            visible: open,
            interactive: open,
            animating: false,
            progress: p,
            opacity: p,
            slide_y_px: 0.0,
            backdrop_opacity_scale: p,
        }
    }
}

impl Default for FluidOverlayVisuals {
    fn default() -> Self {
        Self::instant(false)
    }
}

/// Computes a restrained directional drop shadow whose opacity, vertical depth, and blur
/// track overlay visibility (`0.0..=1.0`) without altering the resting settled appearance.
/// Ported from Motion Lab (`examples/playground/motion_lab_popovers.rs::compute_overlay_shadow`).
pub fn compute_overlay_shadow(
    mut base_color: Rgba,
    resting_offset_y_px: f32,
    resting_blur_px: f32,
    progress: f32,
) -> BoxShadow {
    let p = progress.clamp(0.0, 1.0);
    let opacity_scale = p * (0.35 + 0.65 * p);
    let depth = 0.45 + 0.55 * p;
    let blur = 0.55 + 0.45 * p;
    base_color.a *= opacity_scale;
    BoxShadow {
        color: base_color.into(),
        offset: point(px(0.), px(resting_offset_y_px * depth)),
        blur_radius: px(resting_blur_px * blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// Pure, interruptible Fluid open/close presence tracker with optional close-snapshot retention.
#[derive(Debug, Clone)]
pub struct FluidOverlayState<T = ()> {
    open: bool,
    start: Option<Instant>,
    from: f32,
    target: f32,
    duration: Duration,
    close_snapshot: Option<T>,
    last_visuals: FluidOverlayVisuals,
}

impl<T> Default for FluidOverlayState<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> FluidOverlayState<T> {
    pub fn new() -> Self {
        Self {
            open: false,
            start: None,
            from: 0.0,
            target: 0.0,
            duration: Duration::ZERO,
            close_snapshot: None,
            last_visuals: FluidOverlayVisuals::instant(false),
        }
    }

    /// Explicitly starts (or reverses into) an open transition at `now`.
    pub fn open(&mut self, now: Instant, motion: MotionSpec, kind: OverlayKind) {
        self.close_snapshot = None;
        if !motion.is_fluid_family() {
            self.snap(true);
            return;
        }
        self.open = true;
        let base_dur = kind.duration(motion, true);
        self.start_segment(1.0, now, base_dur);
    }

    /// Explicitly starts (or reverses into) a close transition at `now`, retaining `snapshot`
    /// only while a Fluid exit animation is actually playing.
    pub fn close(
        &mut self,
        snapshot: Option<T>,
        now: Instant,
        motion: MotionSpec,
        kind: OverlayKind,
    ) {
        if !motion.is_fluid_family() {
            self.snap(false);
            return;
        }
        let current = self.sample_raw(now);
        self.open = false;
        let base_dur = kind.duration(motion, false);
        if base_dur.is_zero() || current <= 1e-4 {
            self.snap(false);
            return;
        }
        self.close_snapshot = snapshot;
        self.start_segment(0.0, now, base_dur);
    }

    /// Synchronizes the state machine with the surface's current logical `is_open` flag,
    /// advances the track to `now`, releases `close_snapshot` once settled closed, and caches
    /// the resulting [`FluidOverlayVisuals`] for the current render frame.
    ///
    /// If `is_open` transitioned from `true` to `false` without an explicit [`close`](Self::close)
    /// call, `capture_snapshot` is invoked once to supply the exiting content.
    pub fn sync(
        &mut self,
        is_open: bool,
        now: Instant,
        motion: MotionSpec,
        kind: OverlayKind,
        direction: SlideDirection,
        capture_snapshot: impl FnOnce() -> Option<T>,
    ) -> FluidOverlayVisuals {
        if !motion.is_fluid_family() {
            self.snap(is_open);
            return self.last_visuals;
        }

        if is_open != self.open {
            if is_open {
                self.open(now, motion, kind);
            } else {
                let snap = capture_snapshot();
                self.close(snap, now, motion, kind);
            }
        }

        let progress = self.sample_raw(now).clamp(0.0, 1.0);
        let animating = self.is_animating_raw(now);
        if !animating && self.start.is_some() {
            self.start = None;
            self.from = self.target;
            self.duration = Duration::ZERO;
        }

        let visible = is_open || (animating && progress > 0.001);
        if !visible && !is_open {
            self.close_snapshot = None;
        }

        let slide_mag = kind.slide_px(motion);
        let signed_slide = match direction {
            SlideDirection::UpFromBelow => slide_mag,
            SlideDirection::DownFromAbove => -slide_mag,
        };
        let slide_y_px = signed_slide * (1.0 - progress);

        let vis = FluidOverlayVisuals {
            visible,
            interactive: is_open,
            animating,
            progress,
            opacity: progress,
            slide_y_px,
            backdrop_opacity_scale: progress,
        };
        self.last_visuals = vis;
        vis
    }

    /// Returns the most recently synced frame visuals.
    pub fn last_visuals(&self) -> FluidOverlayVisuals {
        self.last_visuals
    }

    /// Returns the retained close snapshot while an exit transition is in flight.
    pub fn close_snapshot(&self) -> Option<&T> {
        self.close_snapshot.as_ref()
    }

    /// True while a Fluid transition is actively running at `now`.
    #[allow(dead_code)]
    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        motion.is_fluid_family() && self.is_animating_raw(now)
    }

    /// Immediately settles the overlay to `is_open`, cancelling any in-flight transition and
    /// releasing any retained close snapshot.
    pub fn snap(&mut self, is_open: bool) {
        let p = if is_open { 1.0 } else { 0.0 };
        self.open = is_open;
        self.from = p;
        self.target = p;
        self.start = None;
        self.duration = Duration::ZERO;
        self.close_snapshot = None;
        self.last_visuals = FluidOverlayVisuals::instant(is_open);
    }

    fn start_segment(&mut self, new_target: f32, now: Instant, base_dur: Duration) {
        let clamped = new_target.clamp(0.0, 1.0);
        let current = self.sample_raw(now);
        if base_dur.is_zero() || (clamped - current).abs() < 1e-4 {
            self.from = clamped;
            self.target = clamped;
            self.start = None;
            self.duration = Duration::ZERO;
            return;
        }
        let distance = (clamped - current).abs().clamp(0.0, 1.0);
        self.from = current;
        self.target = clamped;
        self.duration = if (1.0 - distance).abs() < 1e-6 {
            base_dur
        } else {
            let scale = 0.45 + 0.55 * f64::from(distance);
            Duration::from_secs_f64(base_dur.as_secs_f64() * scale)
        };
        self.start = Some(now);
    }

    fn sample_raw(&self, now: Instant) -> f32 {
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

    fn is_animating_raw(&self, now: Instant) -> bool {
        if self.duration.is_zero() {
            return false;
        }
        self.start
            .is_some_and(|s| now.saturating_duration_since(s) < self.duration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::motion::{
        FLUID_DIALOG_CLOSE_MS, FLUID_DIALOG_OPEN_MS, FLUID_DIALOG_SLIDE_PX,
        FLUID_PALETTE_CLOSE_MS, FLUID_PALETTE_OPEN_MS, FLUID_PALETTE_SLIDE_PX,
        FLUID_POPOVER_CLOSE_MS, FLUID_POPOVER_OPEN_MS, FLUID_POPOVER_SLIDE_PX,
    };

    #[test]
    fn fluid_popover_opens_closes_keeps_snapshot_and_stops_when_idle() {
        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut state: FluidOverlayState<&'static str> = FluidOverlayState::new();

        // Initially idle and hidden.
        let v_idle = state.sync(
            false,
            t0,
            motion,
            OverlayKind::Popover,
            SlideDirection::UpFromBelow,
            || None,
        );
        assert!(!v_idle.visible && !v_idle.interactive && !v_idle.animating);
        assert_eq!(v_idle.opacity, 0.0);
        assert_eq!(v_idle.progress, 0.0);
        assert!(!state.is_animating(t0, motion));
        assert!(state.close_snapshot().is_none());

        // Open: fades in and slides up from +6px over 150ms.
        let v_start = state.sync(
            true,
            t0,
            motion,
            OverlayKind::Popover,
            SlideDirection::UpFromBelow,
            || None,
        );
        assert!(v_start.visible && v_start.interactive && v_start.animating);
        assert!((v_start.slide_y_px - FLUID_POPOVER_SLIDE_PX).abs() < 1e-4);

        let t_mid = t0 + Duration::from_millis(45);
        let v_mid = state.sync(
            true,
            t_mid,
            motion,
            OverlayKind::Popover,
            SlideDirection::UpFromBelow,
            || None,
        );
        assert!(v_mid.visible && v_mid.interactive && v_mid.animating);
        assert!(v_mid.opacity > 0.0 && v_mid.opacity < 1.0);
        assert!(v_mid.slide_y_px > 0.0 && v_mid.slide_y_px < FLUID_POPOVER_SLIDE_PX);

        // Settles open at 150ms with zero idle frames.
        let t_open = t0 + Duration::from_millis(FLUID_POPOVER_OPEN_MS);
        let v_open = state.sync(
            true,
            t_open,
            motion,
            OverlayKind::Popover,
            SlideDirection::UpFromBelow,
            || None,
        );
        assert!(v_open.visible && v_open.interactive && !v_open.animating);
        assert_eq!(v_open.opacity, 1.0);
        assert_eq!(v_open.slide_y_px, 0.0);
        assert!(!state.is_animating(t_open, motion));

        // Close: keeps snapshot rendered during 115ms exit, non-interactive immediately.
        let t_close = t_open + Duration::from_millis(20);
        let v_closing = state.sync(
            false,
            t_close,
            motion,
            OverlayKind::Popover,
            SlideDirection::UpFromBelow,
            || Some("snapshot-content"),
        );
        assert!(v_closing.visible && !v_closing.interactive && v_closing.animating);
        assert_eq!(state.close_snapshot(), Some(&"snapshot-content"));

        let t_close_mid = t_close + Duration::from_millis(40);
        let v_close_mid = state.sync(
            false,
            t_close_mid,
            motion,
            OverlayKind::Popover,
            SlideDirection::UpFromBelow,
            || None,
        );
        assert!(v_close_mid.visible && !v_close_mid.interactive && v_close_mid.animating);
        assert!(v_close_mid.opacity > 0.0 && v_close_mid.opacity < 1.0);
        assert!(v_close_mid.slide_y_px > 0.0 && v_close_mid.slide_y_px < FLUID_POPOVER_SLIDE_PX);
        assert_eq!(state.close_snapshot(), Some(&"snapshot-content"));

        // Settles closed at 115ms -> unmounts, releases snapshot, stops requesting frames.
        let t_gone = t_close + Duration::from_millis(FLUID_POPOVER_CLOSE_MS);
        let v_gone = state.sync(
            false,
            t_gone,
            motion,
            OverlayKind::Popover,
            SlideDirection::UpFromBelow,
            || None,
        );
        assert!(!v_gone.visible && !v_gone.interactive && !v_gone.animating);
        assert_eq!(v_gone.opacity, 0.0);
        assert!(state.close_snapshot().is_none());
        assert!(!state.is_animating(t_gone, motion));
    }

    #[test]
    fn fluid_palette_reverses_mid_open_and_mid_close_continuously() {
        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut state: FluidOverlayState<String> = FluidOverlayState::new();

        // Start opening palette (160ms, slides down from -8px).
        state.open(t0, motion, OverlayKind::Palette);
        let t_mid_open = t0 + Duration::from_millis(40);
        let v_open = state.sync(
            true,
            t_mid_open,
            motion,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v_open.visible && v_open.interactive && v_open.animating);
        assert!(v_open.slide_y_px < 0.0 && v_open.slide_y_px > -FLUID_PALETTE_SLIDE_PX);
        assert!((v_open.backdrop_opacity_scale - v_open.opacity).abs() < 1e-5);

        // Reverse mid-open -> close: continuity preserved, non-interactive, snapshot retained.
        state.close(Some("query:dark".into()), t_mid_open, motion, OverlayKind::Palette);
        let v_turn_close = state.sync(
            false,
            t_mid_open,
            motion,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v_turn_close.visible && !v_turn_close.interactive && v_turn_close.animating);
        assert!(
            (v_turn_close.progress - v_open.progress).abs() < 1e-4,
            "mid-open reversal must not jump: before={}, after={}",
            v_open.progress,
            v_turn_close.progress
        );
        assert_eq!(state.close_snapshot().map(String::as_str), Some("query:dark"));

        // Advance partway through close, then reverse back to open mid-close.
        let t_mid_close = t_mid_open + Duration::from_millis(30);
        let v_mid_close = state.sync(
            false,
            t_mid_close,
            motion,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v_mid_close.visible && !v_mid_close.interactive);
        assert!(v_mid_close.progress < v_turn_close.progress);

        state.open(t_mid_close, motion, OverlayKind::Palette);
        let v_reopen = state.sync(
            true,
            t_mid_close,
            motion,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v_reopen.visible && v_reopen.interactive && v_reopen.animating);
        assert!(
            (v_reopen.progress - v_mid_close.progress).abs() < 1e-4,
            "mid-close reversal must not snap to 0: before={}, after={}",
            v_mid_close.progress,
            v_reopen.progress
        );
        assert!(
            state.close_snapshot().is_none(),
            "reopening must immediately drop the close snapshot"
        );

        // Reopen settles within full open duration and stops animating.
        let t_done = t_mid_close + Duration::from_millis(FLUID_PALETTE_OPEN_MS + 10);
        let v_done = state.sync(
            true,
            t_done,
            motion,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v_done.visible && v_done.interactive && !v_done.animating);
        assert_eq!(v_done.opacity, 1.0);
        assert_eq!(v_done.slide_y_px, 0.0);

        // Full close settles within FLUID_PALETTE_CLOSE_MS.
        state.close(Some("done".into()), t_done, motion, OverlayKind::Palette);
        let t_closed = t_done + Duration::from_millis(FLUID_PALETTE_CLOSE_MS);
        let v_closed = state.sync(
            false,
            t_closed,
            motion,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(!v_closed.visible && !v_closed.animating);
        assert!(state.close_snapshot().is_none());
    }

    #[test]
    fn non_fluid_feels_are_strictly_instant_and_drop_midflight_snapshots() {
        let t0 = Instant::now();
        for feel in [AnimationFeel::Instant] {
            let motion = MotionSpec::new(feel, false);
            let mut state: FluidOverlayState<&'static str> = FluidOverlayState::new();

            let v_open = state.sync(
                true,
                t0,
                motion,
                OverlayKind::Popover,
                SlideDirection::UpFromBelow,
                || None,
            );
            assert_eq!(v_open, FluidOverlayVisuals::instant(true));
            assert!(!state.is_animating(t0, motion));

            let v_close = state.sync(
                false,
                t0 + Duration::from_millis(10),
                motion,
                OverlayKind::Popover,
                SlideDirection::UpFromBelow,
                || Some("should-not-retain"),
            );
            assert_eq!(v_close, FluidOverlayVisuals::instant(false));
            assert!(state.close_snapshot().is_none());
            assert!(!state.is_animating(t0 + Duration::from_millis(10), motion));
        }

        // Switching Fluid -> Instant mid-exit snaps immediately and releases snapshot.
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let instant = MotionSpec::new(AnimationFeel::Instant, false);
        let mut state: FluidOverlayState<&'static str> = FluidOverlayState::new();
        state.open(t0, fluid, OverlayKind::Palette);
        let t1 = t0 + Duration::from_millis(40);
        state.close(Some("exiting"), t1, fluid, OverlayKind::Palette);
        assert!(state.close_snapshot().is_some());
        let v_switched = state.sync(
            false,
            t1 + Duration::from_millis(10),
            instant,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert_eq!(v_switched, FluidOverlayVisuals::instant(false));
        assert!(state.close_snapshot().is_none());
    }

    #[test]
    fn fluid_under_system_reduced_motion_fades_opacity_with_zero_travel() {
        let reduced_fluid = MotionSpec::new(AnimationFeel::Fluid, true);
        let t0 = Instant::now();
        let mut state: FluidOverlayState<&'static str> = FluidOverlayState::new();

        // Open: opacity fades in over 110ms, slide_y_px stays strictly 0.0.
        let v0 = state.sync(
            true,
            t0,
            reduced_fluid,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v0.visible && v0.interactive && v0.animating);
        assert_eq!(v0.slide_y_px, 0.0);

        let v_mid = state.sync(
            true,
            t0 + Duration::from_millis(40),
            reduced_fluid,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v_mid.visible && v_mid.animating);
        assert!(v_mid.opacity > 0.0 && v_mid.opacity < 1.0);
        assert_eq!(v_mid.slide_y_px, 0.0);

        // Settle open, then close: opacity fades out with zero travel and keeps snapshot until done.
        let t_settled = t0 + Duration::from_millis(120);
        let v_open = state.sync(
            true,
            t_settled,
            reduced_fluid,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(v_open.visible && !v_open.animating);
        assert_eq!(v_open.opacity, 1.0);
        assert_eq!(v_open.slide_y_px, 0.0);

        let v_closing = state.sync(
            false,
            t_settled + Duration::from_millis(30),
            reduced_fluid,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || Some("reduced-snap"),
        );
        assert!(v_closing.visible && !v_closing.interactive && v_closing.animating);
        assert_eq!(v_closing.slide_y_px, 0.0);
        assert_eq!(state.close_snapshot(), Some(&"reduced-snap"));

        let v_done = state.sync(
            false,
            t_settled + Duration::from_millis(150),
            reduced_fluid,
            OverlayKind::Palette,
            SlideDirection::DownFromAbove,
            || None,
        );
        assert!(!v_done.visible && !v_done.animating);
        assert_eq!(v_done.slide_y_px, 0.0);
        assert!(state.close_snapshot().is_none());
    }

    #[test]
    fn fluid_dialog_opens_closes_reverses_and_respects_reduced_and_non_fluid() {
        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut state: FluidOverlayState<()> = FluidOverlayState::new();

        // Open: 175ms fade + 8px rise (UpFromBelow), backdrop tracks progress.
        let v0 = state.sync(true, t0, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v0.visible && v0.interactive && v0.animating);
        assert!((v0.slide_y_px - FLUID_DIALOG_SLIDE_PX).abs() < 1e-4);

        let t_mid = t0 + Duration::from_millis(60);
        let v_mid = state.sync(true, t_mid, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v_mid.visible && v_mid.interactive && v_mid.animating);
        assert!(v_mid.opacity > 0.0 && v_mid.opacity < 1.0);
        assert!(v_mid.slide_y_px > 0.0 && v_mid.slide_y_px < FLUID_DIALOG_SLIDE_PX);
        assert!((v_mid.backdrop_opacity_scale - v_mid.opacity).abs() < 1e-5);

        // Reverse mid-open -> close: non-interactive immediately, continuous progress.
        let v_rev = state.sync(false, t_mid, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v_rev.visible && !v_rev.interactive && v_rev.animating);
        assert!((v_rev.progress - v_mid.progress).abs() < 1e-4);

        // Reverse mid-close -> open: continuous progress, interactive immediately.
        let t_reopen = t_mid + Duration::from_millis(35);
        let v_closing = state.sync(false, t_reopen, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v_closing.progress < v_rev.progress);
        let v_reopen = state.sync(true, t_reopen, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v_reopen.visible && v_reopen.interactive && v_reopen.animating);
        assert!((v_reopen.progress - v_closing.progress).abs() < 1e-4);

        // Settle open after 175ms.
        let t_open = t_reopen + Duration::from_millis(FLUID_DIALOG_OPEN_MS + 5);
        let v_open = state.sync(true, t_open, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v_open.visible && v_open.interactive && !v_open.animating);
        assert_eq!(v_open.opacity, 1.0);
        assert_eq!(v_open.slide_y_px, 0.0);

        // Full close settles within 135ms.
        let v_close_start = state.sync(false, t_open, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v_close_start.visible && !v_close_start.interactive && v_close_start.animating);
        let t_gone = t_open + Duration::from_millis(FLUID_DIALOG_CLOSE_MS);
        let v_gone = state.sync(false, t_gone, motion, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(!v_gone.visible && !v_gone.interactive && !v_gone.animating);
        assert_eq!(v_gone.opacity, 0.0);

        // Reduced motion: opacity-only fade with zero slide.
        let reduced = MotionSpec::new(AnimationFeel::Fluid, true);
        let v_red = state.sync(true, t_gone, reduced, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None);
        assert!(v_red.visible && v_red.interactive && v_red.animating);
        assert_eq!(v_red.slide_y_px, 0.0);

        // Non-Fluid feels: strictly instant.
        for feel in [AnimationFeel::Instant] {
            let m = MotionSpec::new(feel, false);
            let mut s: FluidOverlayState<()> = FluidOverlayState::new();
            assert_eq!(
                s.sync(true, t0, m, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None),
                FluidOverlayVisuals::instant(true)
            );
            assert_eq!(
                s.sync(false, t0, m, OverlayKind::Dialog, SlideDirection::UpFromBelow, || None),
                FluidOverlayVisuals::instant(false)
            );
        }
    }

    #[test]
    fn overlay_shadow_scales_monotonically_with_progress_and_matches_resting_at_one() {
        let base = gpui_kit::rgba(0x00000040);
        let early = compute_overlay_shadow(base, 6.0, 16.0, 0.25);
        let late = compute_overlay_shadow(base, 6.0, 16.0, 0.75);
        let settled = compute_overlay_shadow(base, 6.0, 16.0, 1.0);

        let early_y: f32 = early.offset.y.into();
        let late_y: f32 = late.offset.y.into();
        let settled_y: f32 = settled.offset.y.into();
        let early_blur: f32 = early.blur_radius.into();
        let settled_blur: f32 = settled.blur_radius.into();

        assert!(early_y > 0.0 && early_y < late_y && late_y < settled_y);
        assert!((settled_y - 6.0).abs() < 1e-4);
        assert!(early_blur < settled_blur && (settled_blur - 16.0).abs() < 1e-4);
        assert!(early.color.a < late.color.a && late.color.a < settled.color.a);
    }
}
