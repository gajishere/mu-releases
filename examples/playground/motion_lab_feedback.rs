//! Full-window Motion Lab settings dialog, smoothly stacked toasts, and replayable startup reveal.
//! Purely local in-memory preferences and feedback — never touches production config or external services.

use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, BoxShadow, Context, Div, ElementId, InteractiveElement as _, IntoElement, Keystroke,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled,
    Transformation, Window,
    component::{StyledExt as _, tooltip::Tooltip},
    deferred, div, point, prelude::FluentBuilder as _, px, radians, rgba, size, svg,
};

use super::{
    CHAT_CONTENT_MAX_WIDTH_PX, NARROW_BREAKPOINT_PX, ScalarTrack, ShellMotionMode,
    compute_shell_control_visuals, fluid_sidebar_ease, lerp_rgba,
};
use crate::motion_lab_popovers::{
    OverlayTransitionVisuals, compute_overlay_shadow, compute_overlay_visuals,
};
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{BadgeTone, kbd_chip, status_badge};
use crate::{PalettePriorFocus, PlaygroundApp, accent_label_ink};

pub(crate) const SETTINGS_OPEN_FLUID_MS: f32 = 175.0;
pub(crate) const SETTINGS_CLOSE_FLUID_MS: f32 = 135.0;
pub(crate) const SETTINGS_SLIDE_PX: f32 = 8.0;
pub(crate) const SETTINGS_TOGGLE_FLUID_MS: f32 = 150.0;
const SETTINGS_TOGGLE_THUMB_TRAVEL_PX: f32 = 15.0;
pub(crate) const SETTINGS_DIALOG_WIDTH_PX: f32 = 368.0;
pub(crate) const SETTINGS_FOCUS_ROW_COUNT: usize = 6;

pub(crate) const TOAST_ENTER_FLUID_MS: f32 = 180.0;
pub(crate) const TOAST_EXIT_FLUID_MS: f32 = 140.0;
pub(crate) const TOAST_REFLOW_FLUID_MS: f32 = 175.0;
pub(crate) const TOAST_CARD_HEIGHT_PX: f32 = 58.0;
pub(crate) const TOAST_GAP_PX: f32 = 8.0;
pub(crate) const TOAST_SLOT_STEP_PX: f32 = TOAST_CARD_HEIGHT_PX + TOAST_GAP_PX;
pub(crate) const TOAST_MAX_VISIBLE: usize = 4;
pub(crate) const TOAST_WIDTH_PX: f32 = 304.0;

pub(crate) const STARTUP_SURFACE_TOP_OFFSET_PX: f32 = 42.0;
pub(crate) const STARTUP_SKELETON_ENTER_MS: f32 = 120.0;
pub(crate) const STARTUP_LOADING_END_MS: f32 = 440.0;
pub(crate) const STARTUP_SKELETON_FADE_END_MS: f32 = 620.0;
pub(crate) const STARTUP_REVEAL_START_MS: f32 = 640.0;
pub(crate) const STARTUP_REVEAL_FLUID_MS: f32 = 920.0;

const TRIGGER_HOVER_IN_MS: f32 = 130.0;
const TRIGGER_HOVER_OUT_MS: f32 = 160.0;
const TRIGGER_PRESS_IN_MS: f32 = 75.0;
const TRIGGER_PRESS_OUT_MS: f32 = 175.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ToastDurationPreset {
    Short,
    #[default]
    Standard,
    Long,
}

impl ToastDurationPreset {
    pub(crate) const ALL: [Self; 3] = [Self::Short, Self::Standard, Self::Long];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Short => "2.6s",
            Self::Standard => "4.2s",
            Self::Long => "6.5s",
        }
    }

    pub(crate) fn duration_ms(self) -> u64 {
        match self {
            Self::Short => 2600,
            Self::Standard => 4200,
            Self::Long => 6500,
        }
    }

    pub(crate) fn duration(self) -> Duration {
        Duration::from_millis(self.duration_ms())
    }

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Short => 0,
            Self::Standard => 1,
            Self::Long => 2,
        }
    }

    pub(crate) fn step(self, delta: isize) -> Self {
        let idx = Self::ALL
            .iter()
            .position(|&p| p == self)
            .unwrap_or(1) as isize;
        let next = (idx + delta).rem_euclid(Self::ALL.len() as isize) as usize;
        Self::ALL[next]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShellFeedbackPrefs {
    pub(crate) show_completion_toasts: bool,
    pub(crate) toast_duration: ToastDurationPreset,
    pub(crate) startup_reveal_on_launch: bool,
}

impl Default for ShellFeedbackPrefs {
    fn default() -> Self {
        Self {
            show_completion_toasts: true,
            toast_duration: ToastDurationPreset::Standard,
            startup_reveal_on_launch: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastTone {
    Success,
    Info,
}

#[derive(Debug, Clone)]
pub(crate) struct ShellToast {
    pub(crate) id: u64,
    pub(crate) title: SharedString,
    pub(crate) detail: SharedString,
    pub(crate) tone: ToastTone,
    pub(crate) expires_at: Instant,
    pub(crate) dismissing: bool,
    pub(crate) timer_scheduled: bool,
    pub(crate) opacity_track: ScalarTrack,
    pub(crate) y_from_px: f32,
    pub(crate) y_target_px: f32,
    pub(crate) y_track: ScalarTrack,
}

impl ShellToast {
    pub(crate) fn sample_y(&self, now: Instant, reduced: bool) -> f32 {
        let t = self.y_track.sample(now, reduced);
        self.y_from_px + (self.y_target_px - self.y_from_px) * t
    }

    pub(crate) fn sample_opacity(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> f32 {
        if reduced || mode == ShellMotionMode::Crisp {
            return if self.dismissing { 0.0 } else { 1.0 };
        }
        self.opacity_track.sample(now, reduced).clamp(0.0, 1.0)
    }

    fn animate_y_to(&mut self, target_y: f32, now: Instant, mode: ShellMotionMode, reduced: bool) {
        let current = self.sample_y(now, reduced);
        if reduced || mode == ShellMotionMode::Crisp || (target_y - current).abs() < 0.1 {
            self.y_from_px = target_y;
            self.y_target_px = target_y;
            self.y_track.snap_to(1.0);
            return;
        }
        self.y_from_px = current;
        self.y_target_px = target_y;
        self.y_track
            .restart(0.0, 1.0, now, TOAST_REFLOW_FLUID_MS, reduced);
    }

    fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if reduced || mode == ShellMotionMode::Crisp {
            return false;
        }
        self.opacity_track.is_animating(now, reduced) || self.y_track.is_animating(now, reduced)
    }

    fn is_settled_dismissed(&self, now: Instant, reduced: bool) -> bool {
        self.dismissing
            && !self.opacity_track.is_animating(now, reduced)
            && self.opacity_track.sample(now, reduced) <= 0.001
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupRevealPhase {
    Loading,
    SkeletonFadeOut,
    WorkspaceReveal,
    Settled,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StartupRevealVisuals {
    pub(crate) visible: bool,
    pub(crate) phase: StartupRevealPhase,
    pub(crate) progress: f32,
    /// Opacity of the opaque themed loading surface (`p.bg_0`) below the top bar.
    /// Guaranteed `1.0` throughout `Loading` and `SkeletonFadeOut`; fades `1.0 -> 0.0` only during `WorkspaceReveal`.
    pub(crate) surface_opacity: f32,
    /// Opacity of the loading skeleton inside the surface.
    /// Guaranteed `0.0` throughout `WorkspaceReveal` and `Settled` so skeleton never overlaps the real workspace.
    pub(crate) skeleton_opacity: f32,
    pub(crate) overlay_opacity: f32,
    pub(crate) card_slide_y_px: f32,
    pub(crate) shimmer_phase: f32,
    pub(crate) stage_label: &'static str,
}

impl StartupRevealVisuals {
    pub(crate) const fn settled() -> Self {
        Self {
            visible: false,
            phase: StartupRevealPhase::Settled,
            progress: 1.0,
            surface_opacity: 0.0,
            skeleton_opacity: 0.0,
            overlay_opacity: 0.0,
            card_slide_y_px: 0.0,
            shimmer_phase: 0.0,
            stage_label: "Workspace ready",
        }
    }

    pub(crate) fn show_skeleton(self) -> bool {
        self.skeleton_opacity > 0.002
    }
}

pub(crate) fn compute_startup_surface_bg(
    p: &OledPalette,
    vis: StartupRevealVisuals,
) -> gpui_kit::Rgba {
    let mut bg = p.bg_0;
    bg.a = vis.surface_opacity.clamp(0.0, 1.0);
    bg
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StartupRevealState {
    pub(crate) started_at: Option<Instant>,
    pub(crate) generation: u64,
}

impl StartupRevealState {
    pub(crate) fn start(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        self.generation = self.generation.wrapping_add(1).max(1);
        if reduced || mode == ShellMotionMode::Crisp {
            self.started_at = None;
            return false;
        }
        self.started_at = Some(now);
        true
    }

    pub(crate) fn snap_to_done(&mut self) {
        self.started_at = None;
        self.generation = self.generation.wrapping_add(1).max(1);
    }

    pub(crate) fn finish_generation(&mut self, generation: u64) -> bool {
        if self.generation != generation || self.started_at.is_none() {
            return false;
        }
        self.started_at = None;
        true
    }

    pub(crate) fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if reduced || mode == ShellMotionMode::Crisp {
            return false;
        }
        self.started_at.is_some_and(|start| {
            now.saturating_duration_since(start).as_secs_f32() * 1000.0 < STARTUP_REVEAL_FLUID_MS
        })
    }

    pub(crate) fn visuals(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> StartupRevealVisuals {
        if reduced || mode == ShellMotionMode::Crisp {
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
                fluid_sidebar_ease((elapsed_ms / STARTUP_SKELETON_ENTER_MS).clamp(0.0, 1.0));
            return StartupRevealVisuals {
                visible: true,
                phase: StartupRevealPhase::Loading,
                progress,
                surface_opacity: 1.0,
                skeleton_opacity: enter,
                overlay_opacity: 1.0,
                card_slide_y_px: 6.0 * (1.0 - enter),
                shimmer_phase,
                stage_label: "Restoring local workspace…",
            };
        }

        if elapsed_ms < STARTUP_REVEAL_START_MS {
            let fade_span = (STARTUP_SKELETON_FADE_END_MS - STARTUP_LOADING_END_MS).max(1.0);
            let fade_t = ((elapsed_ms - STARTUP_LOADING_END_MS) / fade_span).clamp(0.0, 1.0);
            let eased_fade = fluid_sidebar_ease(fade_t);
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
                overlay_opacity: 1.0,
                card_slide_y_px: -4.0 * eased_fade,
                shimmer_phase,
                stage_label: "Restoring local workspace…",
            };
        }

        let reveal_span = (STARTUP_REVEAL_FLUID_MS - STARTUP_REVEAL_START_MS).max(1.0);
        let reveal_t = ((elapsed_ms - STARTUP_REVEAL_START_MS) / reveal_span).clamp(0.0, 1.0);
        let surface_opacity = (1.0 - fluid_sidebar_ease(reveal_t)).clamp(0.0, 1.0);
        StartupRevealVisuals {
            visible: surface_opacity > 0.002,
            phase: StartupRevealPhase::WorkspaceReveal,
            progress,
            surface_opacity,
            skeleton_opacity: 0.0,
            overlay_opacity: surface_opacity,
            card_slide_y_px: 0.0,
            shimmer_phase: 0.0,
            stage_label: "Workspace ready",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsKeyIntent {
    ToggleCommandPalette,
    Dismiss,
    MoveFocus(isize),
    StepOption(isize),
    ActivateFocused,
    Consume,
}

/// Capture-phase keystroke routing while the compact Settings dialog is open.
/// Yields to Command Palette when open, preserves Ctrl+K, and supports Esc + full keyboard nav.
pub(crate) fn route_settings_dialog_keystroke(
    ks: &Keystroke,
    command_palette_open: bool,
    settings_open: bool,
) -> Option<SettingsKeyIntent> {
    if command_palette_open || !settings_open {
        return None;
    }
    let mods = ks.modifiers;
    if mods.control && !mods.alt && !mods.platform && !mods.shift && ks.key.eq_ignore_ascii_case("k")
    {
        return Some(SettingsKeyIntent::ToggleCommandPalette);
    }
    if ks.key.eq_ignore_ascii_case("escape") {
        return Some(SettingsKeyIntent::Dismiss);
    }
    let no_cmd = !mods.control && !mods.alt && !mods.platform;
    if no_cmd && ks.key.eq_ignore_ascii_case("tab") {
        return Some(SettingsKeyIntent::MoveFocus(if mods.shift { -1 } else { 1 }));
    }
    if no_cmd && !mods.shift {
        if ks.key.eq_ignore_ascii_case("up") {
            return Some(SettingsKeyIntent::MoveFocus(-1));
        }
        if ks.key.eq_ignore_ascii_case("down") {
            return Some(SettingsKeyIntent::MoveFocus(1));
        }
        if ks.key.eq_ignore_ascii_case("left") {
            return Some(SettingsKeyIntent::StepOption(-1));
        }
        if ks.key.eq_ignore_ascii_case("right") {
            return Some(SettingsKeyIntent::StepOption(1));
        }
        if ks.key.eq_ignore_ascii_case("enter") || ks.key.eq_ignore_ascii_case("space") {
            return Some(SettingsKeyIntent::ActivateFocused);
        }
    }
    Some(SettingsKeyIntent::Consume)
}

#[derive(Debug, Clone)]
pub(crate) struct MotionLabFeedbackState {
    pub(crate) prefs: ShellFeedbackPrefs,
    pub(crate) settings_open: bool,
    pub(crate) settings_track: ScalarTrack,
    pub(crate) settings_close_gen: u64,
    pub(crate) settings_focused_row: usize,
    pub(crate) settings_prior_focus: PalettePriorFocus,
    pub(crate) settings_trigger_hover: ScalarTrack,
    pub(crate) settings_trigger_press: ScalarTrack,
    pub(crate) completion_toggle_track: ScalarTrack,
    pub(crate) startup_toggle_track: ScalarTrack,
    pub(crate) toast_duration_tracks: [ScalarTrack; 3],
    pub(crate) toasts: Vec<ShellToast>,
    next_toast_id: u64,
    preview_counter: u64,
    pub(crate) startup: StartupRevealState,
}

impl Default for MotionLabFeedbackState {
    fn default() -> Self {
        Self {
            prefs: ShellFeedbackPrefs::default(),
            settings_open: false,
            settings_track: ScalarTrack::settled(0.0),
            settings_close_gen: 0,
            settings_focused_row: 0,
            settings_prior_focus: PalettePriorFocus::Root,
            settings_trigger_hover: ScalarTrack::settled(0.0),
            settings_trigger_press: ScalarTrack::settled(0.0),
            completion_toggle_track: ScalarTrack::settled(1.0),
            startup_toggle_track: ScalarTrack::settled(1.0),
            toast_duration_tracks: [
                ScalarTrack::settled(0.0),
                ScalarTrack::settled(1.0),
                ScalarTrack::settled(0.0),
            ],
            toasts: Vec::new(),
            next_toast_id: 1,
            preview_counter: 0,
            startup: StartupRevealState::default(),
        }
    }
}

impl MotionLabFeedbackState {
    fn sync_pref_tracks(&mut self) {
        self.completion_toggle_track
            .snap_to(if self.prefs.show_completion_toasts { 1.0 } else { 0.0 });
        self.startup_toggle_track
            .snap_to(if self.prefs.startup_reveal_on_launch {
                1.0
            } else {
                0.0
            });
        let dur_idx = self.prefs.toast_duration.index();
        for (i, track) in self.toast_duration_tracks.iter_mut().enumerate() {
            track.snap_to(if i == dur_idx { 1.0 } else { 0.0 });
        }
    }

    pub(crate) fn toggle_completion_toasts(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        self.prefs.show_completion_toasts = !self.prefs.show_completion_toasts;
        let target = if self.prefs.show_completion_toasts {
            1.0
        } else {
            0.0
        };
        let ms = if mode == ShellMotionMode::Fluid {
            SETTINGS_TOGGLE_FLUID_MS
        } else {
            0.0
        };
        self.completion_toggle_track.set(target, now, ms, reduced);
        self.prefs.show_completion_toasts
    }

    pub(crate) fn toggle_startup_reveal_on_launch(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        self.prefs.startup_reveal_on_launch = !self.prefs.startup_reveal_on_launch;
        let target = if self.prefs.startup_reveal_on_launch {
            1.0
        } else {
            0.0
        };
        let ms = if mode == ShellMotionMode::Fluid {
            SETTINGS_TOGGLE_FLUID_MS
        } else {
            0.0
        };
        self.startup_toggle_track.set(target, now, ms, reduced);
        self.prefs.startup_reveal_on_launch
    }

    pub(crate) fn set_toast_duration(
        &mut self,
        preset: ToastDurationPreset,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let changed = self.prefs.toast_duration != preset;
        self.prefs.toast_duration = preset;
        let active_idx = preset.index();
        let ms = if mode == ShellMotionMode::Fluid {
            SETTINGS_TOGGLE_FLUID_MS
        } else {
            0.0
        };
        for (i, track) in self.toast_duration_tracks.iter_mut().enumerate() {
            let target = if i == active_idx { 1.0 } else { 0.0 };
            track.set(target, now, ms, reduced);
        }
        changed
    }

    pub(crate) fn step_toast_duration(
        &mut self,
        delta: isize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> ToastDurationPreset {
        let next = self.prefs.toast_duration.step(delta);
        self.set_toast_duration(next, now, mode, reduced);
        next
    }

    pub(crate) fn sample_completion_toggle(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if reduced || mode == ShellMotionMode::Crisp {
            return if self.prefs.show_completion_toasts {
                1.0
            } else {
                0.0
            };
        }
        self.completion_toggle_track
            .sample(now, reduced)
            .clamp(0.0, 1.0)
    }

    pub(crate) fn sample_startup_toggle(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if reduced || mode == ShellMotionMode::Crisp {
            return if self.prefs.startup_reveal_on_launch {
                1.0
            } else {
                0.0
            };
        }
        self.startup_toggle_track
            .sample(now, reduced)
            .clamp(0.0, 1.0)
    }

    pub(crate) fn sample_toast_duration_selection(
        &self,
        preset_idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if reduced || mode == ShellMotionMode::Crisp {
            return if self.prefs.toast_duration.index() == preset_idx {
                1.0
            } else {
                0.0
            };
        }
        self.toast_duration_tracks
            .get(preset_idx)
            .map_or(0.0, |t| t.sample(now, reduced).clamp(0.0, 1.0))
    }

    pub(crate) fn open_settings(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        self.settings_open = true;
        self.settings_focused_row = 0;
        self.settings_close_gen = self.settings_close_gen.wrapping_add(1).max(1);
        self.startup.snap_to_done();
        self.sync_pref_tracks();
        let ms = if mode == ShellMotionMode::Fluid {
            SETTINGS_OPEN_FLUID_MS
        } else {
            0.0
        };
        self.settings_track.set(1.0, now, ms, reduced);
    }

    pub(crate) fn close_settings(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if !self.settings_open {
            return false;
        }
        self.settings_open = false;
        self.settings_close_gen = self.settings_close_gen.wrapping_add(1).max(1);
        let ms = if mode == ShellMotionMode::Fluid {
            SETTINGS_CLOSE_FLUID_MS
        } else {
            0.0
        };
        self.settings_track.set(0.0, now, ms, reduced);
        true
    }

    pub(crate) fn finish_settings_close(&mut self, generation: u64) -> bool {
        if self.settings_close_gen != generation || self.settings_open {
            return false;
        }
        self.settings_track.snap_to(0.0);
        true
    }

    /// Immediately closes Settings and clears its backdrop track so no dimming veil lingers
    /// above a startup reveal replay. Returns `true` if Settings was open.
    pub(crate) fn dismiss_settings_immediately(&mut self) -> bool {
        let was_open = self.settings_open;
        self.settings_open = false;
        self.settings_close_gen = self.settings_close_gen.wrapping_add(1).max(1);
        self.settings_track.snap_to(0.0);
        self.settings_trigger_press.reset();
        self.sync_pref_tracks();
        was_open
    }

    #[allow(dead_code)]
    pub(crate) fn replay_startup_from_settings(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> (bool, bool) {
        let was_open = self.dismiss_settings_immediately();
        let animating = self.start_startup_reveal(true, now, mode, reduced);
        (was_open, animating)
    }

    pub(crate) fn settings_visuals(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> OverlayTransitionVisuals {
        compute_overlay_visuals(
            self.settings_open,
            &self.settings_track,
            now,
            mode,
            reduced,
            SETTINGS_SLIDE_PX,
        )
    }

    pub(crate) fn move_settings_focus(&mut self, delta: isize) {
        let count = SETTINGS_FOCUS_ROW_COUNT as isize;
        self.settings_focused_row =
            (self.settings_focused_row as isize + delta).rem_euclid(count) as usize;
    }

    pub(crate) fn set_settings_trigger_hover(
        &mut self,
        hovered: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let target = if hovered { 1.0 } else { 0.0 };
        let ms = if mode == ShellMotionMode::Fluid {
            if hovered {
                TRIGGER_HOVER_IN_MS
            } else {
                TRIGGER_HOVER_OUT_MS
            }
        } else {
            0.0
        };
        let mut changed = false;
        if (self.settings_trigger_hover.target() - target).abs() >= 1e-4 {
            self.settings_trigger_hover.set(target, now, ms, reduced);
            changed = true;
        }
        if !hovered && self.set_settings_trigger_press(false, now, mode, reduced) {
            changed = true;
        }
        changed
    }

    pub(crate) fn set_settings_trigger_press(
        &mut self,
        pressed: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let target = if pressed { 1.0 } else { 0.0 };
        let ms = if mode == ShellMotionMode::Fluid {
            if pressed {
                TRIGGER_PRESS_IN_MS
            } else {
                TRIGGER_PRESS_OUT_MS
            }
        } else {
            0.0
        };
        if (self.settings_trigger_press.target() - target).abs() >= 1e-4 {
            self.settings_trigger_press.set(target, now, ms, reduced);
            true
        } else {
            false
        }
    }

    pub(crate) fn clear_trigger_states(&mut self) {
        self.settings_trigger_hover.reset();
        self.settings_trigger_press.reset();
    }

    pub(crate) fn push_toast(
        &mut self,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        tone: ToastTone,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> u64 {
        self.prune_settled(now, reduced);
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1).max(1);
        let instant = reduced || mode == ShellMotionMode::Crisp;
        let mut opacity_track = ScalarTrack::settled(if instant { 1.0 } else { 0.0 });
        if !instant {
            opacity_track.restart(0.0, 1.0, now, TOAST_ENTER_FLUID_MS, reduced);
        }
        self.toasts.push(ShellToast {
            id,
            title: title.into(),
            detail: detail.into(),
            tone,
            expires_at: now + self.prefs.toast_duration.duration(),
            dismissing: false,
            timer_scheduled: false,
            opacity_track,
            y_from_px: 0.0,
            y_target_px: 0.0,
            y_track: ScalarTrack::settled(1.0),
        });

        // Keep active stack bounded at TOAST_MAX_VISIBLE by dismissing oldest excess entries.
        let active_ids: Vec<u64> = self
            .toasts
            .iter()
            .filter(|t| !t.dismissing)
            .map(|t| t.id)
            .collect();
        if active_ids.len() > TOAST_MAX_VISIBLE {
            let overflow = active_ids.len() - TOAST_MAX_VISIBLE;
            for excess_id in &active_ids[..overflow] {
                self.mark_toast_dismissing(*excess_id, now, mode, reduced);
            }
        }

        self.recompute_toast_slots(now, mode, reduced);
        id
    }

    pub(crate) fn on_shell_run_completed(
        &mut self,
        model_name: &str,
        session_title: &str,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> Option<u64> {
        if !self.prefs.show_completion_toasts {
            return None;
        }
        Some(self.push_toast(
            format!("{model_name} finished"),
            session_title.to_string(),
            ToastTone::Success,
            now,
            mode,
            reduced,
        ))
    }

    pub(crate) fn push_preview_toast(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> u64 {
        self.preview_counter = self.preview_counter.wrapping_add(1);
        let n = self.preview_counter;
        self.push_toast(
            format!("Preview notification #{n}"),
            format!(
                "Auto-dismiss in {} · local Motion Lab only",
                self.prefs.toast_duration.label()
            ),
            ToastTone::Info,
            now,
            mode,
            reduced,
        )
    }

    fn mark_toast_dismissing(
        &mut self,
        id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(pos) = self.toasts.iter().position(|t| t.id == id && !t.dismissing) else {
            return false;
        };
        if reduced || mode == ShellMotionMode::Crisp {
            self.toasts.remove(pos);
        } else {
            let toast = &mut self.toasts[pos];
            toast.dismissing = true;
            toast
                .opacity_track
                .set(0.0, now, TOAST_EXIT_FLUID_MS, reduced);
        }
        true
    }

    pub(crate) fn dismiss_toast(
        &mut self,
        id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if !self.mark_toast_dismissing(id, now, mode, reduced) {
            return false;
        }
        self.recompute_toast_slots(now, mode, reduced);
        true
    }

    #[allow(dead_code)]
    pub(crate) fn expire_due_toasts(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let due_ids: Vec<u64> = self
            .toasts
            .iter()
            .filter(|t| !t.dismissing && now >= t.expires_at)
            .map(|t| t.id)
            .collect();
        let mut changed = false;
        for id in due_ids {
            if self.mark_toast_dismissing(id, now, mode, reduced) {
                changed = true;
            }
        }
        if changed {
            self.recompute_toast_slots(now, mode, reduced);
        }
        if self.prune_settled(now, reduced) {
            changed = true;
        }
        changed
    }

    pub(crate) fn prune_settled(&mut self, now: Instant, reduced: bool) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|t| !t.is_settled_dismissed(now, reduced));
        self.toasts.len() != before
    }

    fn recompute_toast_slots(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        let mut slot = 0usize;
        for toast in self.toasts.iter_mut().rev() {
            if toast.dismissing {
                continue;
            }
            let target_y = slot as f32 * TOAST_SLOT_STEP_PX;
            toast.animate_y_to(target_y, now, mode, reduced);
            slot += 1;
        }
    }

    #[allow(dead_code)]
    pub(crate) fn active_toast_count(&self) -> usize {
        self.toasts.iter().filter(|t| !t.dismissing).count()
    }

    pub(crate) fn start_startup_reveal(
        &mut self,
        force: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if !force && !self.prefs.startup_reveal_on_launch {
            self.startup.snap_to_done();
            return false;
        }
        self.startup.start(now, mode, reduced)
    }

    pub(crate) fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if reduced || mode == ShellMotionMode::Crisp {
            return false;
        }
        self.settings_track.is_animating(now, reduced)
            || self.settings_trigger_hover.is_animating(now, reduced)
            || self.settings_trigger_press.is_animating(now, reduced)
            || (self.settings_open
                && (self.completion_toggle_track.is_animating(now, reduced)
                    || self.startup_toggle_track.is_animating(now, reduced)
                    || self
                        .toast_duration_tracks
                        .iter()
                        .any(|t| t.is_animating(now, reduced))))
            || self.startup.is_animating(now, mode, reduced)
            || self.toasts.iter().any(|t| t.is_animating(now, mode, reduced))
    }

    pub(crate) fn snap_to_target(&mut self, now: Instant, reduced: bool) {
        self.settings_track
            .snap_to(if self.settings_open { 1.0 } else { 0.0 });
        self.settings_trigger_hover.snap_to_target();
        self.settings_trigger_press.reset();
        self.sync_pref_tracks();
        self.startup.snap_to_done();
        self.toasts.retain(|t| !t.dismissing);
        let mut slot = 0usize;
        for toast in self.toasts.iter_mut().rev() {
            toast.opacity_track.snap_to(1.0);
            let target_y = slot as f32 * TOAST_SLOT_STEP_PX;
            toast.y_from_px = target_y;
            toast.y_target_px = target_y;
            toast.y_track.snap_to(1.0);
            slot += 1;
        }
        let _ = (now, reduced);
    }

    pub(crate) fn reset_transient(&mut self) {
        self.settings_open = false;
        self.settings_track.reset();
        self.settings_close_gen = self.settings_close_gen.wrapping_add(1).max(1);
        self.settings_focused_row = 0;
        self.settings_prior_focus = PalettePriorFocus::Root;
        self.clear_trigger_states();
        self.sync_pref_tracks();
        self.toasts.clear();
        self.startup.snap_to_done();
    }
}

impl PlaygroundApp {
    pub(crate) fn motion_lab_open_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.motion_lab.full_window {
            return;
        }
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let prior = if self.motion_lab.is_agent_setup_open() {
            let _ = self.motion_lab.close_agent_setup(now, reduced);
            self.agent_setup_prior_focus
        } else if self.motion_lab.is_model_popover_open() {
            let _ = self.motion_lab.close_model_popover(now, reduced);
            self.model_popover_prior_focus
        } else {
            self.capture_prior_focus(window, cx)
        };
        let vw: f32 = window.viewport_size().width.into();
        if vw < NARROW_BREAKPOINT_PX && self.motion_lab.sidebar_open {
            self.motion_lab.set_sidebar_open(false, now, reduced);
        }
        let mode = self.motion_lab.shell_mode;
        self.motion_lab.feedback.settings_prior_focus = prior;
        self.motion_lab.feedback.open_settings(now, mode, reduced);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn motion_lab_dismiss_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if !self.motion_lab.feedback.close_settings(now, mode, reduced) {
            return false;
        }
        self.motion_lab
            .feedback
            .set_settings_trigger_press(false, now, mode, reduced);
        let target = self.motion_lab.feedback.settings_prior_focus;
        self.restore_focus_for_target(target, window, cx);
        if mode == ShellMotionMode::Fluid && !reduced {
            let close_gen = self.motion_lab.feedback.settings_close_gen;
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(SETTINGS_CLOSE_FLUID_MS as u64 + 24))
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    if this.motion_lab.feedback.finish_settings_close(close_gen) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
        true
    }

    pub(crate) fn motion_lab_toggle_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.motion_lab.is_settings_open() {
            self.motion_lab_dismiss_settings(window, cx);
        } else {
            self.motion_lab_open_settings(window, cx);
        }
    }

    pub(crate) fn motion_lab_handle_feedback_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.motion_lab.full_window || !self.motion_lab.is_settings_open() {
            return false;
        }
        self.motion_lab_dismiss_settings(window, cx)
    }

    pub(crate) fn handle_feedback_key_intent(
        &mut self,
        intent: SettingsKeyIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.prevent_default();
        cx.stop_propagation();
        match intent {
            SettingsKeyIntent::ToggleCommandPalette => {
                self.toggle_command_palette(window, cx);
            }
            SettingsKeyIntent::Dismiss => {
                self.motion_lab_dismiss_settings(window, cx);
            }
            SettingsKeyIntent::MoveFocus(delta) => {
                self.motion_lab.feedback.move_settings_focus(delta);
                cx.notify();
            }
            SettingsKeyIntent::StepOption(delta) => {
                if self.motion_lab.feedback.settings_focused_row == 1 {
                    let mode = self.motion_lab.shell_mode;
                    let reduced = self.state.motion_spec().is_reduced();
                    self.motion_lab
                        .feedback
                        .step_toast_duration(delta, Instant::now(), mode, reduced);
                    cx.notify();
                }
            }
            SettingsKeyIntent::ActivateFocused => match self.motion_lab.feedback.settings_focused_row {
                0 => {
                    let mode = self.motion_lab.shell_mode;
                    let reduced = self.state.motion_spec().is_reduced();
                    self.motion_lab
                        .feedback
                        .toggle_completion_toasts(Instant::now(), mode, reduced);
                    cx.notify();
                }
                1 => {
                    let mode = self.motion_lab.shell_mode;
                    let reduced = self.state.motion_spec().is_reduced();
                    self.motion_lab
                        .feedback
                        .step_toast_duration(1, Instant::now(), mode, reduced);
                    cx.notify();
                }
                2 => {
                    let mode = self.motion_lab.shell_mode;
                    let reduced = self.state.motion_spec().is_reduced();
                    self.motion_lab
                        .feedback
                        .toggle_startup_reveal_on_launch(Instant::now(), mode, reduced);
                    cx.notify();
                }
                3 => {
                    self.motion_lab_preview_toast(cx);
                }
                4 => {
                    self.motion_lab_replay_startup_from_settings(window, cx);
                }
                _ => {
                    self.motion_lab_dismiss_settings(window, cx);
                }
            },
            SettingsKeyIntent::Consume => {}
        }
    }

    pub(crate) fn motion_lab_schedule_pending_toast_timers(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let mut scheduled = false;
        let mut to_schedule = Vec::new();
        for toast in &mut self.motion_lab.feedback.toasts {
            if !toast.dismissing && !toast.timer_scheduled {
                toast.timer_scheduled = true;
                to_schedule.push((toast.id, toast.expires_at.saturating_duration_since(now)));
                scheduled = true;
            }
        }
        for (toast_id, delay) in to_schedule {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(delay).await;
                let _ = weak.update(cx, |this, cx| {
                    this.motion_lab_dismiss_toast(toast_id, cx);
                });
            })
            .detach();
        }
        scheduled
    }

    pub(crate) fn motion_lab_preview_toast(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        self.motion_lab
            .feedback
            .push_preview_toast(now, mode, reduced);
        self.motion_lab_schedule_pending_toast_timers(cx);
        cx.notify();
    }

    pub(crate) fn motion_lab_dismiss_toast(&mut self, toast_id: u64, cx: &mut Context<Self>) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if !self
            .motion_lab
            .feedback
            .dismiss_toast(toast_id, now, mode, reduced)
        {
            return;
        }
        if mode == ShellMotionMode::Fluid && !reduced {
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(TOAST_EXIT_FLUID_MS as u64 + 24))
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    if this
                        .motion_lab
                        .feedback
                        .prune_settled(Instant::now(), reduced)
                    {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn motion_lab_trigger_startup_reveal(
        &mut self,
        force: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        let animating = self
            .motion_lab
            .feedback
            .start_startup_reveal(force, now, mode, reduced);
        if animating {
            let reveal_gen = self.motion_lab.feedback.startup.generation;
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(STARTUP_REVEAL_FLUID_MS as u64 + 20))
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    if this.motion_lab.feedback.startup.finish_generation(reveal_gen) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
        animating
    }

    pub(crate) fn motion_lab_replay_startup_from_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_open = self.motion_lab.feedback.dismiss_settings_immediately();
        if was_open {
            let target = self.motion_lab.feedback.settings_prior_focus;
            self.restore_focus_for_target(target, window, cx);
        }
        let animated = self.motion_lab_trigger_startup_reveal(true, cx);
        if !animated {
            let now = Instant::now();
            let reduced = self.state.motion_spec().is_reduced();
            let mode = self.motion_lab.shell_mode;
            self.motion_lab.feedback.push_toast(
                "Startup reveal settled",
                if reduced {
                    "Instant settle · reduced motion active"
                } else {
                    "Instant settle · Crisp mode active"
                },
                ToastTone::Info,
                now,
                mode,
                reduced,
            );
            self.motion_lab_schedule_pending_toast_timers(cx);
            cx.notify();
        }
    }

    pub(crate) fn render_shell_sidebar_footer(
        &self,
        p: &OledPalette,
        chrome_bg: gpui_kit::Rgba,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let fb = &lab.feedback;
        let mode = lab.shell_mode;
        let fluid_micro = mode == ShellMotionMode::Fluid && !reduced;
        let h = fb.settings_trigger_hover.sample(now, reduced);
        let d = fb.settings_trigger_press.sample(now, reduced);
        let vis = compute_shell_control_visuals(
            if fb.settings_open {
                p.signal_soft
            } else {
                chrome_bg
            },
            p.hover,
            h,
            d,
            mode,
            reduced,
        );
        let gear_rotation = if fluid_micro {
            0.38 * h + if fb.settings_open { 0.45 } else { 0.0 }
        } else {
            0.0
        };
        let gear_color = if fb.settings_open {
            p.signal_soft_fg
        } else {
            lerp_rgba(p.ink_3, p.ink_1, h)
        };
        let gear_border = if fb.settings_open {
            p.signal
        } else {
            lerp_rgba(rgba(0x00000000), p.line_strong, h)
        };

        let gear_button = div()
            .id("motion-shell-settings-trigger")
            .flex_shrink_0()
            .size(px(26.))
            .rounded(px(6.))
            .bg(vis.bg_color)
            .border_1()
            .border_color(gear_border)
            .opacity(vis.button_opacity)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(|window, cx| {
                Tooltip::new("Motion Lab settings (local preferences)").build(window, cx)
            })
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                let mode = this.motion_lab.shell_mode;
                if this
                    .motion_lab
                    .feedback
                    .set_settings_trigger_hover(*over, Instant::now(), mode, reduced)
                {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    if this
                        .motion_lab
                        .feedback
                        .set_settings_trigger_press(true, Instant::now(), mode, reduced)
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    if this
                        .motion_lab
                        .feedback
                        .set_settings_trigger_press(false, Instant::now(), mode, reduced)
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    if this
                        .motion_lab
                        .feedback
                        .set_settings_trigger_press(false, Instant::now(), mode, reduced)
                    {
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.motion_lab_toggle_settings(window, cx);
            }))
            .child(
                svg()
                    .path("icons/settings.svg")
                    .size(px(14.))
                    .text_color(gear_color)
                    .with_transformation(
                        Transformation::rotate(radians(gear_rotation))
                            .with_scaling(size(vis.icon_scale, vis.icon_scale))
                            .with_translation(point(px(0.), px(vis.icon_dy_px))),
                    ),
            );

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(12.))
            .py(px(10.))
            .border_t_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(p.ink_2)
                                    .truncate()
                                    .child(format!("{} feel", lab.shell_mode.label())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(kbd_chip(p, "Ctrl+B"))
                            .child(gear_button),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.ink_3)
                    .truncate()
                    .child(lab.shell_mode.spec_label(reduced)),
            )
    }

    pub(crate) fn render_shell_feedback_overlays(
        &self,
        p: &OledPalette,
        window: &Window,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut layers = Vec::with_capacity(3);
        if !self.motion_lab.full_window {
            return layers;
        }
        if let Some(startup) = self.render_startup_reveal_overlay(p, now, reduced) {
            layers.push(startup);
        }
        if let Some(dialog) = self.render_settings_dialog_overlay(p, window, now, reduced, cx) {
            layers.push(dialog);
        }
        if let Some(toasts) = self.render_toast_stack_overlay(p, window, now, reduced, cx) {
            layers.push(toasts);
        }
        layers
    }

    fn render_startup_reveal_overlay(
        &self,
        p: &OledPalette,
        now: Instant,
        reduced: bool,
    ) -> Option<AnyElement> {
        let vis = self
            .motion_lab
            .feedback
            .startup
            .visuals(now, self.motion_lab.shell_mode, reduced);
        if !vis.visible {
            return None;
        }
        let surface_bg = compute_startup_surface_bg(p, vis);
        let skeleton = vis.show_skeleton().then(|| {
            let bar_fill = lerp_rgba(p.bg_2, p.bg_3, vis.shimmer_phase);
            let pill_fill = lerp_rgba(p.bg_1, p.bg_2, vis.shimmer_phase);
            div()
                .w_full()
                .max_w(px(CHAT_CONTENT_MAX_WIDTH_PX))
                .relative()
                .top(px(vis.card_slide_y_px))
                .opacity(vis.skeleton_opacity)
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb(px(8.))
                        .border_b_1()
                        .border_color(p.line)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(p.signal)
                                        .opacity(0.45 + 0.55 * vis.shimmer_phase),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_medium()
                                        .text_color(p.ink_2)
                                        .child(vis.stage_label),
                                ),
                        )
                        .child(status_badge(p, "Local shell", BadgeTone::Neutral)),
                )
                .child(
                    div().w_full().flex().justify_end().child(
                        div()
                            .w(px(240.))
                            .h(px(34.))
                            .rounded(px(10.))
                            .bg(pill_fill)
                            .border_1()
                            .border_color(p.line),
                    ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(9.))
                        .child(div().w_full().max_w(px(460.)).h(px(12.)).rounded(px(6.)).bg(bar_fill))
                        .child(div().w_full().max_w(px(540.)).h(px(12.)).rounded(px(6.)).bg(bar_fill))
                        .child(div().w_full().max_w(px(320.)).h(px(12.)).rounded(px(6.)).bg(bar_fill)),
                )
        });

        // Opaque themed loading surface strictly below the 42px static top bar; nonblocking.
        let overlay = div()
            .id("motion-shell-startup-reveal")
            .absolute()
            .top(px(STARTUP_SURFACE_TOP_OFFSET_PX))
            .left_0()
            .right_0()
            .bottom_0()
            .bg(surface_bg)
            .flex()
            .items_start()
            .justify_center()
            .pt(px(28.))
            .px(px(24.))
            .children(skeleton);

        Some(deferred(overlay).with_priority(3).into_any_element())
    }

    fn render_settings_dialog_overlay(
        &self,
        p: &OledPalette,
        window: &Window,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fb = &self.motion_lab.feedback;
        let vis = fb.settings_visuals(now, self.motion_lab.shell_mode, reduced);
        if !vis.visible {
            return None;
        }
        let vw: f32 = window.viewport_size().width.into();
        let dialog_w = (vw - 28.0).clamp(260.0, SETTINGS_DIALOG_WIDTH_PX);
        let focused_row = fb.settings_focused_row;
        let prefs = fb.prefs;
        let selected_ink = accent_label_ink(p);
        let hover_bg = p.hover;

        let mut dim_bg = p.backdrop;
        dim_bg.a *= vis.backdrop_opacity_scale;
        let shadow_color = if p.is_light {
            rgba(0x12121622)
        } else {
            rgba(0x00000078)
        };

        let mode = self.motion_lab.shell_mode;
        let completion_t = fb.sample_completion_toggle(now, mode, reduced);
        let startup_t = fb.sample_startup_toggle(now, mode, reduced);

        let completion_row = self.render_settings_toggle_row(
            p,
            "motion-settings-completion-toasts",
            0,
            focused_row == 0,
            vis.interactive,
            "Completion notifications",
            "Show a toast when a simulated reply finishes",
            completion_t,
            |this, cx| {
                let mode = this.motion_lab.shell_mode;
                let reduced = this.state.motion_spec().is_reduced();
                this.motion_lab
                    .feedback
                    .toggle_completion_toasts(Instant::now(), mode, reduced);
                cx.notify();
            },
            cx,
        );
        let startup_row = self.render_settings_toggle_row(
            p,
            "motion-settings-startup-reveal",
            2,
            focused_row == 2,
            vis.interactive,
            "Startup loading reveal",
            "Brief nonblocking reveal when opening the lab",
            startup_t,
            |this, cx| {
                let mode = this.motion_lab.shell_mode;
                let reduced = this.state.motion_spec().is_reduced();
                this.motion_lab
                    .feedback
                    .toggle_startup_reveal_on_launch(Instant::now(), mode, reduced);
                cx.notify();
            },
            cx,
        );

        let duration_focused = focused_row == 1;
        let duration_row = div()
            .id("motion-settings-toast-duration")
            .w_full()
            .px_2p5()
            .py_2()
            .rounded(px(8.))
            .bg(if duration_focused { p.bg_2 } else { p.bg_1 })
            .border_1()
            .border_color(if duration_focused { p.signal } else { p.line })
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child("Toast duration"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child("Auto-dismiss timeout (Left/Right)"),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(7.))
                    .bg(p.bg_0)
                    .border_1()
                    .border_color(p.line)
                    .children(ToastDurationPreset::ALL.into_iter().enumerate().map(
                        |(i, preset)| {
                            let active = prefs.toast_duration == preset;
                            let sel_t = fb.sample_toast_duration_selection(i, now, mode, reduced);
                            let seg_bg = lerp_rgba(p.bg_0, p.signal_soft, sel_t);
                            let seg_fg = lerp_rgba(p.ink_2, selected_ink, sel_t);
                            div()
                                .id(("motion-settings-dur", i))
                                .px(px(7.))
                                .h(px(22.))
                                .rounded(px(5.))
                                .bg(seg_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(vis.interactive, |d| {
                                    d.cursor_pointer()
                                        .when(!active && sel_t < 0.01, |s| {
                                            s.hover(move |h| h.bg(hover_bg))
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                                this.motion_lab.feedback.settings_focused_row = 1;
                                                let mode = this.motion_lab.shell_mode;
                                                let reduced = this.state.motion_spec().is_reduced();
                                                this.motion_lab.feedback.set_toast_duration(
                                                    preset,
                                                    Instant::now(),
                                                    mode,
                                                    reduced,
                                                );
                                                cx.notify();
                                            }),
                                        )
                                })
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .when(active, |d| d.font_medium())
                                        .text_color(seg_fg)
                                        .child(preset.label()),
                                )
                        },
                    )),
            );

        let preview_focused = focused_row == 3;
        let replay_focused = focused_row == 4;
        let done_focused = focused_row == 5;

        let actions_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("motion-settings-preview-toast")
                    .flex_1()
                    .h(px(32.))
                    .px_2p5()
                    .rounded(px(7.))
                    .bg(if preview_focused { p.signal_soft } else { p.bg_2 })
                    .border_1()
                    .border_color(if preview_focused {
                        p.signal
                    } else {
                        p.line_strong
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .when(vis.interactive, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.motion_lab.feedback.settings_focused_row = 3;
                                    this.motion_lab_preview_toast(cx);
                                }),
                            )
                    })
                    .child(
                        svg()
                            .path("icons/play.svg")
                            .size(px(11.))
                            .text_color(if preview_focused {
                                selected_ink
                            } else {
                                p.ink_2
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(if preview_focused {
                                selected_ink
                            } else {
                                p.ink_1
                            })
                            .child("Preview notification"),
                    ),
            )
            .child(
                div()
                    .id("motion-settings-replay-startup")
                    .flex_1()
                    .h(px(32.))
                    .px_2p5()
                    .rounded(px(7.))
                    .bg(if replay_focused { p.signal_soft } else { p.bg_2 })
                    .border_1()
                    .border_color(if replay_focused {
                        p.signal
                    } else {
                        p.line_strong
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1p5()
                    .when(vis.interactive, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.motion_lab.feedback.settings_focused_row = 4;
                                    this.motion_lab_replay_startup_from_settings(window, cx);
                                }),
                            )
                    })
                    .child(
                        svg()
                            .path("icons/revert.svg")
                            .size(px(12.))
                            .text_color(if replay_focused {
                                selected_ink
                            } else {
                                p.ink_2
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(if replay_focused {
                                selected_ink
                            } else {
                                p.ink_1
                            })
                            .child("Replay startup"),
                    ),
            );

        let panel = div()
            .id("motion-shell-settings-dialog")
            .w(px(dialog_w))
            .relative()
            .top(px(vis.slide_y_px))
            .rounded(px(11.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line_strong)
            .opacity(vis.opacity)
            .shadow(vec![compute_overlay_shadow(shadow_color, 10.0, 24.0, vis)])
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
                    .px_3()
                    .py_2p5()
                    .bg(p.bg_0)
                    .border_b_1()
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
                            .child(
                                svg()
                                    .path("icons/settings.svg")
                                    .size(px(14.))
                                    .text_color(p.signal),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child("Motion Lab Settings"),
                            )
                            .child(status_badge(p, "Local only", BadgeTone::Neutral)),
                    )
                    .child(
                        div()
                            .id("motion-settings-close-x")
                            .size(px(24.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(vis.interactive, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.motion_lab_dismiss_settings(window, cx);
                                        }),
                                    )
                            })
                            .child(
                                svg()
                                    .path("icons/close.svg")
                                    .size(px(12.5))
                                    .text_color(p.ink_2),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(completion_row)
                    .child(duration_row)
                    .child(startup_row)
                    .child(div().pt(px(2.)).child(actions_row)),
            )
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .bg(p.bg_0)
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
                            .child(kbd_chip(p, "Tab"))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.ink_3)
                                    .child("Navigate"),
                            )
                            .child(kbd_chip(p, "Esc"))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.ink_3)
                                    .child("Close"),
                            ),
                    )
                    .child(
                        div()
                            .id("motion-settings-done-btn")
                            .h(px(26.))
                            .px(px(11.))
                            .rounded(px(6.))
                            .bg(if done_focused { p.signal } else { p.bg_2 })
                            .border_1()
                            .border_color(if done_focused {
                                p.signal
                            } else {
                                p.line_strong
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(vis.interactive, |d| {
                                d.cursor_pointer()
                                    .when(!done_focused, |s| s.hover(move |h| h.bg(hover_bg)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.motion_lab_dismiss_settings(window, cx);
                                        }),
                                    )
                            })
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(if done_focused { p.signal_fg } else { p.ink_1 })
                                    .child("Done"),
                            ),
                    ),
            );

        let overlay = div()
            .id("motion-shell-settings-backdrop")
            .absolute()
            .inset_0()
            .bg(dim_bg)
            .flex()
            .items_center()
            .justify_center()
            .when(vis.interactive, |d| {
                d.occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.motion_lab_dismiss_settings(window, cx);
                    }),
                )
            })
            .child(panel);

        Some(deferred(overlay).with_priority(6).into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_toggle_row(
        &self,
        p: &OledPalette,
        id: &'static str,
        row_idx: usize,
        is_focused: bool,
        interactive: bool,
        title: &'static str,
        subtitle: &'static str,
        toggle_t: f32,
        on_toggle: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover_bg = p.hover;
        let t = toggle_t.clamp(0.0, 1.0);
        let track_bg = lerp_rgba(p.bg_3, p.signal, t);
        let track_border = lerp_rgba(p.line_strong, p.signal, t);
        let knob_bg = lerp_rgba(p.ink_2, p.signal_fg, t);
        let thumb_x_px = SETTINGS_TOGGLE_THUMB_TRAVEL_PX * t;
        div()
            .id(id)
            .w_full()
            .px_2p5()
            .py_2()
            .rounded(px(8.))
            .bg(if is_focused { p.bg_2 } else { p.bg_1 })
            .border_1()
            .border_color(if is_focused { p.signal } else { p.line })
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .when(interactive, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.motion_lab.feedback.settings_focused_row = row_idx;
                            on_toggle(this, cx);
                        }),
                    )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(34.))
                    .h(px(19.))
                    .p(px(2.))
                    .rounded_full()
                    .bg(track_bg)
                    .border_1()
                    .border_color(track_border)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .relative()
                            .left(px(thumb_x_px))
                            .size(px(13.))
                            .rounded_full()
                            .bg(knob_bg),
                    ),
            )
            .into_any_element()
    }

    fn render_toast_stack_overlay(
        &self,
        p: &OledPalette,
        window: &Window,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mode = self.motion_lab.shell_mode;
        let toasts = &self.motion_lab.feedback.toasts;
        if toasts.is_empty() {
            return None;
        }
        let vw: f32 = window.viewport_size().width.into();
        let toast_w = (vw - 24.0).clamp(220.0, TOAST_WIDTH_PX);
        let fluid_anim = mode == ShellMotionMode::Fluid && !reduced;
        let hover_bg = p.hover;
        let shadow_color = if p.is_light {
            rgba(0x1212161E)
        } else {
            rgba(0x00000066)
        };

        let mut max_bottom = 0.0_f32;
        let mut cards = Vec::with_capacity(toasts.len());
        for toast in toasts {
            let alpha = toast.sample_opacity(now, mode, reduced);
            if toast.dismissing && alpha <= 0.002 {
                continue;
            }
            let base_y = toast.sample_y(now, reduced);
            max_bottom = max_bottom.max(base_y);
            let enter_dy = if fluid_anim && !toast.dismissing {
                10.0 * (1.0 - alpha)
            } else {
                0.0
            };
            let exit_dx = if fluid_anim && toast.dismissing {
                12.0 * (1.0 - alpha)
            } else {
                0.0
            };
            let (icon_path, badge_bg, icon_color) = match toast.tone {
                ToastTone::Success => ("icons/check.svg", p.diff_add_bg, p.diff_add_fg),
                ToastTone::Info => ("icons/bolt.svg", p.signal_soft, p.signal_soft_fg),
            };
            let toast_id = toast.id;
            let interactive = !toast.dismissing;

            cards.push(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "motion-shell-toast-{toast_id}"
                    ))))
                    .absolute()
                    .left(px(exit_dx))
                    .right(px(-exit_dx))
                    .bottom(px((base_y - enter_dy).max(0.0)))
                    .h(px(TOAST_CARD_HEIGHT_PX))
                    .px_3()
                    .rounded(px(9.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line_strong)
                    .opacity(alpha)
                    .shadow(vec![BoxShadow {
                        color: shadow_color.into(),
                        offset: point(px(0.), px(6.)),
                        blur_radius: px(16.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2p5()
                    .when(interactive, |d| {
                        d.occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .size(px(24.))
                                    .rounded(px(6.))
                                    .bg(badge_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        svg()
                                            .path(icon_path)
                                            .size(px(12.5))
                                            .text_color(icon_color),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(p.ink_1)
                                            .truncate()
                                            .child(toast.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.ink_3)
                                            .truncate()
                                            .child(toast.detail.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "motion-shell-toast-dismiss-{toast_id}"
                            ))))
                            .flex_shrink_0()
                            .size(px(22.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(interactive, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.motion_lab_dismiss_toast(toast_id, cx);
                                        }),
                                    )
                            })
                            .child(
                                svg()
                                    .path("icons/close.svg")
                                    .size(px(11.5))
                                    .text_color(p.ink_3),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if cards.is_empty() {
            return None;
        }

        let stack_h = max_bottom + TOAST_CARD_HEIGHT_PX + 12.0;
        let stack = div()
            .id("motion-shell-toast-stack")
            .absolute()
            .right(px(16.))
            .bottom(px(16.))
            .w(px(toast_w))
            .h(px(stack_h))
            .children(cards);

        Some(deferred(stack).with_priority(7).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_lab::MotionLab;

    #[test]
    fn settings_dialog_transitions_interruptibly_and_snaps_in_crisp_or_reduced() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        assert!(!lab.is_settings_open());
        assert!(!lab.should_request_display_frame(t0, false));

        // Fluid entrance animates and settles cleanly.
        lab.feedback.open_settings(t0, ShellMotionMode::Fluid, false);
        assert!(lab.is_settings_open());
        assert!(lab.should_request_display_frame(t0, false));

        let t_mid = t0 + Duration::from_millis(60);
        let mid_vis = lab
            .feedback
            .settings_visuals(t_mid, ShellMotionMode::Fluid, false);
        assert!(mid_vis.visible && mid_vis.interactive && mid_vis.animating);
        assert!(mid_vis.opacity > 0.0 && mid_vis.opacity < 1.0);
        assert!(mid_vis.slide_y_px > 0.0 && mid_vis.slide_y_px < SETTINGS_SLIDE_PX);

        // Mid-flight close preserves position continuity and settles to unmounted.
        assert!(lab.close_settings(t_mid, false));
        let turn_vis = lab
            .feedback
            .settings_visuals(t_mid, ShellMotionMode::Fluid, false);
        assert!(turn_vis.visible && !turn_vis.interactive);
        assert!((turn_vis.progress - mid_vis.progress).abs() < 1e-4);

        let t_closed = t_mid + Duration::from_millis(200);
        let closed_vis = lab
            .feedback
            .settings_visuals(t_closed, ShellMotionMode::Fluid, false);
        assert!(!closed_vis.visible && !closed_vis.animating);
        assert!(!lab.should_request_display_frame(t_closed, false));

        // Crisp mode and reduced motion settle instantaneously with zero display frames.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_closed, false);
        lab.feedback
            .open_settings(t_closed, ShellMotionMode::Crisp, false);
        assert_eq!(
            lab.feedback
                .settings_visuals(t_closed, ShellMotionMode::Crisp, false),
            OverlayTransitionVisuals::instant(true)
        );
        assert!(!lab.should_request_display_frame(t_closed, false));

        lab.set_shell_mode(ShellMotionMode::Fluid, t_closed, true);
        assert!(lab.close_settings(t_closed, true));
        assert_eq!(
            lab.feedback
                .settings_visuals(t_closed, ShellMotionMode::Fluid, true),
            OverlayTransitionVisuals::instant(false)
        );
        assert!(!lab.should_request_display_frame(t_closed, true));
    }

    #[test]
    fn settings_key_routing_respects_command_palette_and_keyboard_navigation() {
        let parse = |s: &'static str| Keystroke::parse(s).expect("valid keystroke");

        // Closed settings never intercepts keystrokes.
        assert_eq!(route_settings_dialog_keystroke(&parse("escape"), false, false), None);
        // Command palette always outranks Settings dialog.
        assert_eq!(route_settings_dialog_keystroke(&parse("escape"), true, true), None);

        // Open settings routes Escape, Ctrl+K, Tab/Shift+Tab, arrows, Enter/Space, and consumes typing.
        assert_eq!(
            route_settings_dialog_keystroke(&parse("escape"), false, true),
            Some(SettingsKeyIntent::Dismiss)
        );
        assert_eq!(
            route_settings_dialog_keystroke(&parse("ctrl-k"), false, true),
            Some(SettingsKeyIntent::ToggleCommandPalette)
        );
        assert_eq!(
            route_settings_dialog_keystroke(&parse("tab"), false, true),
            Some(SettingsKeyIntent::MoveFocus(1))
        );
        assert_eq!(
            route_settings_dialog_keystroke(&parse("shift-tab"), false, true),
            Some(SettingsKeyIntent::MoveFocus(-1))
        );
        assert_eq!(
            route_settings_dialog_keystroke(&parse("left"), false, true),
            Some(SettingsKeyIntent::StepOption(-1))
        );
        assert_eq!(
            route_settings_dialog_keystroke(&parse("right"), false, true),
            Some(SettingsKeyIntent::StepOption(1))
        );
        assert_eq!(
            route_settings_dialog_keystroke(&parse("enter"), false, true),
            Some(SettingsKeyIntent::ActivateFocused)
        );
        assert_eq!(
            route_settings_dialog_keystroke(&parse("a"), false, true),
            Some(SettingsKeyIntent::Consume)
        );
    }

    #[test]
    fn stacked_toasts_push_on_completion_preview_reflow_and_auto_dismiss() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Simulated response completion pushes a completion toast when enabled.
        let run1 = lab.start_shell_send("Check toast hook", t0, false).unwrap();
        let t_done = t0 + Duration::from_millis(120);
        assert!(lab.complete_shell_run(run1, t_done, false));
        assert_eq!(lab.feedback.active_toast_count(), 1);
        let first_id = lab.feedback.toasts[0].id;
        assert!(lab.feedback.toasts[0].title.contains("finished"));

        // Manual preview stacks cleanly at slot 0 and reflows the older toast up by one slot step.
        let t_prev = t_done + Duration::from_millis(220);
        let second_id = lab
            .feedback
            .push_preview_toast(t_prev, ShellMotionMode::Fluid, false);
        assert_eq!(lab.feedback.active_toast_count(), 2);
        let first_mid_y = lab
            .feedback
            .toasts
            .iter()
            .find(|t| t.id == first_id)
            .unwrap()
            .sample_y(t_prev + Duration::from_millis(50), false);
        assert!(first_mid_y > 0.0 && first_mid_y < TOAST_SLOT_STEP_PX);
        let first_settled_y = lab
            .feedback
            .toasts
            .iter()
            .find(|t| t.id == first_id)
            .unwrap()
            .sample_y(t_prev + Duration::from_millis(220), false);
        assert!((first_settled_y - TOAST_SLOT_STEP_PX).abs() < 0.01);

        // Manually dismissing the newest toast smoothly reflows the older toast back to slot 0.
        let t_dismiss = t_prev + Duration::from_millis(250);
        assert!(
            lab.feedback
                .dismiss_toast(second_id, t_dismiss, ShellMotionMode::Fluid, false)
        );
        assert_eq!(lab.feedback.active_toast_count(), 1);
        let reflow_mid = lab
            .feedback
            .toasts
            .iter()
            .find(|t| t.id == first_id)
            .unwrap()
            .sample_y(t_dismiss + Duration::from_millis(50), false);
        assert!(reflow_mid > 0.0 && reflow_mid < TOAST_SLOT_STEP_PX);
        let t_after_reflow = t_dismiss + Duration::from_millis(240);
        assert!(lab.feedback.prune_settled(t_after_reflow, false));
        assert_eq!(lab.feedback.toasts.len(), 1);
        assert_eq!(lab.feedback.toasts[0].sample_y(t_after_reflow, false), 0.0);
        assert!(!lab.should_request_display_frame(t_after_reflow, false));

        // Auto-dismiss expires due toasts after configured duration preset.
        let t_expired = t_done + lab.feedback.prefs.toast_duration.duration() + Duration::from_millis(10);
        assert!(
            lab.feedback
                .expire_due_toasts(t_expired, ShellMotionMode::Fluid, false)
        );
        assert_eq!(lab.feedback.active_toast_count(), 0);
        let t_pruned = t_expired + Duration::from_millis(200);
        assert!(lab.feedback.prune_settled(t_pruned, false));
        assert!(lab.feedback.toasts.is_empty());

        // Disabling completion notifications suppresses completion toasts locally.
        lab.feedback.prefs.show_completion_toasts = false;
        let run2 = lab.start_shell_send("Silent completion", t_pruned, false).unwrap();
        assert!(lab.complete_shell_run(run2, t_pruned + Duration::from_millis(50), false));
        assert!(lab.feedback.toasts.is_empty());
    }

    #[test]
    fn startup_reveal_is_replayable_finite_in_fluid_and_instant_in_crisp_or_reduced() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Launch reveal animates in Fluid and settles cleanly without idle frames.
        assert!(
            lab.feedback
                .start_startup_reveal(false, t0, ShellMotionMode::Fluid, false)
        );
        assert!(lab.should_request_display_frame(t0 + Duration::from_millis(100), false));
        let mid = lab
            .feedback
            .startup
            .visuals(t0 + Duration::from_millis(200), ShellMotionMode::Fluid, false);
        assert!(mid.visible && mid.overlay_opacity > 0.5);

        let done = t0 + Duration::from_millis(STARTUP_REVEAL_FLUID_MS as u64 + 10);
        let end = lab
            .feedback
            .startup
            .visuals(done, ShellMotionMode::Fluid, false);
        assert!(!end.visible && end.progress == 1.0);
        assert!(!lab.should_request_display_frame(done, false));

        // Replay works even when startup_reveal_on_launch is toggled off.
        lab.feedback.prefs.startup_reveal_on_launch = false;
        assert!(
            !lab.feedback
                .start_startup_reveal(false, done, ShellMotionMode::Fluid, false)
        );
        assert!(
            lab.feedback
                .start_startup_reveal(true, done, ShellMotionMode::Fluid, false)
        );
        assert!(lab.should_request_display_frame(done + Duration::from_millis(40), false));

        // Crisp and reduced motion settle instantaneously with zero animation frames.
        assert!(
            !lab.feedback
                .start_startup_reveal(true, done, ShellMotionMode::Crisp, false)
        );
        assert!(
            !lab.feedback
                .startup
                .visuals(done, ShellMotionMode::Crisp, false)
                .visible
        );
        assert!(
            !lab.feedback
                .start_startup_reveal(true, done, ShellMotionMode::Fluid, true)
        );
        assert!(!lab.should_request_display_frame(done, true));
    }

    #[test]
    fn startup_reveal_uses_opaque_surface_and_fades_skeleton_before_revealing_workspace() {
        use crate::config::{AppearanceSettings, SurfaceTheme};

        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        assert!(
            lab.feedback
                .start_startup_reveal(true, t0, ShellMotionMode::Fluid, false)
        );

        let themes = [
            SurfaceTheme::AmoledPureBlack,
            SurfaceTheme::ObsidianCharcoal,
            SurfaceTheme::MidnightSlate,
            SurfaceTheme::PaperLight,
        ];
        let palettes: Vec<OledPalette> = themes
            .iter()
            .map(|&theme| {
                OledPalette::from_appearance(&AppearanceSettings {
                    theme,
                    ..AppearanceSettings::default()
                })
            })
            .collect();

        // Sweep the full timeline in 5ms steps: skeleton and workspace reveal must NEVER overlap.
        let mut saw_loading = false;
        let mut saw_skeleton_fade = false;
        let mut saw_reveal = false;
        let mut prev_fade_skeleton = 1.0_f32;
        let mut prev_reveal_surface = 1.0_f32;

        for step_ms in (0..=(STARTUP_REVEAL_FLUID_MS as u64 + 40)).step_by(5) {
            let t = t0 + Duration::from_millis(step_ms);
            let vis = lab
                .feedback
                .startup
                .visuals(t, ShellMotionMode::Fluid, false);

            // Non-overlap invariant: whenever skeleton is visible at all, the surface is 100% opaque.
            if vis.skeleton_opacity > 0.0 {
                assert_eq!(
                    vis.surface_opacity, 1.0,
                    "surface became transparent while skeleton was still visible at {step_ms}ms"
                );
                for p in &palettes {
                    let bg = compute_startup_surface_bg(p, vis);
                    assert_eq!(bg.a, 1.0);
                    assert_eq!(bg.r, p.bg_0.r);
                    assert_eq!(bg.g, p.bg_0.g);
                    assert_eq!(bg.b, p.bg_0.b);
                }
            }
            if vis.surface_opacity < 1.0 {
                assert_eq!(
                    vis.skeleton_opacity, 0.0,
                    "skeleton remained non-zero while workspace was revealing at {step_ms}ms"
                );
                assert!(!vis.show_skeleton());
            }

            match vis.phase {
                StartupRevealPhase::Loading => {
                    saw_loading = true;
                    assert!(vis.visible);
                    assert_eq!(vis.surface_opacity, 1.0);
                    assert!(lab.should_request_display_frame(t, false));
                }
                StartupRevealPhase::SkeletonFadeOut => {
                    saw_skeleton_fade = true;
                    assert!(vis.visible);
                    assert_eq!(vis.surface_opacity, 1.0);
                    assert!(vis.skeleton_opacity <= prev_fade_skeleton + 1e-4);
                    prev_fade_skeleton = vis.skeleton_opacity;
                    assert!(lab.should_request_display_frame(t, false));
                }
                StartupRevealPhase::WorkspaceReveal => {
                    saw_reveal = true;
                    assert_eq!(vis.skeleton_opacity, 0.0);
                    assert!(!vis.show_skeleton());
                    assert!(vis.surface_opacity <= prev_reveal_surface + 1e-4);
                    prev_reveal_surface = vis.surface_opacity;
                    assert!(lab.should_request_display_frame(t, false));
                }
                StartupRevealPhase::Settled => {
                    assert!(!vis.visible);
                    assert_eq!(vis.surface_opacity, 0.0);
                    assert_eq!(vis.skeleton_opacity, 0.0);
                    assert!(!lab.should_request_display_frame(t, false));
                }
            }
        }

        assert!(saw_loading && saw_skeleton_fade && saw_reveal);

        // Clean handoff beat right before WorkspaceReveal: opaque surface with skeleton fully gone.
        let handoff = lab.feedback.startup.visuals(
            t0 + Duration::from_millis(STARTUP_SKELETON_FADE_END_MS as u64 + 10),
            ShellMotionMode::Fluid,
            false,
        );
        assert_eq!(handoff.phase, StartupRevealPhase::SkeletonFadeOut);
        assert_eq!(handoff.surface_opacity, 1.0);
        assert_eq!(handoff.skeleton_opacity, 0.0);
        assert!(!handoff.show_skeleton());
    }

    #[test]
    fn repeated_replay_from_settings_clears_dimmer_guards_timers_and_preserves_state() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Mutate workspace & feedback state that replay must preserve.
        assert!(lab.select_shell_session(1, t0, false));
        lab.set_sidebar_open(false, t0, false);
        lab.feedback.prefs.show_completion_toasts = false;
        lab.feedback.prefs.toast_duration = ToastDurationPreset::Long;
        lab.feedback.prefs.startup_reveal_on_launch = false;
        let run_id = lab.start_shell_send("Preserve turn across replay", t0, false).unwrap();
        assert!(lab.complete_shell_run(run_id, t0 + Duration::from_millis(40), false));
        let toast_id = lab
            .feedback
            .push_preview_toast(t0 + Duration::from_millis(50), ShellMotionMode::Fluid, false);

        // Wait for setup animations (sidebar, turn, toast) to settle so frame checks isolate startup replay.
        let t1 = t0 + Duration::from_millis(600);
        assert!(!lab.should_request_display_frame(t1, false));

        // Open Settings, then trigger Replay #1: Settings & backdrop dimmer unmount immediately.
        lab.feedback.open_settings(t1, ShellMotionMode::Fluid, false);
        assert!(lab.is_settings_open());
        let (was_open_1, animated_1) = lab
            .feedback
            .replay_startup_from_settings(t1 + Duration::from_millis(30), ShellMotionMode::Fluid, false);
        assert!(was_open_1 && animated_1);
        let gen1 = lab.feedback.startup.generation;
        assert!(!lab.is_settings_open());
        let settings_vis_1 = lab.feedback.settings_visuals(
            t1 + Duration::from_millis(30),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(!settings_vis_1.visible);
        assert_eq!(settings_vis_1.backdrop_opacity_scale, 0.0);
        assert!(lab.should_request_display_frame(t1 + Duration::from_millis(60), false));

        // Open Settings again mid-replay: previous startup reveal snaps cleanly and stale timer is ignored.
        let t2 = t1 + Duration::from_millis(180);
        lab.feedback.open_settings(t2, ShellMotionMode::Fluid, false);
        assert!(!lab.feedback.startup.visuals(t2, ShellMotionMode::Fluid, false).visible);
        assert!(!lab.feedback.startup.finish_generation(gen1));

        // Trigger Replay #2: fresh generation runs full sequence and settles cleanly via finish_generation.
        let t3 = t2 + Duration::from_millis(40);
        let (was_open_2, animated_2) = lab
            .feedback
            .replay_startup_from_settings(t3, ShellMotionMode::Fluid, false);
        assert!(was_open_2 && animated_2);
        let gen2 = lab.feedback.startup.generation;
        assert_ne!(gen2, gen1);
        assert!(
            !lab.feedback
                .settings_visuals(t3, ShellMotionMode::Fluid, false)
                .visible
        );
        assert!(lab.should_request_display_frame(t3 + Duration::from_millis(10), false));
        assert!(lab.feedback.startup.finish_generation(gen2));
        assert!(!lab.feedback.startup.finish_generation(gen2));
        assert!(!lab.feedback.startup.visuals(t3, ShellMotionMode::Fluid, false).visible);
        assert!(!lab.should_request_display_frame(t3 + Duration::from_millis(10), false));

        // Normal Settings dismiss settles cleanly via generation-guarded finish_settings_close (no stuck dimmer).
        let t4 = t3 + Duration::from_millis(100);
        lab.feedback.open_settings(t4, ShellMotionMode::Fluid, false);
        assert!(lab.close_settings(t4 + Duration::from_millis(20), false));
        let close_gen = lab.feedback.settings_close_gen;
        assert!(lab.feedback.finish_settings_close(close_gen));
        assert!(
            !lab.feedback
                .settings_visuals(t4 + Duration::from_millis(20), ShellMotionMode::Fluid, false)
                .visible
        );

        // Reduced motion replay dismisses Settings with zero dimmer and zero display frames.
        let t5 = t4 + Duration::from_millis(200);
        lab.feedback.open_settings(t5, ShellMotionMode::Fluid, true);
        let (was_open_red, animated_red) = lab
            .feedback
            .replay_startup_from_settings(t5, ShellMotionMode::Fluid, true);
        assert!(was_open_red && !animated_red);
        assert!(
            !lab.feedback
                .settings_visuals(t5, ShellMotionMode::Fluid, true)
                .visible
        );
        assert!(
            !lab.feedback
                .startup
                .visuals(t5, ShellMotionMode::Fluid, true)
                .visible
        );
        assert!(!lab.should_request_display_frame(t5, true));

        // All workspace & feedback state was preserved across every replay.
        assert_eq!(lab.active_session_idx(), 1);
        assert!(!lab.sidebar_open);
        assert!(!lab.feedback.prefs.show_completion_toasts);
        assert_eq!(lab.feedback.prefs.toast_duration, ToastDurationPreset::Long);
        assert!(!lab.feedback.prefs.startup_reveal_on_launch);
        assert!(lab.shell_turns.iter().any(|t| t.run_id == run_id));
        assert!(lab.feedback.toasts.iter().any(|t| t.id == toast_id));
    }

    #[test]
    fn settings_dialog_directional_shadow_and_toggle_selection_feedback() {
        assert!(SETTINGS_CLOSE_FLUID_MS < SETTINGS_OPEN_FLUID_MS);
        assert!((130.0..=180.0).contains(&SETTINGS_TOGGLE_FLUID_MS));

        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        let base_shadow = rgba(0x00000078);

        // Directional shadow tracks Settings visibility on open and faster exit.
        lab.feedback.open_settings(t0, ShellMotionMode::Fluid, false);
        let early = lab
            .feedback
            .settings_visuals(t0 + Duration::from_millis(30), ShellMotionMode::Fluid, false);
        let settled = lab
            .feedback
            .settings_visuals(t0 + Duration::from_millis(220), ShellMotionMode::Fluid, false);
        let s_early = compute_overlay_shadow(base_shadow, 10.0, 24.0, early);
        let s_settled = compute_overlay_shadow(base_shadow, 10.0, 24.0, settled);
        let s_instant =
            compute_overlay_shadow(base_shadow, 10.0, 24.0, OverlayTransitionVisuals::instant(true));
        let early_y: f32 = s_early.offset.y.into();
        let settled_y: f32 = s_settled.offset.y.into();
        let early_blur: f32 = s_early.blur_radius.into();
        let settled_blur: f32 = s_settled.blur_radius.into();
        assert!(early.shadow_opacity_scale > 0.0 && early.shadow_opacity_scale < 1.0);
        assert!(early_y > 0.0 && early_y < settled_y);
        assert!(early_blur < settled_blur);
        assert_eq!(s_settled, s_instant);

        let t_open = t0 + Duration::from_millis(220);
        assert!(!lab.should_request_display_frame(t_open, false));

        // Toggle thumb feedback animates smoothly on click/keyboard and handles mid-flight reversal.
        assert!(!lab.feedback.toggle_completion_toasts(
            t_open,
            ShellMotionMode::Fluid,
            false
        ));
        let t_mid = t_open + Duration::from_millis(45);
        assert!(lab.should_request_display_frame(t_mid, false));
        let mid_thumb = lab
            .feedback
            .sample_completion_toggle(t_mid, ShellMotionMode::Fluid, false);
        assert!(mid_thumb > 0.0 && mid_thumb < 1.0);

        // Interrupt mid-flight back to ON: continuity preserved (no jump to 0.0 or 1.0).
        assert!(lab.feedback.toggle_completion_toasts(
            t_mid,
            ShellMotionMode::Fluid,
            false
        ));
        let turn_thumb = lab
            .feedback
            .sample_completion_toggle(t_mid, ShellMotionMode::Fluid, false);
        assert!((turn_thumb - mid_thumb).abs() < 1e-4);

        let t_settled_toggle = t_mid + Duration::from_millis(200);
        assert_eq!(
            lab.feedback
                .sample_completion_toggle(t_settled_toggle, ShellMotionMode::Fluid, false),
            1.0
        );
        assert!(!lab.should_request_display_frame(t_settled_toggle, false));

        // Toast duration segmented selection animates cleanly on step (keyboard) & set (click).
        assert_eq!(
            lab.feedback
                .step_toast_duration(1, t_settled_toggle, ShellMotionMode::Fluid, false),
            ToastDurationPreset::Long
        );
        let t_dur_mid = t_settled_toggle + Duration::from_millis(45);
        assert!(lab.should_request_display_frame(t_dur_mid, false));
        let std_mid = lab.feedback.sample_toast_duration_selection(
            ToastDurationPreset::Standard.index(),
            t_dur_mid,
            ShellMotionMode::Fluid,
            false,
        );
        let long_mid = lab.feedback.sample_toast_duration_selection(
            ToastDurationPreset::Long.index(),
            t_dur_mid,
            ShellMotionMode::Fluid,
            false,
        );
        assert!(std_mid > 0.0 && std_mid < 1.0);
        assert!(long_mid > 0.0 && long_mid < 1.0);

        // Interrupt to Short via direct click selection and verify settle with zero idle frames.
        assert!(lab.feedback.set_toast_duration(
            ToastDurationPreset::Short,
            t_dur_mid,
            ShellMotionMode::Fluid,
            false
        ));
        let t_dur_done = t_dur_mid + Duration::from_millis(200);
        assert_eq!(
            lab.feedback.sample_toast_duration_selection(
                ToastDurationPreset::Short.index(),
                t_dur_done,
                ShellMotionMode::Fluid,
                false
            ),
            1.0
        );
        assert_eq!(
            lab.feedback.sample_toast_duration_selection(
                ToastDurationPreset::Long.index(),
                t_dur_done,
                ShellMotionMode::Fluid,
                false
            ),
            0.0
        );
        assert!(!lab.should_request_display_frame(t_dur_done, false));

        // Crisp and reduced motion settle toggle & selection feedback instantaneously.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_dur_done, false);
        assert!(!lab.feedback.toggle_startup_reveal_on_launch(
            t_dur_done,
            ShellMotionMode::Crisp,
            false
        ));
        assert_eq!(
            lab.feedback
                .sample_startup_toggle(t_dur_done, ShellMotionMode::Crisp, false),
            0.0
        );
        assert!(!lab.should_request_display_frame(t_dur_done, false));

        lab.set_shell_mode(ShellMotionMode::Fluid, t_dur_done, true);
        assert!(lab.feedback.toggle_startup_reveal_on_launch(
            t_dur_done,
            ShellMotionMode::Fluid,
            true
        ));
        assert_eq!(
            lab.feedback
                .sample_startup_toggle(t_dur_done, ShellMotionMode::Fluid, true),
            1.0
        );
        assert!(!lab.should_request_display_frame(t_dur_done, true));
    }
}
