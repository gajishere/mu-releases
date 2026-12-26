use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    Animation, Bounds, Div, IntoElement, ParentElement as _, Pixels, Rgba, Styled, base::animation::cubic_bezier, canvas, div,
    prelude::FluentBuilder as _, px,
};

use crate::config::AnimationFeel;

/// Target frame rate cap when display-sync refresh is disabled.
pub const TARGET_60_FPS: f32 = 60.0;

/// Target frame interval for custom animation loops when running in 60 FPS mode (~16.67ms).
pub const FRAME_INTERVAL_60_FPS: Duration = Duration::from_nanos(16_666_667);

/// Shared animation refresh pacing policy for Mu and the playground.
///
/// Maps directly to `AppearanceSettings.high_refresh_120hz`:
/// - `true` => `DisplaySync` (uncapped GPUI animation / display VSync)
/// - `false` => `Fps60` (60 FPS cap via `with_max_fps(60.0)` and ~16.67ms timed redraws)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RefreshPolicy {
    /// Uncapped display-sync pacing (matches monitor refresh rate).
    #[default]
    DisplaySync,
    /// 60 FPS target cap.
    Fps60,
}

#[allow(dead_code)]
impl RefreshPolicy {
    pub const ALL: [Self; 2] = [Self::DisplaySync, Self::Fps60];

    pub const fn from_high_refresh_setting(high_refresh_120hz: bool) -> Self {
        if high_refresh_120hz {
            Self::DisplaySync
        } else {
            Self::Fps60
        }
    }

    pub const fn to_high_refresh_setting(self) -> bool {
        matches!(self, Self::DisplaySync)
    }

    pub const fn max_fps(self) -> Option<f32> {
        match self {
            Self::DisplaySync => None,
            Self::Fps60 => Some(TARGET_60_FPS),
        }
    }

    pub const fn frame_interval(self) -> Option<Duration> {
        match self {
            Self::DisplaySync => None,
            Self::Fps60 => Some(FRAME_INTERVAL_60_FPS),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::DisplaySync => "Display sync",
            Self::Fps60 => "60 FPS",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::DisplaySync => "Display",
            Self::Fps60 => "60 FPS",
        }
    }

    /// Creates a GPUI `Animation` with the shared refresh policy applied.
    pub fn animation(self, duration: Duration) -> Animation {
        self.apply_to_animation(Animation::new(duration))
    }

    /// Creates a repeating GPUI `Animation` with the shared refresh policy applied.
    pub fn repeating_animation(self, duration: Duration) -> Animation {
        self.apply_to_animation(Animation::new(duration).repeat())
    }

    /// Applies this refresh policy to an existing GPUI `Animation`.
    pub fn apply_to_animation(self, anim: Animation) -> Animation {
        match self.max_fps() {
            Some(fps) => anim.with_max_fps(fps),
            None => anim,
        }
    }
}

/// Action returned by `FramePacerState::request_frame` for custom animation loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameRedrawAction {
    /// Display-sync mode: request the next display VSync frame immediately.
    RequestDisplayFrame,
    /// 60 FPS mode: schedule a single timed redraw after `delay` with token `generation`.
    ScheduleAfter { delay: Duration, generation: u64 },
    /// 60 FPS mode: a timed redraw is already pending; coalesce into it.
    AlreadyScheduled,
}

/// Coalesced frame-pacing state for custom `window.request_animation_frame()` loops.
///
/// Guarantees:
/// - In `DisplaySync` mode, immediately requests a normal display frame and invalidates any
///   in-flight 60 FPS timer.
/// - In `Fps60` mode, coalesces multiple requests within a frame interval into a single timed
///   redraw paced to `FRAME_INTERVAL_60_FPS`.
#[derive(Debug, Clone, Default)]
pub struct FramePacerState {
    scheduled: bool,
    generation: u64,
    last_tick: Option<Instant>,
}

impl FramePacerState {
    pub fn request_frame(&mut self, policy: RefreshPolicy, now: Instant) -> FrameRedrawAction {
        match policy {
            RefreshPolicy::DisplaySync => {
                if self.scheduled {
                    self.scheduled = false;
                    self.generation = self.generation.wrapping_add(1);
                }
                self.last_tick = Some(now);
                FrameRedrawAction::RequestDisplayFrame
            }
            RefreshPolicy::Fps60 => {
                if self.scheduled {
                    return FrameRedrawAction::AlreadyScheduled;
                }
                let delay = match self.last_tick {
                    Some(last) => {
                        let elapsed = now.saturating_duration_since(last);
                        if elapsed < FRAME_INTERVAL_60_FPS {
                            FRAME_INTERVAL_60_FPS - elapsed
                        } else {
                            self.last_tick = Some(now);
                            FRAME_INTERVAL_60_FPS
                        }
                    }
                    None => {
                        self.last_tick = Some(now);
                        FRAME_INTERVAL_60_FPS
                    }
                };
                self.scheduled = true;
                self.generation = self.generation.wrapping_add(1);
                FrameRedrawAction::ScheduleAfter {
                    delay,
                    generation: self.generation,
                }
            }
        }
    }

    /// Called when a scheduled 60 FPS redraw timer fires.
    /// Returns `true` if the timer is still current and the caller should notify/redraw.
    pub fn complete_scheduled(&mut self, generation: u64, now: Instant) -> bool {
        if self.scheduled && self.generation == generation {
            self.scheduled = false;
            self.last_tick = Some(now);
            true
        } else {
            false
        }
    }

    /// Resets any pending 60 FPS timer (for example when switching back to DisplaySync live).
    pub fn reset(&mut self) {
        if self.scheduled {
            self.scheduled = false;
            self.generation = self.generation.wrapping_add(1);
        }
    }
}

/// Motion Lab Fluid popover open duration (ms).
pub const FLUID_POPOVER_OPEN_MS: u64 = 150;
/// Motion Lab Fluid popover close duration (ms).
pub const FLUID_POPOVER_CLOSE_MS: u64 = 115;
/// Motion Lab Fluid popover vertical slide travel (px).
pub const FLUID_POPOVER_SLIDE_PX: f32 = 6.0;

/// Motion Lab Fluid command palette open duration (ms).
pub const FLUID_PALETTE_OPEN_MS: u64 = 160;
/// Motion Lab Fluid command palette close duration (ms).
pub const FLUID_PALETTE_CLOSE_MS: u64 = 120;
/// Motion Lab Fluid command palette vertical slide travel (px).
pub const FLUID_PALETTE_SLIDE_PX: f32 = 8.0;

/// Motion Lab Fluid dialog open duration (ms) (`SETTINGS_OPEN_FLUID_MS`).
pub const FLUID_DIALOG_OPEN_MS: u64 = 175;
/// Motion Lab Fluid dialog close duration (ms) (`SETTINGS_CLOSE_FLUID_MS`).
pub const FLUID_DIALOG_CLOSE_MS: u64 = 135;
/// Motion Lab Fluid dialog vertical slide travel (px) (`SETTINGS_SLIDE_PX`).
pub const FLUID_DIALOG_SLIDE_PX: f32 = 8.0;

/// Easing curve shared by Fluid overlays (`cubic-bezier(0.16, 1.0, 0.3, 1.0)`),
/// matching Motion Lab's `ScalarTrack` / micro-interaction curve.
pub fn fluid_overlay_ease(t: f32) -> f32 {
    eased(t, |t| cubic_bezier(0.16, 1.0, 0.3, 1.0)(t.clamp(0.0, 1.0)))
}

/// What a theme makes of the timing above, in percent, and its easing. 100, 100 and 0 are mu's own.
static FEEL: [std::sync::atomic::AtomicU32; 3] =
    [std::sync::atomic::AtomicU32::new(100), std::sync::atomic::AtomicU32::new(100), std::sync::atomic::AtomicU32::new(0)];

pub fn set_feel(speed: f32, travel: f32, easing: &str) {
    let easing = match easing {
        "crisp" => 1,
        "gentle" => 2,
        "even" => 3,
        _ => 0,
    };
    for (slot, v) in FEEL.iter().zip([(speed * 100.) as u32, (travel * 100.) as u32, easing]) {
        slot.store(v, std::sync::atomic::Ordering::Relaxed);
    }
}

fn feel_part(i: usize) -> u32 {
    FEEL[i].load(std::sync::atomic::Ordering::Relaxed)
}

/// How long transitions take compared with mu's own timing.
pub fn speed() -> f32 {
    feel_part(0) as f32 / 100.
}

pub fn travel() -> f32 {
    feel_part(1) as f32 / 100.
}

/// A transition's duration in the theme's timing.
pub fn ms(base: u64) -> Duration {
    Duration::from_millis((base as f32 * speed()) as u64)
}

fn eased(t: f32, own: impl Fn(f32) -> f32) -> f32 {
    let t = t.clamp(0., 1.);
    match feel_part(2) {
        1 => cubic_bezier(0.1, 1.0, 0.1, 1.0)(t),
        2 => cubic_bezier(0.45, 0.05, 0.25, 1.0)(t),
        3 => t,
        _ => own(t),
    }
}

/// Less aggressive ease-out curve dedicated to 500ms Fluid pane slides
/// (`cubic-bezier(0.30, 0.18, 0.32, 1.0)`), shared by both sidebar and inspector
/// `SidebarTrack`s in both open and close directions with zero overshoot.
pub fn fluid_pane_ease(t: f32) -> f32 {
    cubic_bezier(0.30, 0.18, 0.32, 1.0)(t.clamp(0.0, 1.0))
}

/// Emil Kowalski's strong ease-out curve for UI entrances, popovers, and reveals.
/// Source: https://github.com/emilkowalski/skills/blob/main/skills/review-animations/STANDARDS.md
pub fn ease_out_ui() -> impl Fn(f32) -> f32 + 'static {
    cubic_bezier(0.23, 1.0, 0.32, 1.0)
}

/// Smooth deceleration curve for drawers and sidebars (iOS / Vaul-style).
/// Source: https://github.com/emilkowalski/skills/blob/main/skills/review-animations/STANDARDS.md
pub fn ease_drawer() -> impl Fn(f32) -> f32 + 'static {
    cubic_bezier(0.32, 0.72, 0.0, 1.0)
}

/// Strong ease-in-out curve for on-screen movement / morphing.
/// Source: https://github.com/emilkowalski/skills/blob/main/skills/review-animations/STANDARDS.md
#[allow(dead_code)]
pub fn ease_in_out_ui() -> impl Fn(f32) -> f32 + 'static {
    cubic_bezier(0.77, 0.0, 0.175, 1.0)
}

fn parse_reduced_motion_override(raw: &str) -> Option<bool> {
    let low = raw.trim().to_ascii_lowercase();
    if matches!(low.as_str(), "1" | "true" | "yes" | "on") {
        Some(true)
    } else if matches!(low.as_str(), "0" | "false" | "no" | "off") {
        Some(false)
    } else {
        None
    }
}

fn resolve_reduced_motion(env_override: Option<&str>, os_reduced: bool) -> bool {
    if let Some(overridden) = env_override.and_then(parse_reduced_motion_override) {
        return overridden;
    }
    os_reduced
}

#[cfg(target_os = "windows")]
fn query_windows_reduced_motion() -> bool {
    use core::ffi::c_void;

    // SPI_GETCLIENTAREAANIMATION queries the Windows "Show animations in Windows"
    // accessibility setting directly without spawning any subprocess.
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut c_void,
            f_win_ini: u32,
        ) -> i32;
    }

    let mut animations_enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animations_enabled as *mut i32).cast::<c_void>(),
            0,
        )
    };
    ok != 0 && animations_enabled == 0
}

#[cfg(not(target_os = "windows"))]
fn query_windows_reduced_motion() -> bool {
    false
}

/// Detects whether reduced motion is requested via environment variable (`MU_REDUCED_MOTION=1`)
/// or OS accessibility preference. Called once at startup so rendering never blocks.
pub fn detect_system_reduced_motion() -> bool {
    let env_val = std::env::var("MU_REDUCED_MOTION").ok();
    if let Some(overridden) = env_val.as_deref().and_then(parse_reduced_motion_override) {
        return overridden;
    }
    resolve_reduced_motion(None, query_windows_reduced_motion())
}

/// Centralized motion policy for Mu's interface.
///
/// Guarantees:
/// - Routine UI transitions stay strictly under 300ms.
/// - Keyboard-initiated overlays (e.g. Command Palette) stay instant.
/// - Reduced motion (OS preference or `AnimationFeel::Instant`) disables spatial travel
///   and infinite ambient pulsing loops while keeping gentle opacity transitions legible
///   (unless `Instant` is explicitly selected, which zeroes all durations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionSpec {
    feel: AnimationFeel,
    system_reduced: bool,
    refresh: RefreshPolicy,
}

impl MotionSpec {
    pub fn new(feel: AnimationFeel, system_reduced: bool) -> Self {
        Self {
            feel,
            system_reduced,
            refresh: RefreshPolicy::DisplaySync,
        }
    }

    pub fn with_refresh(mut self, refresh: RefreshPolicy) -> Self {
        self.refresh = refresh;
        self
    }

    pub fn with_high_refresh(self, high_refresh_120hz: bool) -> Self {
        self.with_refresh(RefreshPolicy::from_high_refresh_setting(high_refresh_120hz))
    }

    pub fn feel(&self) -> AnimationFeel {
        self.feel
    }

    /// True for `Fluid`, ignoring reduced motion.
    pub fn is_fluid_family(&self) -> bool {
        matches!(self.feel, AnimationFeel::Fluid)
    }

    pub fn refresh_policy(&self) -> RefreshPolicy {
        self.refresh
    }

    /// Creates a GPUI `Animation` using this spec's shared refresh policy.
    pub fn animation(&self, duration: Duration) -> Animation {
        self.refresh.animation(duration)
    }

    /// Creates a repeating GPUI `Animation` using this spec's shared refresh policy.
    pub fn repeating_animation(&self, duration: Duration) -> Animation {
        self.refresh.repeating_animation(duration)
    }

    /// True when spatial movement and continuous decorative pulses should be suppressed.
    pub fn is_reduced(&self) -> bool {
        self.system_reduced || matches!(self.feel, AnimationFeel::Instant)
    }

    /// True when ambient repeating pulses (thinking dots, live wire pulse, naming indicator)
    /// are allowed to run. Disabled under reduced motion or `Instant`.
    pub fn allow_ambient_pulse(&self) -> bool {
        !self.is_reduced()
    }

    /// Micro feedback duration (buttons, chips, subtle highlights).
    #[allow(dead_code)]
    pub fn micro_duration(&self) -> Duration {
        match self.feel {
            AnimationFeel::Instant => Duration::ZERO,
            AnimationFeel::Fluid => ms(160),
        }
    }

    /// Popover / inline banner reveal duration (< 200ms).
    /// Under system reduced motion (non-Instant), returns a brief opacity-only fade duration.
    pub fn popover_duration(&self) -> Duration {
        match self.feel {
            AnimationFeel::Instant => Duration::ZERO,
            _ if self.system_reduced => ms(110),
            AnimationFeel::Fluid => ms(180),
        }
    }

    /// Sidebar / drawer transition duration.
    pub fn drawer_duration(&self) -> Duration {
        match self.feel {
            AnimationFeel::Instant => Duration::ZERO,
            _ if self.system_reduced => Duration::ZERO,
            AnimationFeel::Fluid => ms(500),
        }
    }

    /// Deceleration curve for drawers and sidebars.
    /// Fluid uses `cubic-bezier(0.30, 0.18, 0.32, 1.0)`; other feels use `ease_drawer()`.
    pub fn drawer_ease(&self) -> impl Fn(f32) -> f32 + 'static {
        let is_fluid = self.is_fluid_family();
        let standard = ease_drawer();
        move |t: f32| {
            let t = t.clamp(0.0, 1.0);
            if is_fluid {
                eased(t, fluid_pane_ease)
            } else {
                standard(t)
            }
        }
    }

    /// Vertical travel distance (px) for subtle popover / inspector entrance.
    /// Zero under reduced motion so the reveal gracefully downgrades to opacity-only.
    pub fn reveal_offset_px(&self) -> f32 {
        if self.is_reduced() {
            0.0
        } else if self.is_fluid_family() {
            6.0 * travel()
        } else {
            4.0 * travel()
        }
    }

    /// Fluid-only anchored popover/menu open duration (150ms; 110ms opacity-only under
    /// system reduced motion; zero for Instant).
    pub fn fluid_popover_open_duration(&self) -> Duration {
        if !self.is_fluid_family() {
            return Duration::ZERO;
        }
        if self.system_reduced {
            self.popover_duration()
        } else {
            ms(FLUID_POPOVER_OPEN_MS)
        }
    }

    /// Fluid-only anchored popover/menu close duration (115ms; 110ms opacity-only under
    /// system reduced motion; zero for Instant).
    pub fn fluid_popover_close_duration(&self) -> Duration {
        if !self.is_fluid_family() {
            return Duration::ZERO;
        }
        if self.system_reduced {
            self.popover_duration()
        } else {
            ms(FLUID_POPOVER_CLOSE_MS)
        }
    }

    /// Fluid-only anchored popover/menu slide distance (6px; zero under reduced motion or
    /// non-Fluid feels).
    pub fn fluid_popover_slide_px(&self) -> f32 {
        if self.is_fluid_family() && !self.is_reduced() {
            FLUID_POPOVER_SLIDE_PX * travel()
        } else {
            0.0
        }
    }

    /// Fluid-only command palette open duration (160ms; 110ms opacity-only under
    /// system reduced motion; zero for Instant).
    pub fn fluid_palette_open_duration(&self) -> Duration {
        if !self.is_fluid_family() {
            return Duration::ZERO;
        }
        if self.system_reduced {
            self.popover_duration()
        } else {
            ms(FLUID_PALETTE_OPEN_MS)
        }
    }

    /// Fluid-only command palette close duration (120ms; 110ms opacity-only under
    /// system reduced motion; zero for Instant).
    pub fn fluid_palette_close_duration(&self) -> Duration {
        if !self.is_fluid_family() {
            return Duration::ZERO;
        }
        if self.system_reduced {
            self.popover_duration()
        } else {
            ms(FLUID_PALETTE_CLOSE_MS)
        }
    }

    /// Fluid-only command palette slide distance (8px; zero under reduced motion or
    /// non-Fluid feels).
    pub fn fluid_palette_slide_px(&self) -> f32 {
        if self.is_fluid_family() && !self.is_reduced() {
            FLUID_PALETTE_SLIDE_PX * travel()
        } else {
            0.0
        }
    }

    /// Fluid-only dialog open duration (175ms; 110ms opacity-only under
    /// system reduced motion; zero for Instant).
    pub fn fluid_dialog_open_duration(&self) -> Duration {
        if !self.is_fluid_family() {
            return Duration::ZERO;
        }
        if self.system_reduced {
            self.popover_duration()
        } else {
            ms(FLUID_DIALOG_OPEN_MS)
        }
    }

    /// Fluid-only dialog close duration (135ms; 110ms opacity-only under
    /// system reduced motion; zero for Instant).
    pub fn fluid_dialog_close_duration(&self) -> Duration {
        if !self.is_fluid_family() {
            return Duration::ZERO;
        }
        if self.system_reduced {
            self.popover_duration()
        } else {
            ms(FLUID_DIALOG_CLOSE_MS)
        }
    }

    /// Fluid-only dialog slide distance (8px; zero under reduced motion or
    /// non-Fluid feels).
    pub fn fluid_dialog_slide_px(&self) -> f32 {
        if self.is_fluid_family() && !self.is_reduced() {
            FLUID_DIALOG_SLIDE_PX * travel()
        } else {
            0.0
        }
    }
}

/// Frame-driven eased progress track for docked sidebars and drawers with smooth mid-flight
/// reversals. Progress runs continuously in `0.0..=1.0` (`0.0` = closed, `1.0` = open).
#[derive(Debug, Clone)]
pub struct SidebarTrack {
    start: Option<Instant>,
    from: f32,
    target: f32,
    duration: Duration,
}

impl Default for SidebarTrack {
    fn default() -> Self {
        Self::settled(true)
    }
}

impl SidebarTrack {
    /// Creates a settled track at `1.0` (`open = true`) or `0.0` (`open = false`).
    pub fn settled(open: bool) -> Self {
        let pos = if open { 1.0 } else { 0.0 };
        Self {
            start: None,
            from: pos,
            target: pos,
            duration: Duration::ZERO,
        }
    }

    /// Samples progress in `0.0..=1.0` at `now`.
    /// Returns exact `0.0` or `1.0` when settled or when `motion.drawer_duration()` is zero.
    pub fn sample(&self, now: Instant, motion: MotionSpec) -> f32 {
        if motion.drawer_duration().is_zero() || self.duration.is_zero() {
            return self.target;
        }
        let Some(start) = self.start else {
            return self.target;
        };
        let raw_t = (now.saturating_duration_since(start).as_secs_f32()
            / self.duration.as_secs_f32())
        .clamp(0.0, 1.0);
        if raw_t >= 1.0 {
            return self.target;
        }
        let eased = motion.drawer_ease()(raw_t);
        (self.from + (self.target - self.from) * eased).clamp(0.0, 1.0)
    }

    /// True while a non-zero-duration slide is still in progress at `now`.
    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if motion.drawer_duration().is_zero() || self.duration.is_zero() {
            return false;
        }
        self.start
            .is_some_and(|s| now.saturating_duration_since(s) < self.duration)
    }

    /// True when the track currently has an active (unsettled) slide recorded.
    pub fn is_active(&self) -> bool {
        self.start.is_some()
    }

    /// Current target state (`true` = open / `1.0`, `false` = closed / `0.0`).
    pub fn target_open(&self) -> bool {
        self.target >= 0.5
    }

    /// Synchronizes the track toward `open`, starting or reversing a slide only when the target
    /// changes, then advances and returns `(progress, animating)`.
    pub fn sync_open(&mut self, open: bool, now: Instant, motion: MotionSpec) -> (f32, bool) {
        if open != self.target_open() {
            self.set_open(open, now, motion);
        }
        self.advance(now, motion)
    }

    /// Starts or reverses a slide toward `open` from the current sampled position.
    ///
    /// Full travel uses `motion.drawer_duration()`. Mid-flight reversals scale duration by
    /// `0.45 + 0.55 * remaining_distance` for crisp turnaround without a position jump.
    /// Zero duration (`Instant` or system reduced motion) snaps immediately with no active slide.
    pub fn set_open(&mut self, open: bool, now: Instant, motion: MotionSpec) {
        let new_target = if open { 1.0 } else { 0.0 };
        let base_dur = motion.drawer_duration();
        if base_dur.is_zero() {
            self.from = new_target;
            self.target = new_target;
            self.start = None;
            self.duration = Duration::ZERO;
            return;
        }
        let current = self.sample(now, motion);
        if (new_target - current).abs() < 1e-4 {
            self.from = new_target;
            self.target = new_target;
            self.start = None;
            self.duration = Duration::ZERO;
            return;
        }
        let distance = (new_target - current).abs().clamp(0.0, 1.0);
        self.from = current;
        self.target = new_target;
        self.duration = if (1.0 - distance).abs() < 1e-6 {
            base_dur
        } else {
            let scale = 0.45 + 0.55 * f64::from(distance);
            Duration::from_secs_f64(base_dur.as_secs_f64() * scale)
        };
        self.start = Some(now);
    }

    /// Samples progress at `now` and clears the active slide once elapsed (or if zero-duration).
    /// Returns `(progress, animating)`.
    pub fn advance(&mut self, now: Instant, motion: MotionSpec) -> (f32, bool) {
        let pos = self.sample(now, motion);
        let active = self.is_animating(now, motion);
        if !active && self.start.is_some() {
            self.start = None;
            self.from = self.target;
            self.duration = Duration::ZERO;
        }
        (pos, active)
    }

    /// Immediately snaps the track to `open` (`1.0`) or closed (`0.0`) with no active animation.
    pub fn snap(&mut self, open: bool) {
        let pos = if open { 1.0 } else { 0.0 };
        self.from = pos;
        self.target = pos;
        self.start = None;
        self.duration = Duration::ZERO;
    }
}

/// Default Fluid sliding-highlight duration (ms) for list selection (matches Motion Lab).
pub const SLIDING_HIGHLIGHT_FLUID_MS: f32 = 200.0;

/// Finite, monotonic whole-pixel height track for bottom-anchored composer growth/contraction.
/// Interrupts smoothly from current sampled height and stops animating once settled.
#[derive(Debug, Clone, Copy)]
pub struct ComposerHeightTrack {
    start: Option<Instant>,
    min_height_px: f32,
    from: f32,
    target: f32,
    duration_ms: f32,
}

impl ComposerHeightTrack {
    pub const fn settled(height_px: f32) -> Self {
        Self {
            start: None,
            min_height_px: height_px,
            from: height_px,
            target: height_px,
            duration_ms: 0.0,
        }
    }

    pub fn target(&self) -> f32 {
        self.target.round()
    }

    pub fn sample(&self, now: Instant, reduced: bool) -> f32 {
        if reduced {
            return self.target.round();
        }
        let Some(start) = self.start else {
            return self.target.round();
        };
        if self.duration_ms <= 0.0 {
            return self.target.round();
        }
        let raw_t = (now.saturating_duration_since(start).as_secs_f32() * 1000.0
            / self.duration_ms)
            .clamp(0.0, 1.0);
        if raw_t >= 1.0 {
            return self.target.round();
        }
        (self.from + (self.target - self.from) * fluid_overlay_ease(raw_t)).round()
    }

    pub fn is_animating(&self, now: Instant, reduced: bool) -> bool {
        if reduced || self.duration_ms <= 0.0 {
            return false;
        }
        self.start.is_some_and(|s| {
            now.saturating_duration_since(s).as_secs_f32() * 1000.0 < self.duration_ms
        })
    }

    #[allow(dead_code)]
    pub fn is_growing(&self, now: Instant, reduced: bool) -> bool {
        self.target > self.sample(now, reduced) + 0.25
    }

    pub fn set(
        &mut self,
        new_target: f32,
        now: Instant,
        duration_ms: f32,
        reduced: bool,
    ) -> bool {
        let clamped = new_target.max(self.min_height_px).round();
        if (clamped - self.target).abs() < 0.25 {
            if (reduced || duration_ms <= 0.0) && self.start.is_some() {
                self.from = clamped;
                self.target = clamped;
                self.duration_ms = 0.0;
                self.start = None;
                return true;
            }
            return false;
        }
        let current = self.sample(now, reduced);
        if reduced || duration_ms <= 0.0 || (clamped - current).abs() < 0.25 {
            self.from = clamped;
            self.target = clamped;
            self.duration_ms = 0.0;
            self.start = None;
            return true;
        }
        self.from = current;
        self.target = clamped;
        self.duration_ms = duration_ms;
        self.start = Some(now);
        true
    }

    pub fn snap_to(&mut self, height_px: f32) {
        let clamped = height_px.max(self.min_height_px).round();
        self.from = clamped;
        self.target = clamped;
        self.duration_ms = 0.0;
        self.start = None;
    }

    #[allow(dead_code)]
    pub fn snap_to_target(&mut self) {
        self.from = self.target;
        self.duration_ms = 0.0;
        self.start = None;
    }
}

/// Measured row rectangle relative to its list container (whole pixels when sampled).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HighlightRect {
    pub x_px: f32,
    pub y_px: f32,
    pub width_px: f32,
    pub height_px: f32,
}

impl HighlightRect {
    pub const fn new(x_px: f32, y_px: f32, width_px: f32, height_px: f32) -> Self {
        Self {
            x_px,
            y_px,
            width_px,
            height_px,
        }
    }

    pub fn rounded(self) -> Self {
        Self {
            x_px: self.x_px.round(),
            y_px: self.y_px.round(),
            width_px: self.width_px.round(),
            height_px: self.height_px.round(),
        }
    }
}

/// Shared vertical sliding-highlight track for list selection (sidebar sessions and
/// inspector workspace files). Animates `y` and `height` with the expo-out curve,
/// distance-independent duration, whole-pixel rounding, smooth mid-flight retargeting,
/// Instant/reduced snap, and zero idle redraws once settled.
#[derive(Debug, Clone, Copy, Default)]
pub struct SlidingHighlightTrack {
    start: Option<Instant>,
    from: Option<HighlightRect>,
    target: Option<HighlightRect>,
    duration_ms: f32,
}

impl SlidingHighlightTrack {
    #[allow(dead_code)]
    pub fn settled(rect: HighlightRect) -> Self {
        let r = rect.rounded();
        Self {
            start: None,
            from: Some(r),
            target: Some(r),
            duration_ms: 0.0,
        }
    }

    #[allow(dead_code)]
    pub fn has_target(&self) -> bool {
        self.target.is_some()
    }

    pub fn sample(&self, now: Instant, reduced: bool) -> Option<HighlightRect> {
        let target = self.target?;
        if reduced || self.duration_ms <= 0.0 {
            return Some(target.rounded());
        }
        let Some(start) = self.start else {
            return Some(target.rounded());
        };
        let raw_t = (now.saturating_duration_since(start).as_secs_f32() * 1000.0
            / self.duration_ms)
            .clamp(0.0, 1.0);
        if raw_t >= 1.0 {
            return Some(target.rounded());
        }
        let from = self.from.unwrap_or(target);
        let e = fluid_overlay_ease(raw_t);
        Some(
            HighlightRect::new(
                from.x_px + (target.x_px - from.x_px) * e,
                from.y_px + (target.y_px - from.y_px) * e,
                from.width_px + (target.width_px - from.width_px) * e,
                from.height_px + (target.height_px - from.height_px) * e,
            )
            .rounded(),
        )
    }

    pub fn is_animating(&self, now: Instant, reduced: bool) -> bool {
        if reduced || self.duration_ms <= 0.0 {
            return false;
        }
        self.start.is_some_and(|s| {
            now.saturating_duration_since(s).as_secs_f32() * 1000.0 < self.duration_ms
        })
    }

    pub fn move_to(
        &mut self,
        new_target: HighlightRect,
        now: Instant,
        duration_ms: f32,
        reduced: bool,
    ) {
        let target = new_target.rounded();
        if self.target.is_none() {
            self.from = Some(target);
            self.target = Some(target);
            self.duration_ms = 0.0;
            self.start = None;
            return;
        }
        let current = self.sample(now, reduced).unwrap_or(target);
        let unchanged = (target.y_px - current.y_px).abs() < 0.5
            && (target.height_px - current.height_px).abs() < 0.5
            && (target.x_px - current.x_px).abs() < 0.5
            && (target.width_px - current.width_px).abs() < 0.5;
        if reduced || duration_ms <= 0.0 || unchanged {
            self.from = Some(target);
            self.target = Some(target);
            self.duration_ms = 0.0;
            self.start = None;
            return;
        }
        self.from = Some(current);
        self.target = Some(target);
        self.duration_ms = duration_ms;
        self.start = Some(now);
    }

    /// Synchronizes measured layout bounds for the currently selected row: snaps on first
    /// paint or resize while settled, and updates target in-place if mid-flight.
    pub fn sync_measured_target(
        &mut self,
        measured: HighlightRect,
        now: Instant,
        reduced: bool,
    ) {
        let measured = measured.rounded();
        if self.target.is_none() || !self.is_animating(now, reduced) {
            self.from = Some(measured);
            self.target = Some(measured);
            self.duration_ms = 0.0;
            self.start = None;
        } else {
            self.target = Some(measured);
        }
    }

    pub fn snap_to(&mut self, rect: HighlightRect) {
        let r = rect.rounded();
        self.from = Some(r);
        self.target = Some(r);
        self.duration_ms = 0.0;
        self.start = None;
    }

    #[allow(dead_code)]
    pub fn snap_to_target(&mut self) {
        if let Some(target) = self.target {
            self.from = Some(target);
        }
        self.duration_ms = 0.0;
        self.start = None;
    }

    /// Clears all stored bounds so the next measurement snaps cleanly instead of animating
    /// from stale coordinates.
    pub fn clear(&mut self) {
        self.from = None;
        self.target = None;
        self.duration_ms = 0.0;
        self.start = None;
    }
}

/// Dynamic-list sliding-highlight coordinator for variable-length, scrollable, filterable lists.
///
/// Measures only the scrolled content container and the currently selected row via
/// [`bounds_capture_canvas`]. Returns `None` before the first measurement or when the selected
/// row is missing/filtered/collapsed so callers fall back to the row's own selected style or
/// clear cleanly without animating from stale bounds.
#[derive(Debug, Clone)]
pub struct DynamicHighlightState<K> {
    track: SlidingHighlightTrack,
    active_key: Option<K>,
    pending_move: bool,
    pending_misses: u8,
    container: Rc<Cell<Option<Bounds<Pixels>>>>,
    active_row: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl<K> Default for DynamicHighlightState<K> {
    fn default() -> Self {
        Self {
            track: SlidingHighlightTrack::default(),
            active_key: None,
            pending_move: false,
            pending_misses: 0,
            container: Rc::new(Cell::new(None)),
            active_row: Rc::new(Cell::new(None)),
        }
    }
}

impl<K: PartialEq + Clone> DynamicHighlightState<K> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn container_cell(&self) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        self.container.clone()
    }

    pub fn active_row_cell(&self) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        self.active_row.clone()
    }

    fn measured_active_rect(&self) -> Option<HighlightRect> {
        let container = self.container.get()?;
        let row = self.active_row.get()?;
        Some(HighlightRect::new(
            f32::from(row.origin.x - container.origin.x),
            f32::from(row.origin.y - container.origin.y),
            f32::from(row.size.width),
            f32::from(row.size.height),
        ))
    }

    /// Clears selection and measured row bounds so a subsequent selection snaps cleanly.
    pub fn clear(&mut self) {
        self.track.clear();
        self.active_key = None;
        self.pending_move = false;
        self.pending_misses = 0;
        self.active_row.set(None);
    }

    /// Synchronizes the current visible selected key and samples the highlight rectangle
    /// relative to the scrolled content container.
    ///
    /// Pass `None` when no row is selected or the selected row is hidden/filtered/removed.
    pub fn sync_and_sample(
        &mut self,
        selected_key: Option<&K>,
        now: Instant,
        motion: MotionSpec,
    ) -> Option<HighlightRect> {
        let Some(key) = selected_key else {
            self.clear();
            return None;
        };

        let snap = !motion.is_fluid_family() || motion.is_reduced();

        if self.active_key.as_ref() != Some(key) {
            let had_prev = self.active_key.is_some();
            let prev_rect = self
                .track
                .sample(now, snap)
                .or_else(|| self.measured_active_rect());
            self.active_key = Some(key.clone());
            self.active_row.set(None);

            if snap || !had_prev {
                self.track.clear();
                self.pending_move = false;
                return None;
            }

            if let Some(from_rect) = prev_rect {
                self.track.snap_to(from_rect);
                self.pending_move = true;
                self.pending_misses = 0;
                return self.track.sample(now, false);
            } else {
                self.track.clear();
                self.pending_move = false;
                self.pending_misses = 0;
                return None;
            }
        }

        let measured = self.measured_active_rect();
        if self.pending_move {
            if let Some(target) = measured {
                self.pending_move = false;
                self.pending_misses = 0;
                self.track
                    .move_to(target, now, SLIDING_HIGHLIGHT_FLUID_MS, snap);
            } else if snap || self.pending_misses >= 2 {
                self.pending_move = false;
                self.pending_misses = 0;
                self.track.clear();
                return None;
            } else {
                self.pending_misses = self.pending_misses.saturating_add(1);
            }
        } else if let Some(target) = measured {
            self.track.sync_measured_target(target, now, snap);
        }

        self.track.sample(now, snap)
    }

    /// True when another animation frame is needed (either awaiting the newly selected row's
    /// prepaint measurement or actively gliding). Always `false` for Instant/reduced motion.
    pub fn needs_frame(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return false;
        }
        self.pending_move || self.track.is_animating(now, false)
    }

    #[cfg(test)]
    fn set_test_bounds(&self, container: Bounds<Pixels>, row: Option<Bounds<Pixels>>) {
        self.container.set(Some(container));
        self.active_row.set(row);
    }
}

/// Zero-paint `canvas` overlay that captures its parent's laid-out `Bounds<Pixels>` during prepaint.
pub fn bounds_capture_canvas(
    cell: Rc<Cell<Option<Bounds<Pixels>>>>,
) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            cell.set(Some(bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// Renders the shared sliding selection highlight behind list rows.
pub fn render_sliding_highlight(
    rect: HighlightRect,
    bg_color: Rgba,
    border_color: Option<Rgba>,
    accent_bar_color: Rgba,
    radius_px: f32,
) -> Div {
    let r = rect.rounded();
    let bar_inset_y = (r.height_px * 0.16).clamp(4.0, 7.0).round();
    div()
        .absolute()
        .left(px(r.x_px))
        .top(px(r.y_px))
        .w(px(r.width_px))
        .h(px(r.height_px))
        .rounded(px(radius_px))
        .bg(bg_color)
        .when_some(border_color, |d, bc| d.border_1().border_color(bc))
        .map(|d| match crate::ui::theme::marker().as_deref() {
            Some("fill") => d,
            Some("outline") => d.border_1().border_color(accent_bar_color),
            Some("dot") => {
                d.child(div().absolute().left(px(3.)).top(px((r.height_px - 5.) / 2.)).size(px(5.)).rounded_full().bg(accent_bar_color))
            }
            _ => d.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(bar_inset_y))
                    .bottom(px(bar_inset_y))
                    .w(px(2.5))
                    .rounded_r(px(2.))
                    .bg(accent_bar_color),
            ),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_disables_all_motion_and_pulses() {
        let m = MotionSpec::new(AnimationFeel::Instant, false);
        assert!(m.is_reduced());
        assert!(!m.allow_ambient_pulse());
        assert!(m.micro_duration().is_zero());
        assert!(m.popover_duration().is_zero());
        assert!(m.drawer_duration().is_zero());
        assert_eq!(m.reveal_offset_px(), 0.0);
    }

    #[test]
    fn system_reduced_motion_drops_spatial_travel_and_pulses_but_keeps_gentle_fade() {
        let m = MotionSpec::new(AnimationFeel::Fluid, true);
        assert!(m.is_reduced());
        assert!(!m.allow_ambient_pulse());
        assert_eq!(m.reveal_offset_px(), 0.0);
        assert!(m.drawer_duration().is_zero());
        assert!(m.popover_duration().as_millis() > 0 && m.popover_duration().as_millis() <= 150);
    }

    #[test]
    fn reduced_motion_env_override_takes_precedence_over_os_preference() {
        for truthy in ["1", "true", "TRUE", " yes ", "On"] {
            assert!(resolve_reduced_motion(Some(truthy), false));
            assert!(resolve_reduced_motion(Some(truthy), true));
        }
        for falsy in ["0", "false", "FALSE", " no ", "Off"] {
            assert!(!resolve_reduced_motion(Some(falsy), true));
            assert!(!resolve_reduced_motion(Some(falsy), false));
        }
        for unknown in ["", "   ", "maybe", "2"] {
            assert!(!resolve_reduced_motion(Some(unknown), false));
            assert!(resolve_reduced_motion(Some(unknown), true));
        }
        assert!(!resolve_reduced_motion(None, false));
        assert!(resolve_reduced_motion(None, true));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_spi_client_area_animation_query_succeeds_without_spawning() {
        // Exercises the real user32 SPI_GETCLIENTAREAANIMATION FFI call.
        let _ = query_windows_reduced_motion();
    }

    #[test]
    fn refresh_policy_maps_high_refresh_setting_to_display_sync_vs_60fps() {
        let display = RefreshPolicy::from_high_refresh_setting(true);
        assert_eq!(display, RefreshPolicy::DisplaySync);
        assert!(display.to_high_refresh_setting());
        assert_eq!(display.max_fps(), None);
        assert_eq!(display.frame_interval(), None);
        assert_eq!(display.label(), "Display sync");

        let fps60 = RefreshPolicy::from_high_refresh_setting(false);
        assert_eq!(fps60, RefreshPolicy::Fps60);
        assert!(!fps60.to_high_refresh_setting());
        assert_eq!(fps60.max_fps(), Some(60.0));
        assert_eq!(fps60.frame_interval(), Some(FRAME_INTERVAL_60_FPS));
        assert_eq!(fps60.label(), "60 FPS");
    }

    #[test]
    fn motion_spec_refresh_policy_preserves_durations_and_reduced_motion() {
        let display = MotionSpec::new(AnimationFeel::Fluid, false).with_high_refresh(true);
        let fps60 = MotionSpec::new(AnimationFeel::Fluid, false).with_high_refresh(false);
        assert_eq!(display.refresh_policy(), RefreshPolicy::DisplaySync);
        assert_eq!(fps60.refresh_policy(), RefreshPolicy::Fps60);
        assert_eq!(display.popover_duration(), fps60.popover_duration());
        assert_eq!(display.drawer_duration(), fps60.drawer_duration());
        assert_eq!(display.micro_duration(), fps60.micro_duration());

        let reduced_60 = MotionSpec::new(AnimationFeel::Fluid, true).with_high_refresh(false);
        assert!(reduced_60.is_reduced());
        assert!(!reduced_60.allow_ambient_pulse());
        assert_eq!(reduced_60.refresh_policy(), RefreshPolicy::Fps60);

        // Smoke-test GPUI Animation construction in both modes (one-shot and repeating).
        let _ = display.animation(Duration::from_millis(200));
        let _ = display.repeating_animation(Duration::from_millis(950));
        let _ = fps60.animation(Duration::from_millis(200));
        let _ = fps60.repeating_animation(Duration::from_millis(950));
    }

    #[test]
    fn frame_pacer_coalesces_60fps_requests_and_switches_live_to_display_sync() {
        let mut pacer = FramePacerState::default();
        let t0 = Instant::now();

        // First request in 60 FPS mode schedules a single timed redraw.
        let gen1 = match pacer.request_frame(RefreshPolicy::Fps60, t0) {
            FrameRedrawAction::ScheduleAfter { delay, generation } => {
                assert_eq!(delay, FRAME_INTERVAL_60_FPS);
                generation
            }
            other => panic!("expected ScheduleAfter, got {other:?}"),
        };

        // Subsequent requests before the timer fires coalesce without scheduling another timer.
        assert_eq!(
            pacer.request_frame(RefreshPolicy::Fps60, t0 + Duration::from_millis(4)),
            FrameRedrawAction::AlreadyScheduled
        );

        // Stale generation is ignored; current generation completes and allows the next tick.
        assert!(!pacer.complete_scheduled(gen1.wrapping_add(1), t0 + Duration::from_millis(17)));
        assert!(pacer.complete_scheduled(gen1, t0 + Duration::from_millis(17)));
        assert!(!pacer.complete_scheduled(gen1, t0 + Duration::from_millis(18)));

        // Request arriving 3ms after the last tick paces the remaining interval (~13.67ms).
        let gen2 = match pacer.request_frame(RefreshPolicy::Fps60, t0 + Duration::from_millis(20)) {
            FrameRedrawAction::ScheduleAfter { delay, generation } => {
                assert_eq!(delay, FRAME_INTERVAL_60_FPS - Duration::from_millis(3));
                generation
            }
            other => panic!("expected ScheduleAfter, got {other:?}"),
        };

        // Switching live to DisplaySync invalidates the pending 60 FPS timer immediately.
        assert_eq!(
            pacer.request_frame(RefreshPolicy::DisplaySync, t0 + Duration::from_millis(21)),
            FrameRedrawAction::RequestDisplayFrame
        );
        assert!(!pacer.complete_scheduled(gen2, t0 + Duration::from_millis(34)));
    }

    #[test]
    fn fluid_motion_spec_and_drawer_ease() {
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        assert!(!fluid.is_reduced());
        assert!(fluid.allow_ambient_pulse());
        assert_eq!(fluid.drawer_duration(), Duration::from_millis(500));
        assert_eq!(fluid.popover_duration(), Duration::from_millis(180));
        assert_eq!(fluid.micro_duration(), Duration::from_millis(160));
        assert_eq!(fluid.reveal_offset_px(), 6.0);

        let fluid_ease = fluid.drawer_ease();
        assert!((fluid_ease(0.0) - 0.0).abs() < 1e-5);
        assert!((fluid_ease(1.0) - 1.0).abs() < 1e-5);
        // 500ms Fluid pane curve cubic-bezier(0.30, 0.18, 0.32, 1.0) is gentler than
        // fluid_overlay_ease (0.16, 1.0, 0.3, 1.0) with zero overshoot.
        assert!(
            (0.70..=0.85).contains(&fluid_ease(0.5)),
            "expected Fluid pane curve in 0.70..=0.85 at t=0.5, got {}",
            fluid_ease(0.5)
        );
        assert!(
            fluid_ease(0.5) < fluid_overlay_ease(0.5),
            "pane curve should be gentler than micro/overlay curve at t=0.5"
        );
        assert!(
            fluid_overlay_ease(0.5) > 0.9,
            "unrelated overlay/micro curve must remain expo-out (> 0.9 at t=0.5), got {}",
            fluid_overlay_ease(0.5)
        );

        let instant_ease = MotionSpec::new(AnimationFeel::Instant, false).drawer_ease();
        assert!((instant_ease(0.0) - 0.0).abs() < 1e-5);
        assert!((instant_ease(1.0) - 1.0).abs() < 1e-5);

        let reduced = MotionSpec::new(AnimationFeel::Fluid, true);
        assert!(reduced.is_reduced());
        assert!(!reduced.allow_ambient_pulse());
        assert!(reduced.drawer_duration().is_zero());
        assert_eq!(reduced.popover_duration(), Duration::from_millis(110));
        assert_eq!(reduced.reveal_offset_px(), 0.0);

        // Motion Lab Fluid overlay timings & slide distances.
        assert_eq!(fluid.fluid_popover_open_duration(), Duration::from_millis(150));
        assert_eq!(fluid.fluid_popover_close_duration(), Duration::from_millis(115));
        assert_eq!(fluid.fluid_popover_slide_px(), 6.0);
        assert_eq!(fluid.fluid_palette_open_duration(), Duration::from_millis(160));
        assert_eq!(fluid.fluid_palette_close_duration(), Duration::from_millis(120));
        assert_eq!(fluid.fluid_palette_slide_px(), 8.0);
        assert_eq!(fluid.fluid_dialog_open_duration(), Duration::from_millis(175));
        assert_eq!(fluid.fluid_dialog_close_duration(), Duration::from_millis(135));
        assert_eq!(fluid.fluid_dialog_slide_px(), 8.0);

        // Fluid + system reduced motion downgrades to opacity-only fade with zero travel.
        assert_eq!(reduced.fluid_popover_open_duration(), Duration::from_millis(110));
        assert_eq!(reduced.fluid_popover_close_duration(), Duration::from_millis(110));
        assert_eq!(reduced.fluid_popover_slide_px(), 0.0);
        assert_eq!(reduced.fluid_palette_open_duration(), Duration::from_millis(110));
        assert_eq!(reduced.fluid_palette_close_duration(), Duration::from_millis(110));
        assert_eq!(reduced.fluid_palette_slide_px(), 0.0);
        assert_eq!(reduced.fluid_dialog_open_duration(), Duration::from_millis(110));
        assert_eq!(reduced.fluid_dialog_close_duration(), Duration::from_millis(110));
        assert_eq!(reduced.fluid_dialog_slide_px(), 0.0);

        // Non-Fluid feels return zero for all Fluid overlay helpers.
        for feel in [AnimationFeel::Instant] {
            let m = MotionSpec::new(feel, false);
            assert!(m.fluid_popover_open_duration().is_zero());
            assert!(m.fluid_popover_close_duration().is_zero());
            assert_eq!(m.fluid_popover_slide_px(), 0.0);
            assert!(m.fluid_palette_open_duration().is_zero());
            assert!(m.fluid_palette_close_duration().is_zero());
            assert_eq!(m.fluid_palette_slide_px(), 0.0);
            assert!(m.fluid_dialog_open_duration().is_zero());
            assert!(m.fluid_dialog_close_duration().is_zero());
            assert_eq!(m.fluid_dialog_slide_px(), 0.0);
        }
    }

    #[test]
    fn sidebar_track_opens_closes_and_settles_at_exact_endpoints() {
        let t0 = Instant::now();
        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let dur = motion.drawer_duration();

        // Close from settled open (1.0 -> 0.0)
        let mut track = SidebarTrack::settled(true);
        assert_eq!(track.sample(t0, motion), 1.0);
        assert!(!track.is_animating(t0, motion));
        assert!(!track.is_active());

        track.set_open(false, t0, motion);
        assert!(track.is_animating(t0, motion));
        assert!(track.is_active());
        assert!((track.sample(t0, motion) - 1.0).abs() < 1e-5);

        let mid = track.sample(t0 + dur / 2, motion);
        assert!(mid > 0.0 && mid < 1.0, "mid close should be in (0, 1), got {mid}");

        let (end_pos, still_animating) = track.advance(t0 + dur, motion);
        assert_eq!(end_pos, 0.0);
        assert!(!still_animating);
        assert!(!track.is_active());

        // Open from settled closed (0.0 -> 1.0)
        let t1 = t0 + dur + Duration::from_millis(50);
        track.set_open(true, t1, motion);
        assert!(track.is_animating(t1, motion));
        assert!((track.sample(t1, motion) - 0.0).abs() < 1e-5);

        let mid_open = track.sample(t1 + dur / 2, motion);
        assert!(
            mid_open > 0.0 && mid_open < 1.0,
            "mid open should be in (0, 1), got {mid_open}"
        );

        let (end_open, still_animating_open) = track.advance(t1 + dur, motion);
        assert_eq!(end_open, 1.0);
        assert!(!still_animating_open);
        assert!(!track.is_active());
    }

    #[test]
    fn sidebar_track_fluid_samples_and_reversal_match_main_formula_exactly() {
        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let ease = motion.drawer_ease();
        let base_dur = motion.drawer_duration();
        let t0 = Instant::now();

        let expected_curve = |from: f32, target: f32, elapsed: Duration, dur: Duration| -> f32 {
            let raw_t = (elapsed.as_secs_f32() / dur.as_secs_f32()).clamp(0.0, 1.0);
            if raw_t >= 1.0 {
                return target;
            }
            (from + (target - from) * ease(raw_t)).clamp(0.0, 1.0)
        };

        let mut track = SidebarTrack::settled(false);
        track.set_open(true, t0, motion);
        for ms in [0_u64, 50, 100, 250, 400, 500] {
            let elapsed = Duration::from_millis(ms);
            let actual = track.sample(t0 + elapsed, motion);
            let expected = expected_curve(0.0, 1.0, elapsed, base_dur);
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "Fluid sample drifted at {ms} ms: actual={actual}, expected={expected}"
            );
        }

        // Reversal at 120 ms (from 0 -> 1, reverse to 0)
        let mut rev_track = SidebarTrack::settled(false);
        rev_track.set_open(true, t0, motion);
        let t_rev = t0 + Duration::from_millis(120);
        let from_rev = expected_curve(0.0, 1.0, Duration::from_millis(120), base_dur);
        assert_eq!(rev_track.sample(t_rev, motion).to_bits(), from_rev.to_bits());

        rev_track.set_open(false, t_rev, motion);
        let dist = (0.0 - from_rev).abs().clamp(0.0, 1.0);
        let rev_dur = Duration::from_secs_f64(
            base_dur.as_secs_f64() * (0.45 + 0.55 * f64::from(dist)),
        );
        for ms in [0_u64, 40, 100, 200, 300, 500] {
            let elapsed = Duration::from_millis(ms);
            let actual = rev_track.sample(t_rev + elapsed, motion);
            let expected = expected_curve(from_rev, 0.0, elapsed, rev_dur);
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "Fluid reversal sample drifted at +{ms} ms: actual={actual}, expected={expected}"
            );
        }
    }

    #[test]
    fn sidebar_track_midflight_reversal_is_continuous_with_scaled_duration() {
        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut track = SidebarTrack::settled(true);

        // Start closing (500ms Fluid)
        track.set_open(false, t0, motion);
        let t_rev = t0 + Duration::from_millis(80);
        let pos_before = track.sample(t_rev, motion);
        assert!(pos_before > 0.05 && pos_before < 0.95);

        // Reverse back to open mid-flight
        track.set_open(true, t_rev, motion);
        let pos_after = track.sample(t_rev, motion);
        assert!(
            (pos_after - pos_before).abs() < 1e-6,
            "reversal must not jump: before={pos_before}, after={pos_after}"
        );
        assert!(track.is_animating(t_rev, motion));

        // Duration scales by 0.45 + 0.55 * remaining_distance
        let remaining = (1.0 - pos_before).clamp(0.0, 1.0);
        let expected_ms = 500.0 * (0.45 + 0.55 * remaining);
        let almost_done = t_rev + Duration::from_secs_f32((expected_ms - 5.0) / 1000.0);
        assert!(track.is_animating(almost_done, motion));

        let done = t_rev + Duration::from_secs_f32((expected_ms + 5.0) / 1000.0);
        let (final_pos, active) = track.advance(done, motion);
        assert_eq!(final_pos, 1.0);
        assert!(!active);
        assert!(!track.is_active());
    }

    #[test]
    fn sidebar_track_zero_duration_snaps_without_animating() {
        let t0 = Instant::now();
        for motion in [
            MotionSpec::new(AnimationFeel::Instant, false),
            MotionSpec::new(AnimationFeel::Fluid, true),
        ] {
            assert!(motion.drawer_duration().is_zero());
            let mut track = SidebarTrack::settled(true);
            track.set_open(false, t0, motion);
            assert!(!track.is_animating(t0, motion));
            assert!(!track.is_active());
            assert_eq!(track.sample(t0, motion), 0.0);

            track.set_open(true, t0 + Duration::from_millis(10), motion);
            assert!(!track.is_animating(t0 + Duration::from_millis(10), motion));
            assert!(!track.is_active());
            assert_eq!(track.sample(t0 + Duration::from_millis(10), motion), 1.0);
        }
    }

    #[test]
    fn composer_height_track_glides_whole_pixels_and_snaps_when_reduced() {
        let t0 = Instant::now();
        let mut track = ComposerHeightTrack::settled(48.0);
        assert_eq!(track.sample(t0, false), 48.0);
        assert!(!track.is_animating(t0, false));

        assert!(track.set(108.0, t0, 220.0, false));
        assert!(track.is_animating(t0, false));
        let mut prev = track.sample(t0, false);
        assert_eq!(prev, 48.0);
        for ms in (10..=220).step_by(10) {
            let h = track.sample(t0 + Duration::from_millis(ms), false);
            assert_eq!(h.fract(), 0.0, "height must stay on whole pixels");
            assert!(h >= prev, "height must grow monotonically: {prev} -> {h}");
            prev = h;
        }
        assert_eq!(prev, 108.0);
        assert!(!track.is_animating(t0 + Duration::from_millis(220), false));

        // Reduced motion snaps immediately.
        let mut reduced = ComposerHeightTrack::settled(48.0);
        assert!(reduced.set(108.0, t0, 220.0, true));
        assert_eq!(reduced.sample(t0, true), 108.0);
        assert!(!reduced.is_animating(t0, true));
    }

    #[test]
    fn sliding_highlight_track_slides_monotonically_retargets_and_snaps_reduced() {
        let t0 = Instant::now();
        let row_a = HighlightRect::new(10.0, 26.0, 220.0, 44.0);
        let row_b = HighlightRect::new(10.0, 102.0, 220.0, 44.0);
        let row_c = HighlightRect::new(10.0, 184.0, 220.0, 46.0);

        let mut track = SlidingHighlightTrack::settled(row_a);
        assert!(!track.is_animating(t0, false));
        assert_eq!(track.sample(t0, false), Some(row_a));

        track.move_to(row_c, t0, SLIDING_HIGHLIGHT_FLUID_MS, false);
        assert!(track.is_animating(t0, false));
        let mut prev_y = track.sample(t0, false).unwrap().y_px;
        assert_eq!(prev_y, row_a.y_px);
        for ms in (8..=220).step_by(8) {
            let r = track
                .sample(t0 + Duration::from_millis(ms), false)
                .unwrap();
            assert_eq!(r.y_px.fract(), 0.0);
            assert_eq!(r.height_px.fract(), 0.0);
            assert!(r.y_px >= prev_y);
            prev_y = r.y_px;
        }
        let t_settled = t0 + Duration::from_millis(SLIDING_HIGHLIGHT_FLUID_MS as u64 + 10);
        assert_eq!(track.sample(t_settled, false), Some(row_c));
        assert!(!track.is_animating(t_settled, false));

        // Mid-flight retarget A -> C -> B preserves continuity.
        let mut retarget = SlidingHighlightTrack::settled(row_a);
        retarget.move_to(row_c, t0, SLIDING_HIGHLIGHT_FLUID_MS, false);
        let t_mid = t0 + Duration::from_millis(40);
        let mid_y = retarget.sample(t_mid, false).unwrap().y_px;
        assert!(mid_y > row_a.y_px && mid_y < row_c.y_px);
        retarget.move_to(row_b, t_mid, SLIDING_HIGHLIGHT_FLUID_MS, false);
        assert_eq!(retarget.sample(t_mid, false).unwrap().y_px, mid_y);
        let t_done = t_mid + Duration::from_millis(SLIDING_HIGHLIGHT_FLUID_MS as u64 + 10);
        assert_eq!(retarget.sample(t_done, false), Some(row_b));
        assert!(!retarget.is_animating(t_done, false));

        // Reduced motion snaps immediately.
        let mut reduced = SlidingHighlightTrack::settled(row_a);
        reduced.move_to(row_c, t0, SLIDING_HIGHLIGHT_FLUID_MS, true);
        assert_eq!(reduced.sample(t0, true), Some(row_c));
        assert!(!reduced.is_animating(t0, true));
    }

    #[test]
    fn dynamic_highlight_slides_on_select_snaps_when_missing_or_instant() {
        use gpui_kit::{point, size};

        let t0 = Instant::now();
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let instant = MotionSpec::new(AnimationFeel::Instant, false);
        let reduced = MotionSpec::new(AnimationFeel::Fluid, true);

        let container = Bounds::new(point(px(0.), px(100.)), size(px(240.), px(600.)));
        let row_a_bounds = Bounds::new(point(px(8.), px(120.)), size(px(224.), px(44.)));
        let row_b_bounds = Bounds::new(point(px(8.), px(220.)), size(px(224.), px(44.)));
        let rect_a = HighlightRect::new(8.0, 20.0, 224.0, 44.0);
        let rect_b = HighlightRect::new(8.0, 120.0, 224.0, 44.0);

        let motion = fluid;
        let mut state = DynamicHighlightState::<String>::new();
        let a = "a".to_string();
        let b = "b".to_string();

        // Before first measurement: returns None so row draws its own fallback selected style.
        assert_eq!(state.sync_and_sample(Some(&a), t0, motion), None);
        assert!(!state.needs_frame(t0, motion));

        // First prepaint measures row A.
        state.set_test_bounds(container, Some(row_a_bounds));
        assert_eq!(state.sync_and_sample(Some(&a), t0, motion), Some(rect_a));

        // Select B: holds at A for the layout frame and requests a frame.
        assert_eq!(state.sync_and_sample(Some(&b), t0, motion), Some(rect_a));
        assert!(state.needs_frame(t0, motion));

        // Prepaint measures row B -> begins 200ms glide from A to B.
        state.set_test_bounds(container, Some(row_b_bounds));
        let t_start = t0 + Duration::from_millis(8);
        assert_eq!(state.sync_and_sample(Some(&b), t_start, motion), Some(rect_a));
        assert!(state.needs_frame(t_start, motion));

        let t_mid = t_start + Duration::from_millis(60);
        let mid = state.sync_and_sample(Some(&b), t_mid, motion).unwrap();
        assert!(mid.y_px > rect_a.y_px && mid.y_px < rect_b.y_px);

        let t_done = t_start + Duration::from_millis(210);
        assert_eq!(state.sync_and_sample(Some(&b), t_done, motion), Some(rect_b));
        assert!(!state.needs_frame(t_done, motion));

        // Selected row removed/filtered out -> clears immediately; re-appearing snaps (no stale glide).
        assert_eq!(state.sync_and_sample(None, t_done, motion), None);
        assert!(!state.needs_frame(t_done, motion));
        assert_eq!(state.sync_and_sample(Some(&a), t_done, motion), None);
        state.set_test_bounds(container, Some(row_a_bounds));
        assert_eq!(state.sync_and_sample(Some(&a), t_done, motion), Some(rect_a));
        assert!(!state.needs_frame(t_done, motion));

        // Instant and reduced motion never animate or request frames.
        for motion in [instant, reduced] {
            let mut state = DynamicHighlightState::<String>::new();
            let a = "a".to_string();
            let b = "b".to_string();
            assert_eq!(state.sync_and_sample(Some(&a), t0, motion), None);
            state.set_test_bounds(container, Some(row_a_bounds));
            assert_eq!(state.sync_and_sample(Some(&a), t0, motion), Some(rect_a));
            // Switching to B clears immediately (fallback to B's own style), never holds on A.
            assert_eq!(state.sync_and_sample(Some(&b), t0, motion), None);
            assert!(!state.needs_frame(t0, motion));
            state.set_test_bounds(container, Some(row_b_bounds));
            assert_eq!(state.sync_and_sample(Some(&b), t0, motion), Some(rect_b));
            assert!(!state.needs_frame(t0, motion));
        }
    }
}
