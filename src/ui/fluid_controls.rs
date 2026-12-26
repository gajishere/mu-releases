//! Pure state, timing, and visual math for Fluid-mode control feedback and
//! session-switch transitions, ported directly from Motion Lab.
//!
//! All helpers gate on `motion.is_fluid_family()` and `!motion.is_reduced()`,
//! returning static identity values with zero active animations for Instant
//! or system reduced motion.

use std::collections::HashMap;
use std::time::Instant;

use gpui_kit::{
    Rgba, SharedString, Svg, Transformation, base::animation::cubic_bezier, point, px, size,
};

use crate::ui::motion::MotionSpec;

/// Duration (ms) for Fluid session-switch transcript settle (matches Motion Lab).
pub const SHELL_SESSION_SWITCH_FLUID_MS: f32 = 180.0;
/// Duration (ms) for Fluid control hover-in (matches Motion Lab `SHELL_CONTROL_HOVER_IN_FLUID_MS`
/// and `TURN_HOVER_FLUID_MS`).
pub const SHELL_CONTROL_HOVER_IN_FLUID_MS: f32 = 130.0;
/// Duration (ms) for Fluid control hover-out (matches Motion Lab).
pub const SHELL_CONTROL_HOVER_OUT_FLUID_MS: f32 = 160.0;
/// Duration (ms) for Fluid control press-in (matches Motion Lab).
pub const SHELL_CONTROL_PRESS_IN_FLUID_MS: f32 = 75.0;
/// Duration (ms) for Fluid control press-out / release (matches Motion Lab).
pub const SHELL_CONTROL_PRESS_OUT_FLUID_MS: f32 = 175.0;

/// Returns `true` only when `Fluid` is active and reduced motion is off.
#[inline]
pub fn is_fluid_active(motion: MotionSpec) -> bool {
    motion.is_fluid_family() && !motion.is_reduced()
}

/// Expo-out curve (`cubic-bezier(0.16, 1, 0.3, 1)`) shared with Motion Lab Fluid transitions.
#[inline]
pub fn fluid_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    cubic_bezier(0.16, 1.0, 0.3, 1.0)(t)
}

/// Linear RGBA interpolation clamped to `0.0..=1.0`.
#[inline]
pub fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Transparent color with the same RGB channels as `target`, avoiding dark fringes on light themes
/// when interpolating from a transparent rest background to `target`.
#[inline]
pub fn transparent_of(target: Rgba) -> Rgba {
    Rgba { a: 0.0, ..target }
}

/// Finite, monotonic expo-out scalar track in `0.0..=1.0` with smooth mid-flight reversals.
/// Snaps cleanly when reduced or given a zero duration, and stops animating immediately once settled.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScalarTrack {
    start: Option<Instant>,
    from: f32,
    target: f32,
    duration_ms: f32,
}

impl ScalarTrack {
    pub const fn settled(value: f32) -> Self {
        Self {
            start: None,
            from: value,
            target: value,
            duration_ms: 0.0,
        }
    }

    pub fn sample(&self, now: Instant, reduced: bool) -> f32 {
        if reduced {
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

    pub fn is_animating(&self, now: Instant, reduced: bool) -> bool {
        if reduced || self.duration_ms <= 0.0 {
            return false;
        }
        self.start.is_some_and(|s| {
            now.saturating_duration_since(s).as_secs_f32() * 1000.0 < self.duration_ms
        })
    }

    pub fn set(&mut self, new_target: f32, now: Instant, duration_ms: f32, reduced: bool) {
        let clamped = new_target.clamp(0.0, 1.0);
        let current = self.sample(now, reduced);
        if reduced || duration_ms <= 0.0 || (clamped - current).abs() < 1e-4 {
            self.from = clamped;
            self.target = clamped;
            self.duration_ms = 0.0;
            self.start = None;
            return;
        }
        let distance = (clamped - current).abs().clamp(0.0, 1.0);
        self.from = current;
        self.target = clamped;
        self.duration_ms = duration_ms * crate::ui::motion::speed() * (0.45 + 0.55 * distance);
        self.start = Some(now);
    }

    pub fn restart(
        &mut self,
        from: f32,
        target: f32,
        now: Instant,
        duration_ms: f32,
        reduced: bool,
    ) {
        let from = from.clamp(0.0, 1.0);
        let target = target.clamp(0.0, 1.0);
        if reduced || duration_ms <= 0.0 || (target - from).abs() < 1e-4 {
            self.from = target;
            self.target = target;
            self.duration_ms = 0.0;
            self.start = None;
            return;
        }
        self.from = from;
        self.target = target;
        self.duration_ms = duration_ms * crate::ui::motion::speed();
        self.start = Some(now);
    }

    pub fn snap_to(&mut self, value: f32) {
        let clamped = value.clamp(0.0, 1.0);
        self.from = clamped;
        self.target = clamped;
        self.duration_ms = 0.0;
        self.start = None;
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    #[allow(dead_code)]
    pub fn reset(&mut self) {
        self.from = 0.0;
        self.target = 0.0;
        self.duration_ms = 0.0;
        self.start = None;
    }
}

/// Visual outputs for a Fluid interactive control (icon button, pill, action button, session row).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidControlVisuals {
    pub bg_color: Rgba,
    pub button_opacity: f32,
    pub icon_scale: f32,
    pub icon_dy_px: f32,
}

impl FluidControlVisuals {
    /// True when the icon has a non-identity scale or vertical press nudge to apply.
    #[inline]
    pub fn has_icon_transform(self) -> bool {
        (self.icon_scale - 1.0).abs() > 1e-4 || self.icon_dy_px.abs() > 1e-4
    }

    /// Builds a GPUI `Transformation` that scales and nudges the icon inside its fixed box
    /// without affecting layout or hit testing.
    #[inline]
    pub fn icon_transformation(self) -> Transformation {
        Transformation::default()
            .with_scaling(size(self.icon_scale, self.icon_scale))
            .with_translation(point(px(0.), px(self.icon_dy_px)))
    }

    /// Applies the Fluid icon transform to an `Svg` only when non-identity.
    #[inline]
    pub fn apply_to_svg(self, icon: Svg) -> Svg {
        if self.has_icon_transform() {
            icon.with_transformation(self.icon_transformation())
        } else {
            icon
        }
    }
}

/// Computes exact Motion Lab control visuals (`compute_shell_control_visuals`) for Fluid mode.
/// Returns static identity visuals for Instant and reduced motion.
pub fn compute_fluid_control_visuals(
    base_bg: Rgba,
    hover_bg: Rgba,
    hover_t: f32,
    press_t: f32,
    motion: MotionSpec,
) -> FluidControlVisuals {
    if !is_fluid_active(motion) {
        return FluidControlVisuals {
            bg_color: base_bg,
            button_opacity: 1.0,
            icon_scale: 1.0,
            icon_dy_px: 0.0,
        };
    }
    let h = hover_t.clamp(0.0, 1.0);
    let d = press_t.clamp(0.0, 1.0);
    let hovered_bg = lerp_rgba(base_bg, hover_bg, h);
    let bg_color = lerp_rgba(hovered_bg, base_bg, d * 0.22);
    let button_opacity = 1.0 - d * 0.14;
    let icon_scale = 1.0 + h * 0.04 - d * 0.12;
    let icon_dy_px = 1.2 * d;
    FluidControlVisuals {
        bg_color,
        button_opacity,
        icon_scale,
        icon_dy_px,
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct FluidControlTrack {
    hover: ScalarTrack,
    press: ScalarTrack,
}

impl FluidControlTrack {
    fn is_animating(&self, now: Instant) -> bool {
        self.hover.is_animating(now, false) || self.press.is_animating(now, false)
    }

    fn is_idle_settled(&self, now: Instant) -> bool {
        !self.is_animating(now) && self.hover.target() <= 1e-4 && self.press.target() <= 1e-4
    }
}

/// Sparse per-control hover & press state registry for Fluid micro-feedback.
///
/// Only stores currently hovered, pressed, or animating controls; idle settled entries
/// are pruned so memory and per-frame work stay O(active controls).
#[derive(Debug, Clone, Default)]
pub struct FluidControlRegistry {
    tracks: HashMap<SharedString, FluidControlTrack>,
}

impl FluidControlRegistry {
    /// Samples `(hover_t, press_t)` for `id`. Always `(0.0, 0.0)` outside active Fluid mode.
    pub fn sample(&self, id: &str, now: Instant, motion: MotionSpec) -> (f32, f32) {
        if !is_fluid_active(motion) {
            return (0.0, 0.0);
        }
        match self.tracks.get(id) {
            Some(entry) => (entry.hover.sample(now, false), entry.press.sample(now, false)),
            None => (0.0, 0.0),
        }
    }

    /// Computes visuals and `(hover_t, press_t)` for `id` in one call.
    pub fn visuals(
        &self,
        id: &str,
        base_bg: Rgba,
        hover_bg: Rgba,
        now: Instant,
        motion: MotionSpec,
    ) -> (FluidControlVisuals, f32, f32) {
        let (h, d) = self.sample(id, now, motion);
        let vis = compute_fluid_control_visuals(base_bg, hover_bg, h, d, motion);
        (vis, h, d)
    }

    /// The controls under the pointer or pressed.
    pub fn held(&self) -> impl Iterator<Item = &str> {
        self.tracks.iter().filter(|(_, t)| t.hover.target() > 0.0 || t.press.target() > 0.0).map(|(id, _)| id.as_ref())
    }

    /// Updates hover state for `id`. Leaving hover also releases press so rapid pointer sweeps
    /// across multiple controls never leave a button stuck hovered or pressed.
    /// Returns `true` only when state changed (caller should notify).
    pub fn set_hover(
        &mut self,
        id: impl Into<SharedString>,
        hovered: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> bool {
        if !is_fluid_active(motion) {
            if !self.tracks.is_empty() {
                self.tracks.clear();
            }
            return false;
        }
        let key = id.into();
        let target = if hovered { 1.0 } else { 0.0 };
        let ms = if hovered {
            SHELL_CONTROL_HOVER_IN_FLUID_MS
        } else {
            SHELL_CONTROL_HOVER_OUT_FLUID_MS
        };
        if !hovered && !self.tracks.contains_key(&key) {
            return false;
        }
        let entry = self.tracks.entry(key).or_default();
        let mut changed = false;
        if (entry.hover.target() - target).abs() >= 1e-4 {
            entry.hover.set(target, now, ms, false);
            changed = true;
        }
        if !hovered && entry.press.target() > 1e-4 {
            entry
                .press
                .set(0.0, now, SHELL_CONTROL_PRESS_OUT_FLUID_MS, false);
            changed = true;
        }
        changed
    }

    /// Updates press state for `id`. Returns `true` only when state changed.
    pub fn set_press(
        &mut self,
        id: impl Into<SharedString>,
        pressed: bool,
        now: Instant,
        motion: MotionSpec,
    ) -> bool {
        if !is_fluid_active(motion) {
            if !self.tracks.is_empty() {
                self.tracks.clear();
            }
            return false;
        }
        let key = id.into();
        let target = if pressed { 1.0 } else { 0.0 };
        let ms = if pressed {
            SHELL_CONTROL_PRESS_IN_FLUID_MS
        } else {
            SHELL_CONTROL_PRESS_OUT_FLUID_MS
        };
        if !pressed && !self.tracks.contains_key(&key) {
            return false;
        }
        let entry = self.tracks.entry(key).or_default();
        if (entry.press.target() - target).abs() >= 1e-4 {
            entry.press.set(target, now, ms, false);
            true
        } else {
            false
        }
    }

    /// Smoothly releases any currently pressed controls (e.g. on root mouse-up / mouse-up-out).
    /// Returns `true` if any control was released.
    pub fn release_all_pressed(&mut self, now: Instant, motion: MotionSpec) -> bool {
        if !is_fluid_active(motion) {
            if !self.tracks.is_empty() {
                self.tracks.clear();
            }
            return false;
        }
        let mut changed = false;
        for entry in self.tracks.values_mut() {
            if entry.press.target() > 1e-4 {
                entry
                    .press
                    .set(0.0, now, SHELL_CONTROL_PRESS_OUT_FLUID_MS, false);
                changed = true;
            }
        }
        changed
    }

    /// Clears all tracked hover/press state immediately.
    #[allow(dead_code)]
    pub fn clear_all(&mut self) {
        self.tracks.clear();
    }

    /// True if any control is currently mid-transition in active Fluid mode.
    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !is_fluid_active(motion) {
            return false;
        }
        self.tracks.values().any(|entry| entry.is_animating(now))
    }

    /// Drops settled idle entries (or clears everything when Fluid is inactive).
    pub fn prune_settled(&mut self, now: Instant, motion: MotionSpec) {
        if !is_fluid_active(motion) {
            self.tracks.clear();
            return;
        }
        self.tracks.retain(|_, entry| !entry.is_idle_settled(now));
    }

    #[cfg(test)]
    pub(crate) fn tracked_count(&self) -> usize {
        self.tracks.len()
    }
}

/// Visual outputs for the Fluid 180ms session-switch transcript transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SessionSwitchVisuals {
    pub opacity: f32,
    pub offset_y_px: f32,
}

/// Computes exact Motion Lab session-switch transcript visuals (`compute_session_switch_visuals`).
/// Returns static `(opacity: 1.0, offset_y_px: 0.0)` for Instant or reduced motion.
pub fn compute_session_switch_visuals(
    progress: f32,
    motion: MotionSpec,
) -> SessionSwitchVisuals {
    if !is_fluid_active(motion) {
        return SessionSwitchVisuals {
            opacity: 1.0,
            offset_y_px: 0.0,
        };
    }
    let t = progress.clamp(0.0, 1.0);
    if t >= 1.0 {
        return SessionSwitchVisuals {
            opacity: 1.0,
            offset_y_px: 0.0,
        };
    }
    SessionSwitchVisuals {
        opacity: 0.78 + 0.22 * t,
        offset_y_px: 6.0 * (1.0 - t),
    }
}

/// Interruptible session-switch tracker keyed on the active session id.
///
/// - Initial observation records the startup session without animating.
/// - Re-observing the same session is a strict no-op.
/// - Switching to a different session in Fluid mode restarts from `0.0 -> 1.0` over 180ms
///   and bumps `generation`, immediately interrupting any in-flight transition (never queues).
/// - Under Instant or reduced motion, always settles at `1.0` with no animation.
#[derive(Debug, Clone)]
pub struct SessionSwitchState {
    last_session_id: Option<String>,
    track: ScalarTrack,
    generation: u64,
}

impl Default for SessionSwitchState {
    fn default() -> Self {
        Self {
            last_session_id: None,
            track: ScalarTrack::settled(1.0),
            generation: 0,
        }
    }
}

impl SessionSwitchState {
    /// Observes the current active session id. Returns `true` if a new Fluid transition started.
    pub fn observe(&mut self, active_session_id: &str, now: Instant, motion: MotionSpec) -> bool {
        let Some(prev) = self.last_session_id.as_deref() else {
            self.last_session_id = Some(active_session_id.to_string());
            self.track.snap_to(1.0);
            return false;
        };
        if prev == active_session_id {
            if !is_fluid_active(motion) {
                self.track.snap_to(1.0);
            }
            return false;
        }
        self.last_session_id = Some(active_session_id.to_string());
        self.generation = self.generation.wrapping_add(1);
        if is_fluid_active(motion) {
            self.track
                .restart(0.0, 1.0, now, SHELL_SESSION_SWITCH_FLUID_MS, false);
            true
        } else {
            self.track.snap_to(1.0);
            false
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        is_fluid_active(motion) && self.track.is_animating(now, false)
    }

    #[allow(dead_code)]
    pub fn sample(&self, now: Instant, motion: MotionSpec) -> f32 {
        if !is_fluid_active(motion) {
            return 1.0;
        }
        self.track.sample(now, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AnimationFeel;
    use std::time::Duration;

    fn fluid_motion() -> MotionSpec {
        MotionSpec::new(AnimationFeel::Fluid, false)
    }

    fn fluid_reduced() -> MotionSpec {
        MotionSpec::new(AnimationFeel::Fluid, true)
    }

    fn instant_motion() -> MotionSpec {
        MotionSpec::new(AnimationFeel::Instant, false)
    }

    fn rgba_val(r: f32, g: f32, b: f32, a: f32) -> Rgba {
        Rgba { r, g, b, a }
    }

    #[test]
    fn fluid_hover_in_and_out_timing_and_visuals() {
        let mut reg = FluidControlRegistry::default();
        let motion = fluid_motion();
        let t0 = Instant::now();
        let base = rgba_val(0.0, 0.0, 0.0, 1.0);
        let hover = rgba_val(0.2, 0.2, 0.2, 1.0);

        assert!(!reg.is_animating(t0, motion));
        assert!(reg.set_hover("btn-a", true, t0, motion));
        assert!(reg.is_animating(t0, motion));

        // Mid hover-in (65ms < 130ms): partially enlarged, no press nudge.
        let t_mid_in = t0 + Duration::from_millis(65);
        assert!(reg.is_animating(t_mid_in, motion));
        let (vis_mid, h_mid, d_mid) = reg.visuals("btn-a", base, hover, t_mid_in, motion);
        assert!(h_mid > 0.5 && h_mid < 1.0);
        assert_eq!(d_mid, 0.0);
        assert!(vis_mid.icon_scale > 1.0 && vis_mid.icon_scale < 1.04);
        assert_eq!(vis_mid.icon_dy_px, 0.0);
        assert_eq!(vis_mid.button_opacity, 1.0);

        // Settled hover-in at 130ms: exact +4% scale, stops animating.
        let t_in_done = t0 + Duration::from_millis(SHELL_CONTROL_HOVER_IN_FLUID_MS as u64);
        assert!(!reg.is_animating(t_in_done, motion));
        let (vis_in, h_in, _) = reg.visuals("btn-a", base, hover, t_in_done, motion);
        assert_eq!(h_in, 1.0);
        assert!((vis_in.icon_scale - 1.04).abs() < 1e-5);

        // Hover-out takes 160ms and settles cleanly to rest.
        assert!(reg.set_hover("btn-a", false, t_in_done, motion));
        assert!(reg.is_animating(t_in_done + Duration::from_millis(80), motion));
        let t_out_done =
            t_in_done + Duration::from_millis(SHELL_CONTROL_HOVER_OUT_FLUID_MS as u64);
        assert!(!reg.is_animating(t_out_done, motion));
        let (vis_out, h_out, _) = reg.visuals("btn-a", base, hover, t_out_done, motion);
        assert_eq!(h_out, 0.0);
        assert_eq!(vis_out.icon_scale, 1.0);
        assert_eq!(vis_out.bg_color, base);

        // Pruning drops settled idle entries.
        reg.prune_settled(t_out_done, motion);
        assert_eq!(reg.tracked_count(), 0);
    }

    #[test]
    fn fluid_press_compression_and_smooth_release() {
        let mut reg = FluidControlRegistry::default();
        let motion = fluid_motion();
        let t0 = Instant::now();
        let base = rgba_val(0.0, 0.0, 0.0, 1.0);
        let hover = rgba_val(0.2, 0.2, 0.2, 1.0);

        reg.set_hover("btn-b", true, t0, motion);
        let t_hovered = t0 + Duration::from_millis(140);
        assert!(reg.set_press("btn-b", true, t_hovered, motion));
        assert!(reg.is_animating(t_hovered + Duration::from_millis(30), motion));

        // At 75ms press-in is settled: scale = 1.0 + 0.04 - 0.12 = 0.92, dy = 1.2, opacity = 0.86.
        let t_pressed = t_hovered + Duration::from_millis(SHELL_CONTROL_PRESS_IN_FLUID_MS as u64);
        assert!(!reg.is_animating(t_pressed, motion));
        let (vis_pressed, h, d) = reg.visuals("btn-b", base, hover, t_pressed, motion);
        assert_eq!(h, 1.0);
        assert_eq!(d, 1.0);
        assert!((vis_pressed.icon_scale - 0.92).abs() < 1e-5);
        assert!((vis_pressed.icon_dy_px - 1.2).abs() < 1e-5);
        assert!((vis_pressed.button_opacity - 0.86).abs() < 1e-5);

        // Release takes 175ms smoothly back to hovered scale 1.04.
        assert!(reg.set_press("btn-b", false, t_pressed, motion));
        let t_rel_mid = t_pressed + Duration::from_millis(60);
        assert!(reg.is_animating(t_rel_mid, motion));
        let (vis_rel_mid, _, d_mid) = reg.visuals("btn-b", base, hover, t_rel_mid, motion);
        assert!(d_mid > 0.0 && d_mid < 1.0);
        assert!(vis_rel_mid.icon_scale > 0.92 && vis_rel_mid.icon_scale < 1.04);

        let t_rel_done =
            t_pressed + Duration::from_millis(SHELL_CONTROL_PRESS_OUT_FLUID_MS as u64);
        assert!(!reg.is_animating(t_rel_done, motion));
        let (vis_rel_done, _, d_done) = reg.visuals("btn-b", base, hover, t_rel_done, motion);
        assert_eq!(d_done, 0.0);
        assert!((vis_rel_done.icon_scale - 1.04).abs() < 1e-5);
        assert_eq!(vis_rel_done.icon_dy_px, 0.0);
    }

    #[test]
    fn interrupted_hover_and_fast_sweep_never_stick_controls() {
        let mut reg = FluidControlRegistry::default();
        let motion = fluid_motion();
        let t0 = Instant::now();

        // Start hovering btn-1, interrupt mid-flight at 40ms with hover-out.
        assert!(reg.set_hover("btn-1", true, t0, motion));
        let t1 = t0 + Duration::from_millis(40);
        let (h_before, _) = reg.sample("btn-1", t1, motion);
        assert!(h_before > 0.0 && h_before < 1.0);
        assert!(reg.set_hover("btn-1", false, t1, motion));
        // Continuous reversal: sample at reversal instant starts from h_before without jump.
        let (h_at_rev, _) = reg.sample("btn-1", t1, motion);
        assert!((h_at_rev - h_before).abs() < 1e-5);

        // Fast sweep across btn-2 (pressed then dragged off) and btn-3.
        assert!(reg.set_hover("btn-2", true, t1, motion));
        assert!(reg.set_press("btn-2", true, t1 + Duration::from_millis(10), motion));
        let t2 = t1 + Duration::from_millis(25);
        // Leaving hover on btn-2 automatically releases its press too.
        assert!(reg.set_hover("btn-2", false, t2, motion));
        assert!(reg.set_hover("btn-3", true, t2, motion));
        let t3 = t2 + Duration::from_millis(20);
        assert!(reg.set_hover("btn-3", false, t3, motion));

        // After longest release duration (175ms), all buttons are completely at rest and pruned.
        let t_settled = t3 + Duration::from_millis(200);
        assert!(!reg.is_animating(t_settled, motion));
        for id in ["btn-1", "btn-2", "btn-3"] {
            assert_eq!(reg.sample(id, t_settled, motion), (0.0, 0.0));
        }
        reg.prune_settled(t_settled, motion);
        assert_eq!(reg.tracked_count(), 0);
    }

    #[test]
    fn release_all_pressed_clears_active_presses() {
        let mut reg = FluidControlRegistry::default();
        let motion = fluid_motion();
        let t0 = Instant::now();

        reg.set_press("title-btn", true, t0, motion);
        let t1 = t0 + Duration::from_millis(80);
        assert_eq!(reg.sample("title-btn", t1, motion).1, 1.0);
        assert!(reg.release_all_pressed(t1, motion));
        assert!(!reg.release_all_pressed(t1, motion));

        let t_done = t1 + Duration::from_millis(SHELL_CONTROL_PRESS_OUT_FLUID_MS as u64);
        assert_eq!(reg.sample("title-btn", t_done, motion).1, 0.0);
        assert!(!reg.is_animating(t_done, motion));
    }

    #[test]
    fn session_switch_transition_interrupts_cleanly_and_ignores_startup_and_same_session() {
        let mut state = SessionSwitchState::default();
        let motion = fluid_motion();
        let t0 = Instant::now();

        // Initial observation records startup session without animating.
        assert!(!state.observe("sess-1", t0, motion));
        assert!(!state.is_animating(t0, motion));
        assert_eq!(state.generation(), 0);
        assert_eq!(
            compute_session_switch_visuals(state.sample(t0, motion), motion),
            SessionSwitchVisuals {
                opacity: 1.0,
                offset_y_px: 0.0,
            }
        );

        // Same session is a strict no-op.
        assert!(!state.observe("sess-1", t0 + Duration::from_millis(10), motion));
        assert_eq!(state.generation(), 0);

        // Switch sess-1 -> sess-2 starts 180ms transition.
        let t1 = t0 + Duration::from_millis(20);
        assert!(state.observe("sess-2", t1, motion));
        assert_eq!(state.generation(), 1);
        assert!(state.is_animating(t1, motion));
        let start_vis = compute_session_switch_visuals(state.sample(t1, motion), motion);
        assert!((start_vis.opacity - 0.78).abs() < 1e-5);
        assert!((start_vis.offset_y_px - 6.0).abs() < 1e-5);

        // Mid-flight at 50ms: partially settled.
        let t2 = t1 + Duration::from_millis(50);
        assert!(state.is_animating(t2, motion));
        let mid_vis = compute_session_switch_visuals(state.sample(t2, motion), motion);
        assert!(mid_vis.opacity > 0.78 && mid_vis.opacity < 1.0);
        assert!(mid_vis.offset_y_px > 0.0 && mid_vis.offset_y_px < 6.0);

        // Rapid switch sess-2 -> sess-3 interrupts immediately (restarts from 0, bumps generation).
        assert!(state.observe("sess-3", t2, motion));
        assert_eq!(state.generation(), 2);
        let restart_vis = compute_session_switch_visuals(state.sample(t2, motion), motion);
        assert!((restart_vis.opacity - 0.78).abs() < 1e-5);
        assert!((restart_vis.offset_y_px - 6.0).abs() < 1e-5);

        // Settles cleanly at 180ms with zero further animation.
        let t_done = t2 + Duration::from_millis(SHELL_SESSION_SWITCH_FLUID_MS as u64);
        assert!(!state.is_animating(t_done, motion));
        assert_eq!(
            compute_session_switch_visuals(state.sample(t_done, motion), motion),
            SessionSwitchVisuals {
                opacity: 1.0,
                offset_y_px: 0.0,
            }
        );
    }

    #[test]
    fn non_fluid_and_reduced_motion_always_return_static_values() {
        let base = rgba_val(0.05, 0.05, 0.05, 1.0);
        let hover = rgba_val(0.2, 0.2, 0.2, 1.0);
        let t0 = Instant::now();

        for motion in [instant_motion(), fluid_reduced()] {
            assert!(!is_fluid_active(motion));

            let vis = compute_fluid_control_visuals(base, hover, 1.0, 1.0, motion);
            assert_eq!(
                vis,
                FluidControlVisuals {
                    bg_color: base,
                    button_opacity: 1.0,
                    icon_scale: 1.0,
                    icon_dy_px: 0.0,
                }
            );
            assert!(!vis.has_icon_transform());

            let mut reg = FluidControlRegistry::default();
            assert!(!reg.set_hover("btn", true, t0, motion));
            assert!(!reg.set_press("btn", true, t0, motion));
            assert!(!reg.is_animating(t0, motion));
            assert_eq!(reg.sample("btn", t0, motion), (0.0, 0.0));

            let sw_vis = compute_session_switch_visuals(0.0, motion);
            assert_eq!(
                sw_vis,
                SessionSwitchVisuals {
                    opacity: 1.0,
                    offset_y_px: 0.0,
                }
            );

            let mut sw = SessionSwitchState::default();
            assert!(!sw.observe("a", t0, motion));
            assert!(!sw.observe("b", t0 + Duration::from_millis(10), motion));
            assert!(!sw.is_animating(t0 + Duration::from_millis(10), motion));
            assert_eq!(sw.sample(t0 + Duration::from_millis(10), motion), 1.0);
        }
    }
}
