//! Local comparison only. Neither lane changes the user's animation policy.
use super::*;
use crate::model::Provider;
use crate::motion_lab_popovers::{
    DemoModelOption, OverlayTransitionVisuals, PaletteCloseSnapshot, ShellEscapeOutcome,
    ShellModelPopoverState, ShellPaletteTransitionState, demo_model_index_for_name,
    demo_model_option, resolve_shell_escape_target, route_full_window_keystroke_with_popovers,
};
use crate::ui::motion::{
    ComposerHeightTrack, HighlightRect, SlidingHighlightTrack, bounds_capture_canvas,
    render_sliding_highlight,
};
use crate::ui::transcript_nav::{
    decide_streaming_auto_follow, next_auto_follow_after_pointer_release,
    next_auto_follow_after_scroll,
};
use gpui_kit::{
    Bounds, BoxShadow, HighlightStyle, Hsla, MouseDownEvent, Pixels, ScrollEvent, Stateful,
    StyledText, Transformation, component::tooltip::Tooltip, rgba,
};
use gpui_kit::base::animation::cubic_bezier;
use std::time::Instant;

#[path = "motion_lab_transcript.rs"]
mod transcript;
use transcript::{
    ToolCardId, TranscriptLabState, compute_turn_arrival_visuals, compute_turn_removal_visuals,
    estimate_turn_collapse_height_px,
};
#[path = "motion_lab_feedback.rs"]
pub(crate) mod feedback;
#[path = "motion_lab_compare.rs"]
mod compare_demo;

const PROMPT: &str = "Review my changes";
const WORK: Duration = Duration::from_secs(3);

pub(super) const SHELL_THINKING_DURATION: Duration = Duration::from_millis(1300);
pub(super) const SHELL_STREAM_TARGET_MS: u64 = 3400;
pub(super) const SHELL_SETTLE_DELAY_MS: u64 = 180;
pub(super) const SHELL_MAX_RUN_LIFETIME: Duration = Duration::from_secs(10);
pub(super) const SHELL_HANDOFF_FLUID_MS: f32 = 200.0;
pub(super) const SHELL_CHUNK_SETTLE_FLUID_MS: f32 = 140.0;

pub(super) const CRISP_SIDEBAR_MS: f32 = 200.0;
pub(super) const FLUID_SIDEBAR_MS: f32 = 500.0;

pub(super) const SHELL_COMPOSER_MIN_ROWS: usize = 1;
pub(super) const SHELL_COMPOSER_MAX_ROWS: usize = 5;
pub(super) const SHELL_COMPOSER_PLACEHOLDER: &str =
    "Direct this session (Enter to run, Shift+Enter for newline)…";
pub(crate) const SHELL_COMPOSER_MAX_WIDTH_PX: f32 = 925.0;
pub(crate) const SHELL_COMPOSER_CARD_HEIGHT_PX: f32 = 116.0;
pub(crate) const SHELL_COMPOSER_CARD_RADIUS_PX: f32 = 14.0;
pub(crate) const SHELL_COMPOSER_INPUT_HEIGHT_PX: f32 = 60.0;
pub(super) const SHELL_COMPOSER_INPUT_PAD_Y_PX: f32 = 14.0;
pub(super) const SHELL_COMPOSER_DEFAULT_LINE_HEIGHT_PX: f32 = 20.0;
pub(crate) const SHELL_COMPOSER_INPUT_PAD_LEFT_PX: f32 = 28.0;
pub(crate) const SHELL_COMPOSER_INPUT_PAD_RIGHT_PX: f32 = 16.0;
pub(crate) const SHELL_COMPOSER_TOOLBAR_HEIGHT_PX: f32 = 55.0;
pub(crate) const SHELL_COMPOSER_TOOLBAR_PAD_X_PX: f32 = 12.0;
pub(crate) const SHELL_COMPOSER_MODEL_PILL_H_PX: f32 = 30.0;
pub(crate) const SHELL_COMPOSER_AGENT_ICON_PX: f32 = 30.0;
pub(crate) const SHELL_COMPOSER_AGENT_CONNECTOR_PX: f32 = 12.0;
pub(crate) const SHELL_COMPOSER_ADD_BTN_PX: f32 = 30.0;
pub(super) const COMPOSER_GROW_FLUID_MS: f32 = 220.0;
pub(super) const COMPOSER_FOCUS_FLUID_MS: f32 = 220.0;
pub(super) const COMPOSER_WORKING_FLUID_MS: f32 = 240.0;
pub(super) const COMPOSER_READY_FLUID_MS: f32 = 180.0;
pub(super) const SHELL_TURN_ENTER_MS: f32 = 260.0;
pub(super) const SHELL_SESSION_SWITCH_FLUID_MS: f32 = 180.0;
pub(super) const SHELL_SESSION_SELECT_FLUID_MS: f32 = 200.0;
pub(super) const SHELL_CONTROL_HOVER_IN_FLUID_MS: f32 = 130.0;
pub(super) const SHELL_CONTROL_HOVER_OUT_FLUID_MS: f32 = 160.0;
pub(super) const SHELL_CONTROL_PRESS_IN_FLUID_MS: f32 = 75.0;
pub(super) const SHELL_CONTROL_PRESS_OUT_FLUID_MS: f32 = 175.0;

pub(super) const NARROW_BREAKPOINT_PX: f32 = crate::ui::layout::COMPACT_SESSIONS_DOCK_MIN_WIDTH_PX;
pub(super) const DESKTOP_RAIL_WIDTH_PX: f32 = 256.0;
pub(super) const MIN_DOCKED_RAIL_WIDTH_PX: f32 = crate::ui::layout::MIN_SESSIONS_WIDTH_PX;
pub(super) const ANCHORED_TOGGLE_X_PX: f32 = 12.0;
pub(super) const ANCHORED_CLUSTER_WIDTH_PX: f32 = 72.0;
pub(super) const CHAT_CONTENT_MAX_WIDTH_PX: f32 = 720.0;

/// Checks CLI arguments (excluding binary name) for the `--motion-lab` QA launch flag.
pub(super) fn parse_launch_motion_lab_args<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == "--motion-lab")
}

pub(super) fn should_launch_full_window_from_env() -> bool {
    parse_launch_motion_lab_args(std::env::args().skip(1))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ShellMotionMode {
    Crisp,
    #[default]
    Fluid,
}

impl ShellMotionMode {
    pub(super) const ALL: [Self; 2] = [Self::Crisp, Self::Fluid];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Crisp => "Crisp",
            Self::Fluid => "Fluid",
        }
    }

    pub(super) fn spec_label(self, reduced: bool) -> &'static str {
        if reduced {
            return "Instant · reduced motion";
        }
        match self {
            Self::Crisp => "200ms · ease_drawer · static header",
            Self::Fluid => "500ms · cubic-bezier(0.30, 0.18, 0.32, 1) · Fluid micro",
        }
    }

    pub(super) fn base_duration_ms(self) -> f32 {
        match self {
            Self::Crisp => CRISP_SIDEBAR_MS,
            Self::Fluid => FLUID_SIDEBAR_MS,
        }
    }
}

/// Expo-out curve for Fluid micro-interactions, stream handoff, and panel reveals (`cubic-bezier(0.16, 1, 0.3, 1)`).
pub(super) fn fluid_sidebar_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    cubic_bezier(0.16, 1.0, 0.3, 1.0)(t)
}

/// Less aggressive ease-out curve dedicated to 500ms Fluid pane slides (`cubic-bezier(0.30, 0.18, 0.32, 1.0)`).
/// Shared by both sidebar and inspector `SidebarTrack`s; identical in both open and close directions with zero overshoot.
pub(super) fn fluid_pane_ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    cubic_bezier(0.30, 0.18, 0.32, 1.0)(t)
}

/// Single shared eased progress track for sidebar & shell choreography with smooth reversals.
#[derive(Debug, Clone)]
pub(super) struct SidebarTrack {
    start: Option<Instant>,
    from: f32,
    target: f32,
    duration_ms: f32,
    mode: ShellMotionMode,
}

impl Default for SidebarTrack {
    fn default() -> Self {
        Self {
            start: None,
            from: 1.0,
            target: 1.0,
            duration_ms: FLUID_SIDEBAR_MS,
            mode: ShellMotionMode::Fluid,
        }
    }
}

impl SidebarTrack {
    pub(super) fn settled(open: bool, mode: ShellMotionMode) -> Self {
        let pos = if open { 1.0 } else { 0.0 };
        Self {
            start: None,
            from: pos,
            target: pos,
            duration_ms: mode.base_duration_ms(),
            mode,
        }
    }

    pub(super) fn sample(&self, now: Instant, reduced: bool) -> f32 {
        if reduced {
            return self.target;
        }
        let Some(start) = self.start else {
            return self.target;
        };
        if self.duration_ms <= 0.0 {
            return self.target;
        }
        let raw_t = (now.saturating_duration_since(start).as_secs_f32() * 1000.0 / self.duration_ms)
            .clamp(0.0, 1.0);
        if raw_t >= 1.0 {
            return self.target;
        }
        let eased = match self.mode {
            ShellMotionMode::Crisp => ease_drawer()(raw_t),
            ShellMotionMode::Fluid => fluid_pane_ease(raw_t),
        };
        self.from + (self.target - self.from) * eased
    }

    #[allow(dead_code)]
    pub(super) fn target_open(&self) -> bool {
        self.target > 0.5
    }

    pub(super) fn is_animating(&self, now: Instant, reduced: bool) -> bool {
        if reduced {
            return false;
        }
        self.start
            .is_some_and(|s| now.saturating_duration_since(s).as_secs_f32() * 1000.0 < self.duration_ms)
    }

    pub(super) fn set_open(
        &mut self,
        open: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        let current = self.sample(now, reduced);
        let new_target = if open { 1.0 } else { 0.0 };
        self.mode = mode;

        if reduced || (new_target - current).abs() < 1e-4 {
            self.from = new_target;
            self.target = new_target;
            self.start = None;
            self.duration_ms = mode.base_duration_ms();
            return;
        }

        let base_ms = mode.base_duration_ms();
        let distance = (new_target - current).abs().clamp(0.0, 1.0);
        // Exact base_ms (500ms Fluid, 200ms Crisp) on full travel; proportionally tighter on mid-flight reversal.
        let scaled_ms = base_ms * (0.45 + 0.55 * distance);
        self.from = current;
        self.target = new_target;
        self.duration_ms = scaled_ms;
        self.start = Some(now);
    }

    pub(super) fn set_mode(&mut self, mode: ShellMotionMode, now: Instant, reduced: bool) {
        if self.mode == mode {
            return;
        }
        let open = self.target > 0.5;
        if self.is_animating(now, reduced) {
            self.set_open(open, now, mode, reduced);
        } else {
            self.mode = mode;
            self.from = self.target;
            self.start = None;
            self.duration_ms = mode.base_duration_ms();
        }
    }
}

#[path = "motion_lab_panels.rs"]
mod motion_lab_panels;
#[path = "motion_lab_floating.rs"]
mod floating;
use floating::{FloatingPaneSide, ShellLayoutMode};

/// Complete frame geometry derived from a single shared eased progress `u`.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ShellFrameGeometry {
    pub(super) progress: f32,
    pub(super) is_narrow: bool,
    pub(super) compact_header: bool,
    pub(super) anchored_toggle_x: f32,
    pub(super) rail_content_w: f32,
    /// Single shared continuous slide offset (`0.0..=rail_content_w`) driving rail, divider, and workspace.
    pub(super) sidebar_offset_px: f32,
    pub(super) sidebar_clip_w: f32,
    pub(super) sidebar_docked_w: f32,
    pub(super) sidebar_content_shift_x: f32,
    pub(super) remaining_panel_w: f32,
    pub(super) content_pad_x: f32,
    /// Transcript column width derived smoothly from animated remaining width (capped at 720px).
    pub(super) chat_column_w: f32,
    /// Composer card width derived smoothly from animated remaining width (capped at 925px).
    pub(crate) composer_w: f32,
    pub(super) chat_center_x: f32,
    pub(super) overlay_backdrop_opacity: f32,
}

pub(super) fn compute_shell_geometry(
    viewport_w: f32,
    _mode: ShellMotionMode,
    raw_progress: f32,
    reduced: bool,
) -> ShellFrameGeometry {
    let vw = if viewport_w.is_finite() {
        viewport_w.max(320.0)
    } else {
        1160.0
    };
    let u = raw_progress.clamp(0.0, 1.0);
    let is_narrow = vw < NARROW_BREAKPOINT_PX;
    let compact_header = vw < 860.0;

    // Fixed inner width prevents text reflow and button squishing while the outer clip animates.
    let rail_content_w = if is_narrow {
        (vw - 56.0).clamp(212.0, 260.0)
    } else if vw < 860.0 {
        (vw * 0.30).clamp(MIN_DOCKED_RAIL_WIDTH_PX, DESKTOP_RAIL_WIDTH_PX)
    } else {
        DESKTOP_RAIL_WIDTH_PX
    };

    // One shared continuous offset drives the clipped rail, docked workspace split, and narrow overlay drawer.
    let sidebar_offset_px = rail_content_w * u;
    let sidebar_clip_w = sidebar_offset_px;
    let sidebar_docked_w = if is_narrow { 0.0 } else { sidebar_offset_px };
    let sidebar_content_shift_x = if reduced {
        0.0
    } else {
        sidebar_offset_px - rail_content_w
    };

    let remaining_panel_w = (vw - sidebar_docked_w).max(0.0);
    let content_pad_x = if is_narrow { 14.0 } else { 24.0 };
    // Smoothly derive chat & composer widths from actual animated remaining_panel_w so left
    // sidebar and right inspector resize the center workspace symmetrically without jumps.
    let usable_w = (remaining_panel_w - 2.0 * content_pad_x).max(0.0);
    let chat_column_w = usable_w.min(CHAT_CONTENT_MAX_WIDTH_PX);
    let composer_w = usable_w.min(SHELL_COMPOSER_MAX_WIDTH_PX);
    let chat_center_x = sidebar_docked_w + remaining_panel_w * 0.5;
    let overlay_backdrop_opacity = if is_narrow { 0.52 * u } else { 0.0 };

    ShellFrameGeometry {
        progress: u,
        is_narrow,
        compact_header,
        anchored_toggle_x: ANCHORED_TOGGLE_X_PX,
        rail_content_w,
        sidebar_offset_px,
        sidebar_clip_w,
        sidebar_docked_w,
        sidebar_content_shift_x,
        remaining_panel_w,
        content_pad_x,
        chat_column_w,
        composer_w,
        chat_center_x,
        overlay_backdrop_opacity,
    }
}

/// Minimum right clearance for the floating scroll-nav buttons (`right: 18px + 28px + 6px gap`).
pub(super) const TRANSCRIPT_NAV_CLEARANCE_PX: f32 = 52.0;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TranscriptColumnLayout {
    pub(super) pad_left: f32,
    pub(super) pad_right: f32,
    pub(super) transcript_col_w: f32,
    pub(super) left_edge_x: f32,
    pub(super) right_gap_px: f32,
}

/// Smoothly allocates transcript column width and floating scroll-nav right clearance from actual
/// `remaining_panel_w` without any discrete 28px jump at the 720px max-width cap.
/// Keeps `right_gap_px >= 52px` so nav buttons stay clear of text and smoothly restores symmetric
/// left/right margins once excess horizontal room is available.
pub(super) fn compute_transcript_column_layout(
    remaining_panel_w: f32,
    content_pad_x: f32,
) -> TranscriptColumnLayout {
    let pad_left = content_pad_x.max(0.0);
    let nav_clear_right = pad_left.max(TRANSCRIPT_NAV_CLEARANCE_PX);
    let available_w = (remaining_panel_w - pad_left - nav_clear_right).max(0.0);
    let transcript_col_w = available_w.min(CHAT_CONTENT_MAX_WIDTH_PX).max(160.0);
    let excess = (remaining_panel_w - pad_left - nav_clear_right - transcript_col_w).max(0.0);
    let pad_right = (nav_clear_right - excess).clamp(pad_left, nav_clear_right);
    let inner_free = (remaining_panel_w - pad_left - pad_right - transcript_col_w).max(0.0);
    let left_edge_x = pad_left + inner_free * 0.5;
    let right_gap_px = pad_right + inner_free * 0.5;
    TranscriptColumnLayout {
        pad_left,
        pad_right,
        transcript_col_w,
        left_edge_x,
        right_gap_px,
    }
}

/// Deterministic responsive single-toolbar layout for the restored Mu composer card.
/// Guarantees zero overlap between left (primary model pill + connected 30x30 icon agents + `[+]`)
/// and right (mic, paperclip, Build, burgundy Bypass, Engine: Pi, white circular send) while
/// keeping `[+]` reachable and the agent strip horizontally scrollable when space is tight.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ComposerToolbarLayout {
    pub(crate) card_w_px: f32,
    pub(crate) inner_w_px: f32,
    pub(crate) model_pill_max_w_px: f32,
    pub(crate) show_model_name: bool,
    pub(crate) show_model_effort: bool,
    pub(crate) connector_w_px: f32,
    pub(crate) pre_add_connector_w_px: f32,
    pub(crate) agents_content_w_px: f32,
    pub(crate) agent_viewport_max_w_px: f32,
    pub(crate) agents_scroll_needed: bool,
    pub(crate) add_btn_x_px: f32,
    pub(crate) add_btn_reachable: bool,
    pub(crate) cluster_gap_px: f32,
    pub(crate) right_gap_px: f32,
    pub(crate) right_cluster_w_px: f32,
    pub(crate) show_mic: bool,
    pub(crate) show_attach: bool,
    pub(crate) show_build_mode: bool,
    pub(crate) show_engine: bool,
    pub(crate) compact_engine_label: bool,
}

impl ComposerToolbarLayout {
    /// Realistic horizontal footprint of the primary model pill for anchoring agent popovers.
    pub(crate) fn estimated_model_pill_w_px(self) -> f32 {
        if !self.show_model_name {
            self.model_pill_max_w_px.min(34.0)
        } else if self.show_model_effort {
            self.model_pill_max_w_px.min(172.0)
        } else {
            self.model_pill_max_w_px.min(126.0)
        }
    }
}

pub(crate) fn compute_composer_toolbar_layout(
    composer_w: f32,
    chain_len: usize,
) -> ComposerToolbarLayout {
    let card_w_px = if composer_w.is_finite() {
        composer_w.clamp(240.0, SHELL_COMPOSER_MAX_WIDTH_PX)
    } else {
        SHELL_COMPOSER_MAX_WIDTH_PX
    };
    let inner_w_px = (card_w_px - 2.0 * SHELL_COMPOSER_TOOLBAR_PAD_X_PX).max(0.0);

    let (
        model_pill_max_w_px,
        show_model_name,
        show_model_effort,
        connector_w_px,
        pre_add_connector_w_px,
        cluster_gap_px,
        right_gap_px,
        show_mic,
        show_attach,
        show_build_mode,
        show_engine,
        compact_engine_label,
    ) = if inner_w_px >= 640.0 {
        (
            196.0,
            true,
            true,
            SHELL_COMPOSER_AGENT_CONNECTOR_PX,
            SHELL_COMPOSER_AGENT_CONNECTOR_PX,
            10.0,
            6.0,
            true,
            true,
            true,
            true,
            false,
        )
    } else if inner_w_px >= 540.0 {
        (
            164.0,
            true,
            true,
            SHELL_COMPOSER_AGENT_CONNECTOR_PX,
            10.0,
            8.0,
            4.0,
            true,
            true,
            true,
            true,
            true,
        )
    } else if inner_w_px >= 480.0 {
        (130.0, true, false, 10.0, 10.0, 6.0, 4.0, true, true, true, true, true)
    } else if inner_w_px >= 410.0 {
        (110.0, true, false, 10.0, 8.0, 6.0, 4.0, true, true, true, false, true)
    } else if inner_w_px >= 312.0 {
        (96.0, true, false, 8.0, 8.0, 6.0, 4.0, true, false, false, false, true)
    } else {
        (34.0, false, false, 8.0, 8.0, 6.0, 4.0, false, false, false, false, true)
    };

    let mut right_items_w = 0.0_f32;
    let mut right_count = 0usize;
    let mut add_right = |w: f32| {
        if right_count > 0 {
            right_items_w += right_gap_px;
        }
        right_items_w += w;
        right_count += 1;
    };
    if show_mic {
        add_right(28.0);
    }
    if show_attach {
        add_right(28.0);
    }
    if show_build_mode {
        add_right(48.0);
    }
    // Burgundy Bypass pill is always visible.
    add_right(62.0);
    if show_engine {
        add_right(if compact_engine_label { 34.0 } else { 82.0 });
    }
    // White circular send/stop button is always visible.
    add_right(30.0);
    let right_cluster_w_px = right_items_w;

    let lead_connector_w = if chain_len > 0 { connector_w_px } else { 0.0 };
    let agents_content_w_px = if chain_len == 0 {
        0.0
    } else {
        chain_len as f32 * SHELL_COMPOSER_AGENT_ICON_PX
            + (chain_len - 1) as f32 * connector_w_px
    };

    let fixed_left_w = model_pill_max_w_px
        + lead_connector_w
        + pre_add_connector_w_px
        + SHELL_COMPOSER_ADD_BTN_PX;
    let available_for_agents =
        (inner_w_px - fixed_left_w - cluster_gap_px - right_cluster_w_px).max(0.0);

    let agent_viewport_max_w_px = if chain_len == 0 {
        0.0
    } else {
        available_for_agents
    };
    let rendered_agents_w = agents_content_w_px.min(agent_viewport_max_w_px);
    let agents_scroll_needed = agents_content_w_px > agent_viewport_max_w_px + 0.5;
    let add_btn_x_px =
        model_pill_max_w_px + lead_connector_w + rendered_agents_w + pre_add_connector_w_px;
    let left_total_w = add_btn_x_px + SHELL_COMPOSER_ADD_BTN_PX;
    let add_btn_reachable = left_total_w + cluster_gap_px + right_cluster_w_px <= inner_w_px + 0.5;

    ComposerToolbarLayout {
        card_w_px,
        inner_w_px,
        model_pill_max_w_px,
        show_model_name,
        show_model_effort,
        connector_w_px,
        pre_add_connector_w_px,
        agents_content_w_px,
        agent_viewport_max_w_px,
        agents_scroll_needed,
        add_btn_x_px,
        add_btn_reachable,
        cluster_gap_px,
        right_gap_px,
        right_cluster_w_px,
        show_mic,
        show_attach,
        show_build_mode,
        show_engine,
        compact_engine_label,
    }
}

#[derive(Clone, Copy)]
struct SampleSession {
    title: &'static str,
    group: &'static str,
    repo_branch: &'static str,
    age: &'static str,
    provider: Provider,
    model_name: &'static str,
    user_turn_1: &'static str,
    tool_summary: &'static str,
    assistant_intro: &'static str,
    code_file: &'static str,
    code_lines: &'static [&'static str],
    assistant_bullets: &'static [&'static str],
    user_turn_2: &'static str,
    assistant_followup: &'static str,
}

const SHELL_SESSIONS: [SampleSession; 5] = [
    SampleSession {
        title: "Fluid sidebar slide choreography",
        group: "Pinned",
        repo_branch: "mu · main",
        age: "2m",
        provider: Provider::OpenAI,
        model_name: "GPT-6.3 Astra",
        user_turn_1: "Let's test the 500ms Fluid sidebar slide with a static Mu top bar, identical cubic-bezier(0.30, 0.18, 0.32, 1) easing in both directions, and a centered transcript column that resizes smoothly with the animated workspace.",
        tool_summary: "Inspected 3 files · motion.rs, layout.rs, app.rs",
        assistant_intro: "I mapped the clipped rail and docked workspace split onto one shared 500ms cubic-bezier(0.30, 0.18, 0.32, 1) offset so opening and closing trace the same gentle ease-out curve with zero spring overshoot.",
        code_file: "examples/playground/motion_lab.rs",
        code_lines: &[
            "let u = sidebar_track.sample(now, reduced); // cubic-bezier(0.30, 0.18, 0.32, 1)",
            "let geom = compute_shell_geometry(viewport_w, mode, u, reduced);",
            "let usable_w = (geom.remaining_panel_w - 2.0 * geom.content_pad_x).max(0.0);",
            "let chat_w = usable_w.min(CHAT_CONTENT_MAX_WIDTH_PX);",
        ],
        assistant_bullets: &[
            "Toggle stays anchored at x=12px in the static Mu top bar so rapid click reversals always land on the same target.",
            "Sidebar inner container holds a fixed width inside an overflow-hidden clip box — zero line wrapping while animating.",
            "Chat transcript and bottom composer derive their width smoothly from animated remaining_panel_w, resizing without sudden jumps.",
        ],
        user_turn_2: "What happens if someone clicks the toggle twice mid-flight or resizes below 700px?",
        assistant_followup: "Mid-flight clicks sample the exact current progress u, preserve position continuity with zero snap, and reverse smoothly back toward the new target. Below 700px the sidebar switches cleanly to an overlay drawer with a dismiss backdrop so the transcript stays legible.",
    },
    SampleSession {
        title: "Refactor composer draft sync",
        group: "Today",
        repo_branch: "mu · feat/drafts",
        age: "18m",
        provider: Provider::OpenAI,
        model_name: "GPT-5.4",
        user_turn_1: "When switching sessions quickly, unsent text in the composer should stash cleanly per session without triggering a spurious suggestion popover.",
        tool_summary: "Read 2 files · app.rs, suggestions.rs",
        assistant_intro: "Routed programmatic text restoration through a single guarded writer so InputEvent::Change stays suppressed during session switches while preserving cursor state and staged attachments.",
        code_file: "src/ui/app.rs",
        code_lines: &[
            "self.composer_syncing = true;",
            "self.composer_input.update(cx, |s, cx| s.set_value(draft, w, cx));",
            "self.composer_syncing = false;",
        ],
        assistant_bullets: &[
            "Empty drafts are pruned from the map instead of shadowing fresh placeholders.",
            "Switching back restores both text and staged attachment pills intact.",
        ],
        user_turn_2: "Does Escape still close open popovers before clearing focus?",
        assistant_followup: "Yes — Escape precedence remains command palette → inline suggestions → popovers → active run stop.",
    },
    SampleSession {
        title: "Audit AMOLED contrast tokens",
        group: "Today",
        repo_branch: "mu · main",
        age: "1h",
        provider: Provider::Google,
        model_name: "Gemini 3.1 Pro",
        user_turn_1: "Check that every surface theme — especially AMOLED Pure Black and Paper Light — keeps soft accent pills above 4.5:1 composited WCAG AA contrast.",
        tool_summary: "Ran palette & primitives contrast tests · 4 themes × 7 accents",
        assistant_intro: "Verified all 28 theme-and-accent pairings across bg_0, bg_1, and bg_2. Paper Light automatically flips the bone-white Monochrome swatch to charcoal ink so badges stay crisp.",
        code_file: "src/ui/palette.rs",
        code_lines: &[
            "let composited = blend_over(p.signal_soft, base);",
            "assert!(wcag_contrast(p.signal_soft_fg, composited) >= 4.5);",
        ],
        assistant_bullets: &[
            "Dark themes pair bg_0 workspace chrome with bg_1 composer and code surfaces for clear separation.",
            "Paper Light keeps crisp borders and high-contrast ink tokens across rail, top bar, and transcript.",
        ],
        user_turn_2: "Any regressions on hover borders?",
        assistant_followup: "None — line and line_strong maintain clear edge separation across all four surface presets.",
    },
    SampleSession {
        title: "Fix Windows titlebar hit-test",
        group: "Yesterday",
        repo_branch: "mu · fix/win32",
        age: "1d",
        provider: Provider::Anthropic,
        model_name: "Claude Opus 4.6",
        user_turn_1: "Buttons inside the frameless Windows TitleBar sometimes miss clicks because the drag region swallows mouse-up events.",
        tool_summary: "Checked TitleBar handlers · app.rs, playground/main.rs",
        assistant_intro: "Bound interactive TitleBar controls to on_mouse_down with window.prevent_default() for pointer clicks and kept keyboard activation on on_click so both paths fire reliably.",
        code_file: "examples/playground/motion_lab.rs",
        code_lines: &[
            ".on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| {",
            "    w.prevent_default();",
            "    this.motion_lab_toggle_sidebar(cx);",
            "}))",
        ],
        assistant_bullets: &[
            "Double-clicking empty header space still maximizes the window cleanly.",
            "Rapid toggle clicks never drag the window or drop reversals.",
        ],
        user_turn_2: "Are the native min/max/close buttons still clear on narrow widths?",
        assistant_followup: "Yes — compact header mode trims secondary badges below 860px so controls never crowd the window buttons.",
    },
    SampleSession {
        title: "Tune transcript auto-follow",
        group: "Yesterday",
        repo_branch: "mu · main",
        age: "2d",
        provider: Provider::OpenAI,
        model_name: "GPT-5.4",
        user_turn_1: "Keep the transcript locked to the bottom while streaming, but immediately yield scroll control the moment the reader scrolls up.",
        tool_summary: "Reviewed scroll hysteresis · conversation.rs",
        assistant_intro: "Added a 24px bottom-latch threshold so small wheel nudges detach cleanly and a single click on Jump to Latest re-engages auto-follow.",
        code_file: "examples/playground/conversation.rs",
        code_lines: &[
            "pub fn should_auto_follow(offset_y: f32, max_y: f32) -> bool {",
            "    (max_y + offset_y).abs() <= 24.0",
            "}",
        ],
        assistant_bullets: &[
            "Respects reduced motion by snapping scroll updates cleanly without smooth-scroll lag.",
            "Preserves reader scroll position across sidebar open/close transitions.",
        ],
        user_turn_2: "Does toggling the sidebar disturb the scroll offset?",
        assistant_followup: "On wide desktop viewports the transcript stays capped at 720px max-width while gliding horizontally, and on tighter widths it resizes smoothly with the animated workspace.",
    },
];

/// Returns true only when the full-window Motion Lab composer has non-whitespace text and is idle.
pub(super) fn can_submit_shell_draft(draft: &str, working: bool) -> bool {
    !working && !draft.trim().is_empty()
}

/// Plain Enter submits; Shift+Enter inserts a newline.
pub(super) fn should_submit_shell_enter(shift: bool) -> bool {
    !shift
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellKeyIntent {
    ToggleCommandPalette,
    ToggleSidebar,
    HandleEscape,
    ModelPopoverMoveSelection(isize),
    ModelPopoverConfirm,
    ModelPopoverDismiss,
    Passthrough,
}

/// Routes capture-phase keystrokes while the full-window Motion Lab is active.
/// Returns `None` when the command palette is open so palette key routing remains in charge.
#[allow(dead_code)]
pub(super) fn route_full_window_motion_lab_keystroke(
    ks: &Keystroke,
    command_palette_open: bool,
) -> Option<ShellKeyIntent> {
    route_full_window_keystroke_with_popovers(ks, command_palette_open, false)
}

pub(super) fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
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

/// Finite, monotonic expo-out scalar track for subtle Fluid composer transitions.
/// Snaps cleanly under Crisp or reduced motion and stops animating immediately once settled.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ScalarTrack {
    start: Option<Instant>,
    from: f32,
    target: f32,
    duration_ms: f32,
}

impl ScalarTrack {
    pub(super) const fn settled(value: f32) -> Self {
        Self {
            start: None,
            from: value,
            target: value,
            duration_ms: 0.0,
        }
    }

    pub(super) fn sample(&self, now: Instant, reduced: bool) -> f32 {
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
        self.from + (self.target - self.from) * fluid_sidebar_ease(raw_t)
    }

    pub(super) fn is_animating(&self, now: Instant, reduced: bool) -> bool {
        if reduced || self.duration_ms <= 0.0 {
            return false;
        }
        self.start.is_some_and(|s| {
            now.saturating_duration_since(s).as_secs_f32() * 1000.0 < self.duration_ms
        })
    }

    pub(super) fn set(
        &mut self,
        new_target: f32,
        now: Instant,
        duration_ms: f32,
        reduced: bool,
    ) {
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
        self.duration_ms = duration_ms * (0.45 + 0.55 * distance);
        self.start = Some(now);
    }

    pub(super) fn snap_to_target(&mut self) {
        self.from = self.target;
        self.duration_ms = 0.0;
        self.start = None;
    }

    pub(super) fn snap_to(&mut self, value: f32) {
        let clamped = value.clamp(0.0, 1.0);
        self.from = clamped;
        self.target = clamped;
        self.duration_ms = 0.0;
        self.start = None;
    }

    pub(super) fn restart(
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
        self.duration_ms = duration_ms;
        self.start = Some(now);
    }

    pub(super) fn target(&self) -> f32 {
        self.target
    }

    pub(super) fn reset(&mut self) {
        self.from = 0.0;
        self.target = 0.0;
        self.duration_ms = 0.0;
        self.start = None;
    }
}

/// Computes the exact native auto-grow composer input-row height (px) from the
/// measured `TextareaState::display_map().wrap_row_count()` and laid-out line height.
/// Returns whole logical pixels so animated composer growth never shimmers.
pub(super) fn compute_composer_input_target_height_px(
    wrap_row_count: usize,
    line_height_px: Option<f32>,
    _scale_factor: f32,
) -> f32 {
    let clamped_rows = wrap_row_count.clamp(SHELL_COMPOSER_MIN_ROWS, SHELL_COMPOSER_MAX_ROWS);
    let lh = line_height_px
        .filter(|v| v.is_finite() && *v > 1.0)
        .unwrap_or(SHELL_COMPOSER_DEFAULT_LINE_HEIGHT_PX);
    let text_h = (clamped_rows as f32 * lh).ceil();
    (text_h + SHELL_COMPOSER_INPUT_PAD_Y_PX * 2.0)
        .max(SHELL_COMPOSER_INPUT_HEIGHT_PX)
        .round()
}

/// Captures container and row bounds relative to a scrollable list container via zero-paint
/// `canvas` prepaint callbacks.
#[derive(Clone)]
pub(super) struct MeasuredListBounds<const N: usize> {
    container: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    rows: [std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>; N],
}

impl<const N: usize> Default for MeasuredListBounds<N> {
    fn default() -> Self {
        Self {
            container: std::rc::Rc::new(std::cell::Cell::new(None)),
            rows: std::array::from_fn(|_| std::rc::Rc::new(std::cell::Cell::new(None))),
        }
    }
}

impl<const N: usize> MeasuredListBounds<N> {
    pub(super) fn container_cell(&self) -> std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> {
        self.container.clone()
    }

    pub(super) fn row_cell(
        &self,
        idx: usize,
    ) -> std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> {
        self.rows[idx.min(N - 1)].clone()
    }

    pub(super) fn row_rect(&self, idx: usize) -> Option<HighlightRect> {
        let container = self.container.get()?;
        let row = self.rows.get(idx)?.get()?;
        Some(HighlightRect::new(
            f32::from(row.origin.x - container.origin.x),
            f32::from(row.origin.y - container.origin.y),
            f32::from(row.size.width),
            f32::from(row.size.height),
        ))
    }

    #[cfg(test)]
    pub(super) fn set_test_rects(&self, rects: [HighlightRect; N]) {
        self.container.set(Some(Bounds::new(
            point(px(0.), px(0.)),
            size(px(300.), px(800.)),
        )));
        for (i, r) in rects.iter().enumerate() {
            self.rows[i].set(Some(Bounds::new(
                point(px(r.x_px), px(r.y_px)),
                size(px(r.width_px), px(r.height_px)),
            )));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellTurnStatus {
    Thinking,
    Streaming,
    Completed,
    Stopped,
}

impl ShellTurnStatus {
    pub(super) fn is_active(self) -> bool {
        matches!(self, Self::Thinking | Self::Streaming)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellRunTick {
    Ignored,
    Advanced { next_delay_ms: u64 },
    Completed,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ShellTurn {
    pub(super) run_id: u64,
    pub(super) session_idx: usize,
    pub(super) model_name: &'static str,
    pub(super) provider: Provider,
    pub(super) prompt: String,
    pub(super) reply: String,
    pub(super) chunk_ends: Vec<usize>,
    pub(super) chunk_delays_ms: Vec<u64>,
    pub(super) revealed_chunks: usize,
    pub(super) visible_len: usize,
    pub(super) prev_visible_len: usize,
    pub(super) status: ShellTurnStatus,
    pub(super) started_at: Instant,
    pub(super) stream_started_at: Option<Instant>,
    pub(super) last_chunk_at: Option<Instant>,
}

impl ShellTurn {
    pub(super) fn visible_reply(&self) -> &str {
        let mut end = self.visible_len.min(self.reply.len());
        while end > 0 && !self.reply.is_char_boundary(end) {
            end -= 1;
        }
        &self.reply[..end]
    }
}

pub(super) fn build_local_mock_reply(
    prompt: &str,
    model_name: &str,
    mode: ShellMotionMode,
) -> String {
    let trimmed = prompt.trim();
    let line_count = trimmed.lines().count();
    let first_line = trimmed.lines().next().unwrap_or("");
    let preview: String = first_line.chars().take(72).collect();
    let ellipsis = if first_line.chars().count() > 72 || line_count > 1 {
        "…"
    } else {
        ""
    };
    if line_count > 1 {
        format!(
            "Local mock reply ({model_name} · {}): received {line_count} lines starting with \"{preview}{ellipsis}\". Streaming phrase by phrase in the local shell so you can inspect thinking handoff, cursor cadence, and scroll follow. No provider request was sent.",
            mode.label()
        )
    } else {
        format!(
            "Local mock reply ({model_name} · {}): received \"{preview}{ellipsis}\". Streaming phrase by phrase in the local shell so you can inspect thinking handoff, cursor cadence, and scroll follow. No provider request was sent.",
            mode.label()
        )
    }
}

/// Splits a local mock reply into readable 1–2 word phrase boundaries (UTF-8 char byte offsets).
pub(super) fn split_stream_chunk_ends(text: &str) -> Vec<usize> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut word_ends = Vec::new();
    let mut in_word = false;
    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                word_ends.push(idx);
                in_word = false;
            }
        } else {
            in_word = true;
        }
    }
    if in_word || word_ends.last().copied() != Some(text.len()) {
        word_ends.push(text.len());
    }

    let mut chunks = Vec::new();
    let mut chunk_start = 0usize;
    let mut words_in_chunk = 0usize;
    for (i, &end) in word_ends.iter().enumerate() {
        words_in_chunk += 1;
        let slice = &text[chunk_start..end];
        let last_ch = slice.trim_end().chars().last();
        let is_punct_break = matches!(last_ch, Some('.' | '!' | '?' | ',' | ':' | ';' | '—'));
        let is_last = i + 1 == word_ends.len();
        let char_len = slice.chars().count();

        if is_last || is_punct_break || words_in_chunk >= 2 || char_len >= 12 {
            chunks.push(end);
            chunk_start = end;
            words_in_chunk = 0;
        }
    }
    if chunks.last().copied() != Some(text.len()) {
        chunks.push(text.len());
    }
    chunks
}

/// Computes deterministic per-chunk pacing delays (ms) totaling ~3.4s including a brief settle beat.
pub(super) fn build_stream_chunk_delays_ms(reply: &str, chunk_ends: &[usize]) -> Vec<u64> {
    let n = chunk_ends.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![SHELL_SETTLE_DELAY_MS];
    }

    let mut weights = Vec::with_capacity(n - 1);
    let mut prev = 0usize;
    for &end in &chunk_ends[..n - 1] {
        let slice = &reply[prev..end];
        let mut w: u64 = 100;
        if slice.chars().count() >= 14 {
            w += 20;
        }
        match slice.trim_end().chars().last() {
            Some('.' | '!' | '?') => w += 65,
            Some(',' | ':' | ';' | '—') => w += 35,
            _ => {}
        }
        weights.push(w);
        prev = end;
    }

    let total_weight: u64 = weights.iter().sum::<u64>().max(1);
    let budget_ms = SHELL_STREAM_TARGET_MS.saturating_sub(SHELL_SETTLE_DELAY_MS);
    let mut delays = Vec::with_capacity(n);
    for w in weights {
        let ms = ((w * budget_ms) / total_weight).clamp(85, 280);
        delays.push(ms);
    }
    delays.push(SHELL_SETTLE_DELAY_MS);
    delays
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ThinkingVisuals {
    pub(super) animated: bool,
    pub(super) label_opacity: f32,
    pub(super) dot_opacities: [f32; 3],
    pub(super) dot_offsets_y: [f32; 3],
}

pub(super) fn compute_thinking_visuals(
    elapsed_secs: f32,
    mode: ShellMotionMode,
    reduced: bool,
) -> ThinkingVisuals {
    if reduced || mode == ShellMotionMode::Crisp {
        return ThinkingVisuals {
            animated: false,
            label_opacity: 1.0,
            dot_opacities: [0.55; 3],
            dot_offsets_y: [0.0; 3],
        };
    }
    let t = elapsed_secs.max(0.0);
    let label_opacity = 0.78 + 0.20 * (0.5 + 0.5 * (t * 3.8).cos());
    let mut dot_opacities = [0.0; 3];
    let mut dot_offsets_y = [0.0; 3];
    for i in 0..3 {
        let wave = (t * 4.4 - i as f32 * 0.75).sin();
        dot_opacities[i] = 0.38 + 0.58 * (0.5 + 0.5 * wave);
        dot_offsets_y[i] = -1.4 * wave;
    }
    ThinkingVisuals {
        animated: true,
        label_opacity,
        dot_opacities,
        dot_offsets_y,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct StreamingVisuals {
    pub(super) handoff_opacity: f32,
    pub(super) latest_chunk_t: f32,
    pub(super) show_cursor: bool,
    pub(super) cursor_opacity: f32,
    pub(super) cursor_animated: bool,
}

pub(super) fn compute_streaming_visuals(
    stream_elapsed_ms: f32,
    chunk_elapsed_ms: f32,
    is_streaming: bool,
    mode: ShellMotionMode,
    reduced: bool,
) -> StreamingVisuals {
    if !is_streaming {
        return StreamingVisuals {
            handoff_opacity: 1.0,
            latest_chunk_t: 1.0,
            show_cursor: false,
            cursor_opacity: 0.0,
            cursor_animated: false,
        };
    }
    if reduced || mode == ShellMotionMode::Crisp {
        return StreamingVisuals {
            handoff_opacity: 1.0,
            latest_chunk_t: 1.0,
            show_cursor: true,
            cursor_opacity: 0.65,
            cursor_animated: false,
        };
    }
    let handoff_raw = (stream_elapsed_ms.max(0.0) / SHELL_HANDOFF_FLUID_MS).clamp(0.0, 1.0);
    let handoff_opacity = if handoff_raw >= 1.0 {
        1.0
    } else {
        0.28 + 0.72 * fluid_sidebar_ease(handoff_raw)
    };
    let chunk_raw = (chunk_elapsed_ms.max(0.0) / SHELL_CHUNK_SETTLE_FLUID_MS).clamp(0.0, 1.0);
    let latest_chunk_t = if chunk_raw >= 1.0 {
        1.0
    } else {
        fluid_sidebar_ease(chunk_raw)
    };
    let cursor_phase = (stream_elapsed_ms.max(0.0) / 1000.0) * std::f32::consts::TAU / 1.05;
    let cursor_wave = 0.5 + 0.5 * cursor_phase.cos();
    let cursor_opacity = 0.28 + 0.64 * cursor_wave;
    StreamingVisuals {
        handoff_opacity,
        latest_chunk_t,
        show_cursor: true,
        cursor_opacity,
        cursor_animated: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SessionSwitchVisuals {
    pub(super) opacity: f32,
    pub(super) offset_y_px: f32,
}

pub(super) fn compute_session_switch_visuals(
    progress: f32,
    mode: ShellMotionMode,
    reduced: bool,
) -> SessionSwitchVisuals {
    if reduced || mode == ShellMotionMode::Crisp {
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SessionRowVisuals {
    pub(super) bg_color: Rgba,
    pub(super) icon_color: Rgba,
    pub(super) title_color: Rgba,
    pub(super) meta_color: Rgba,
    pub(super) row_opacity: f32,
    pub(super) icon_scale: f32,
    pub(super) icon_dy_px: f32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_session_row_visuals(
    p: &OledPalette,
    chrome_bg: Rgba,
    selected_t: f32,
    hover_t: f32,
    press_t: f32,
    mode: ShellMotionMode,
    reduced: bool,
) -> SessionRowVisuals {
    let s = selected_t.clamp(0.0, 1.0);
    let h = hover_t.clamp(0.0, 1.0);
    let d = press_t.clamp(0.0, 1.0);
    let fluid_micro = mode == ShellMotionMode::Fluid && !reduced;

    // Per-row fill is hover-only (transparent at rest); the shared sliding highlight
    // behind the rows carries the selected fill and accent bar.
    let transparent = rgba(0x00000000);
    let hover_weight = h * 0.72 * (1.0 - s);
    let base_bg = lerp_rgba(transparent, p.hover, hover_weight);
    let bg_color = if fluid_micro && hover_weight > 0.01 {
        lerp_rgba(base_bg, chrome_bg, d * 0.16)
    } else {
        base_bg
    };

    let inactive_icon = lerp_rgba(p.ink_3, p.ink_2, h * 0.75);
    let icon_color = lerp_rgba(inactive_icon, p.signal, s);

    let inactive_title = lerp_rgba(p.ink_2, p.ink_1, h * 0.45);
    let title_color = lerp_rgba(inactive_title, p.ink_1, s);

    let meta_color = lerp_rgba(p.ink_3, p.ink_2, (s * 0.28 + h * 0.18).min(0.35));

    let row_opacity = if reduced {
        1.0
    } else if fluid_micro {
        1.0 - d * 0.10
    } else {
        1.0 - d * 0.14
    };
    let icon_scale = if fluid_micro {
        1.0 + h * 0.03 * (1.0 - s * 0.5) - d * 0.08
    } else {
        1.0
    };
    let icon_dy_px = if fluid_micro { 0.8 * d } else { 0.0 };

    SessionRowVisuals {
        bg_color,
        icon_color,
        title_color,
        meta_color,
        row_opacity,
        icon_scale,
        icon_dy_px,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ComposerFocusVisuals {
    pub(super) surface_bg: Rgba,
    pub(super) border_color: Rgba,
    pub(super) divider_color: Rgba,
    pub(super) halo_alpha: f32,
    pub(super) halo_blur_px: f32,
    pub(super) halo_spread_px: f32,
}

/// Mirrors `src/ui/fluid_composer.rs::compute_composer_focus_visuals` halo values
/// (alpha 0.14 light / 0.18 dark, blur 7.0 px, spread 1.0 px) in the Motion Lab.
pub(super) fn compute_composer_focus_visuals(
    p: &OledPalette,
    focus_t: f32,
) -> ComposerFocusVisuals {
    let t = focus_t.clamp(0.0, 1.0);
    let rest_bg = p.bg_1;
    let focused_bg = if p.is_light {
        lerp_rgba(lerp_rgba(p.bg_1, p.bg_0, 0.65), p.signal, 0.025)
    } else {
        lerp_rgba(lerp_rgba(p.bg_1, p.bg_2, 0.58), p.signal, 0.03)
    };
    let border_weight = if p.is_light { 0.50 } else { 0.55 };
    let max_halo_alpha = if p.is_light { 0.14 } else { 0.18 };
    ComposerFocusVisuals {
        surface_bg: lerp_rgba(rest_bg, focused_bg, t),
        border_color: lerp_rgba(p.line_strong, p.signal, border_weight * t),
        divider_color: lerp_rgba(p.line, p.line_strong, 0.35 * t),
        halo_alpha: max_halo_alpha * t,
        halo_blur_px: 7.0 * t,
        halo_spread_px: 1.0 * t,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ComposerActionVisuals {
    pub(super) interactive: bool,
    pub(super) show_stop_icon: bool,
    pub(super) corner_radius_px: f32,
    pub(super) icon_scale: f32,
    pub(super) icon_dy_px: f32,
    pub(super) bg_color: Rgba,
    pub(super) border_color: Rgba,
    pub(super) icon_color: Rgba,
    pub(super) button_opacity: f32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_composer_action_visuals(
    p: &OledPalette,
    working_t: f32,
    ready_t: f32,
    hover_t: f32,
    press_t: f32,
    shell_working: bool,
    can_send: bool,
    fluid_micro: bool,
    travel: f32,
) -> ComposerActionVisuals {
    let w = working_t.clamp(0.0, 1.0);
    let r = ready_t.clamp(0.0, 1.0);
    let h = hover_t.clamp(0.0, 1.0);
    let d = press_t.clamp(0.0, 1.0);
    let interactive = shell_working || can_send;
    let show_stop_icon = w >= 0.5;
    let corner_radius_px = 15.0 + (9.0 - 15.0) * w;
    let morph_dip = 1.0 - 0.18 * (1.0 - (2.0 * w - 1.0).abs());
    let micro_scale = if fluid_micro && interactive {
        1.0 + h * 0.04 - d * 0.12
    } else {
        1.0
    };
    let icon_scale = morph_dip * micro_scale;
    let icon_dy_px = if fluid_micro && interactive {
        let hover_lift = if show_stop_icon {
            0.0
        } else {
            -travel.min(1.6) * h * (1.0 - d)
        };
        hover_lift + 1.2 * d
    } else {
        0.0
    };

    // Original Mu white circular send button (brightens to full opacity when ready to send,
    // and smoothly morphs into the rounded-square Stop action while locally working).
    let send_bg = p.ink_1;
    let send_border = p.ink_1;
    let send_fg = p.bg_0;

    let bg_color = lerp_rgba(send_bg, p.diff_del_bg, w);
    let border_color = lerp_rgba(send_border, p.diff_del_fg, w);
    let icon_color = lerp_rgba(send_fg, p.diff_del_fg, w);

    let active_weight = r.max(w);
    let disabled_alpha = 0.68 + 0.32 * active_weight;
    let hover_alpha = if interactive { 1.0 - h * 0.08 } else { 1.0 };
    let press_alpha = if interactive { 1.0 - d * 0.14 } else { 1.0 };

    ComposerActionVisuals {
        interactive,
        show_stop_icon,
        corner_radius_px,
        icon_scale,
        icon_dy_px,
        bg_color,
        border_color,
        icon_color,
        button_opacity: disabled_alpha * hover_alpha * press_alpha,
    }
}

pub(super) const SHELL_CONTROL_COUNT: usize = 16 + SHELL_SESSIONS.len();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellControl {
    SidebarToggle,
    Mode(usize),
    Layout(usize),
    Exit,
    SidebarFolder,
    SidebarCompose,
    ComposerMic,
    ComposerAttach,
    ComposerBuildMode,
    ComposerBypass,
    ComposerEngine,
    ComposerAction,
    ComposerModel,
    ComposerSubagent,
    SessionRow(usize),
}

impl ShellControl {
    pub(super) const fn index(self) -> usize {
        match self {
            Self::SidebarToggle => 0,
            Self::Mode(0) => 1,
            Self::Mode(_) => 2,
            Self::Layout(0) => 3,
            Self::Layout(_) => 4,
            Self::Exit => 5,
            Self::SidebarFolder => 6,
            Self::SidebarCompose => 7,
            Self::ComposerMic => 8,
            Self::ComposerAttach => 9,
            Self::ComposerBuildMode => 10,
            Self::ComposerBypass => 11,
            Self::ComposerEngine => 12,
            Self::ComposerAction => 13,
            Self::ComposerModel => 14,
            Self::ComposerSubagent => 15,
            Self::SessionRow(i) => {
                16 + if i < SHELL_SESSIONS.len() {
                    i
                } else {
                    SHELL_SESSIONS.len() - 1
                }
            }
        }
    }

    const ALL_SIDEBAR: [Self; 2 + SHELL_SESSIONS.len()] = [
        Self::SidebarFolder,
        Self::SidebarCompose,
        Self::SessionRow(0),
        Self::SessionRow(1),
        Self::SessionRow(2),
        Self::SessionRow(3),
        Self::SessionRow(4),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ShellControlVisuals {
    pub(super) bg_color: Rgba,
    pub(super) button_opacity: f32,
    pub(super) icon_scale: f32,
    pub(super) icon_dy_px: f32,
}

pub(super) fn compute_shell_control_visuals(
    base_bg: Rgba,
    hover_bg: Rgba,
    hover_t: f32,
    press_t: f32,
    mode: ShellMotionMode,
    reduced: bool,
) -> ShellControlVisuals {
    let h = hover_t.clamp(0.0, 1.0);
    let d = press_t.clamp(0.0, 1.0);
    let fluid_micro = mode == ShellMotionMode::Fluid && !reduced;
    let hovered_bg = lerp_rgba(base_bg, hover_bg, h);
    let bg_color = if fluid_micro {
        lerp_rgba(hovered_bg, base_bg, d * 0.22)
    } else {
        hovered_bg
    };
    let button_opacity = if reduced {
        1.0
    } else if fluid_micro {
        1.0 - d * 0.14
    } else {
        1.0 - d * 0.18
    };
    let icon_scale = if fluid_micro {
        1.0 + h * 0.04 - d * 0.12
    } else {
        1.0
    };
    let icon_dy_px = if fluid_micro { 1.2 * d } else { 0.0 };
    ShellControlVisuals {
        bg_color,
        button_opacity,
        icon_scale,
        icon_dy_px,
    }
}

#[derive(Default)]
struct Track {
    start: Option<Instant>,
    from: f32,
    target: f32,
}

impl Track {
    fn sample(&self, now: Instant, ms: f32, spring: f32) -> f32 {
        let Some(start) = self.start else {
            return self.target;
        };
        let t = (now.saturating_duration_since(start).as_secs_f32() * 1000. / ms).min(1.);
        let remaining = (1. - t).powi(3) * (1. - spring * t);
        self.target + (self.from - self.target) * remaining
    }

    fn set(&mut self, active: bool, now: Instant, ms: f32, spring: f32) {
        self.from = self.sample(now, ms, spring);
        self.target = if active { 1. } else { 0. };
        self.start = Some(now);
    }
}

#[derive(Clone)]
pub(super) struct ShellSessionState {
    pub(super) draft: String,
    pub(super) model_idx: usize,
    pub(super) scroll_handle: ScrollHandle,
    pub(super) auto_follow: bool,
    pub(super) pending_scroll_bottom: bool,
    pub(super) active_run_id: Option<u64>,
}

impl Default for ShellSessionState {
    fn default() -> Self {
        Self {
            draft: String::new(),
            model_idx: 0,
            scroll_handle: ScrollHandle::new(),
            auto_follow: true,
            pending_scroll_bottom: false,
            active_run_id: None,
        }
    }
}

impl ShellSessionState {
    fn for_session(idx: usize) -> Self {
        let model_idx = demo_model_index_for_name(
            SHELL_SESSIONS[idx.min(SHELL_SESSIONS.len() - 1)].model_name,
        );
        Self {
            model_idx,
            ..Self::default()
        }
    }
}

pub(super) struct MotionLab {
    // Existing inline Components Motion Lab state (preserved)
    hover: [Track; 3],
    press: [Track; 3],
    sent: Option<Instant>,
    copied: Option<Instant>,
    compact: bool,
    slow: bool,
    long: bool,
    soft: bool,
    compare_demo: compare_demo::WorkspaceCompareState,

    // Full-window Shell Motion Lab state
    pub(super) full_window: bool,
    pub(super) shell_mode: ShellMotionMode,
    layout_mode: ShellLayoutMode,
    last_opened_pane: FloatingPaneSide,
    last_viewport_w: std::cell::Cell<f32>,
    last_scale_factor: std::cell::Cell<f32>,
    narrow_reconcile_pending: std::cell::Cell<bool>,
    pub(super) sidebar_open: bool,
    pub(super) sidebar_track: SidebarTrack,
    right_panel: motion_lab_panels::RightPanelState,
    pub(super) active_session: usize,
    pub(super) shell_sessions: [ShellSessionState; SHELL_SESSIONS.len()],
    transcript: TranscriptLabState,
    pub(super) session_switch_track: ScalarTrack,
    pub(super) session_select: [ScalarTrack; SHELL_SESSIONS.len()],
    pub(super) session_highlight: std::cell::Cell<SlidingHighlightTrack>,
    pub(super) session_row_bounds: MeasuredListBounds<{ SHELL_SESSIONS.len() }>,
    pub(crate) model_popover: ShellModelPopoverState,
    pub(crate) agent_setup: crate::agent_setup_lab::AgentSetupLabState,
    pub(crate) feedback: feedback::MotionLabFeedbackState,
    pub(crate) palette_transition: ShellPaletteTransitionState,
    shell_hover: [ScalarTrack; SHELL_CONTROL_COUNT],
    shell_press: [ScalarTrack; SHELL_CONTROL_COUNT],
    pub(super) shell_turns: Vec<ShellTurn>,
    pub(super) active_shell_run_id: Option<u64>,
    next_shell_run_id: u64,
    pub(super) composer_height_track: std::cell::Cell<ComposerHeightTrack>,
    pub(super) composer_focus_track: ScalarTrack,
    pub(super) composer_working_track: ScalarTrack,
    pub(super) composer_ready_track: ScalarTrack,
    pub(super) pending_shell_scroll_bottom: bool,
    pub(super) shell_auto_follow: bool,
    pub(super) shell_pointer_down: bool,
    // Strictly local visual demo toggles for the restored Mu composer toolbar.
    // Never mutate real settings, permissions, microphone capture, file pickers, or providers.
    pub(super) demo_mic_active: bool,
    pub(super) demo_attach_active: bool,
    pub(super) demo_plan_mode: bool,
    pub(super) demo_bypass_active: bool,
    pub(super) demo_engine_native: bool,
    pub(super) shell_scroll_handle: ScrollHandle,
    sidebar_scroll_handle: ScrollHandle,
    return_tab: PlaygroundTab,
}

impl Default for MotionLab {
    fn default() -> Self {
        let shell_sessions: [ShellSessionState; SHELL_SESSIONS.len()] =
            std::array::from_fn(ShellSessionState::for_session);
        let shell_scroll_handle = shell_sessions[0].scroll_handle.clone();
        Self {
            hover: Default::default(),
            press: Default::default(),
            sent: None,
            copied: None,
            compact: false,
            slow: false,
            long: false,
            soft: false,
            compare_demo: compare_demo::WorkspaceCompareState::default(),
            full_window: false,
            shell_mode: ShellMotionMode::Fluid,
            layout_mode: ShellLayoutMode::Current,
            last_opened_pane: FloatingPaneSide::Sidebar,
            last_viewport_w: std::cell::Cell::new(1160.0),
            last_scale_factor: std::cell::Cell::new(1.0),
            narrow_reconcile_pending: std::cell::Cell::new(false),
            sidebar_open: true,
            sidebar_track: SidebarTrack::settled(true, ShellMotionMode::Fluid),
            right_panel: motion_lab_panels::RightPanelState::default(),
            active_session: 0,
            shell_sessions,
            transcript: TranscriptLabState::default(),
            session_switch_track: ScalarTrack::settled(1.0),
            session_select: std::array::from_fn(|i| {
                ScalarTrack::settled(if i == 0 { 1.0 } else { 0.0 })
            }),
            session_highlight: std::cell::Cell::new(SlidingHighlightTrack::default()),
            session_row_bounds: MeasuredListBounds::default(),
            model_popover: ShellModelPopoverState::default(),
            agent_setup: crate::agent_setup_lab::AgentSetupLabState::default(),
            feedback: feedback::MotionLabFeedbackState::default(),
            palette_transition: ShellPaletteTransitionState::default(),
            shell_hover: [ScalarTrack::default(); SHELL_CONTROL_COUNT],
            shell_press: [ScalarTrack::default(); SHELL_CONTROL_COUNT],
            shell_turns: Vec::new(),
            active_shell_run_id: None,
            next_shell_run_id: 1,
            composer_height_track: std::cell::Cell::new(ComposerHeightTrack::settled(
                SHELL_COMPOSER_INPUT_HEIGHT_PX,
            )),
            composer_focus_track: ScalarTrack::default(),
            composer_working_track: ScalarTrack::default(),
            composer_ready_track: ScalarTrack::default(),
            pending_shell_scroll_bottom: false,
            shell_auto_follow: true,
            shell_pointer_down: false,
            demo_mic_active: false,
            demo_attach_active: false,
            demo_plan_mode: false,
            demo_bypass_active: true,
            demo_engine_native: false,
            shell_scroll_handle,
            sidebar_scroll_handle: ScrollHandle::new(),
            return_tab: PlaygroundTab::Components,
        }
    }
}

impl MotionLab {
    pub(super) fn new(start_full_window: bool) -> Self {
        Self {
            full_window: start_full_window,
            ..Self::default()
        }
    }

    fn ms(&self) -> f32 {
        if self.slow { 520. } else { 260. }
    }
    fn spring(&self) -> f32 {
        if self.soft { 0. } else { 2.2 }
    }
    fn working(&self, now: Instant) -> bool {
        self.sent.is_some_and(|t| now.saturating_duration_since(t) < WORK)
    }

    pub(super) fn active_session_idx(&self) -> usize {
        self.active_session.min(SHELL_SESSIONS.len() - 1)
    }

    pub(super) fn active_shell_turn_for_session(&self, session_idx: usize) -> Option<&ShellTurn> {
        let idx = session_idx.min(SHELL_SESSIONS.len() - 1);
        let run_id = self.shell_sessions[idx].active_run_id?;
        self.shell_turns
            .iter()
            .rev()
            .find(|t| t.run_id == run_id && t.session_idx == idx && t.status.is_active())
    }

    pub(super) fn active_shell_turn(&self) -> Option<&ShellTurn> {
        self.active_shell_turn_for_session(self.active_session)
    }

    pub(super) fn session_index_for_active_run(&self, run_id: u64) -> Option<usize> {
        self.shell_sessions
            .iter()
            .position(|s| s.active_run_id == Some(run_id))
    }

    pub(super) fn is_run_in_active_session(&self, run_id: u64) -> bool {
        self.session_index_for_active_run(run_id) == Some(self.active_session_idx())
    }

    pub(super) fn scroll_metrics_for_run(&self, run_id: u64) -> (f32, f32) {
        let handle = self
            .session_index_for_active_run(run_id)
            .map(|idx| &self.shell_sessions[idx].scroll_handle)
            .unwrap_or(&self.shell_scroll_handle);
        (handle.offset().y.into(), handle.max_offset().y.into())
    }

    pub(super) fn is_shell_working(&self) -> bool {
        self.active_shell_turn().is_some()
    }

    pub(super) fn is_shell_working_at(&self, now: Instant) -> bool {
        self.active_shell_turn()
            .is_some_and(|t| now.saturating_duration_since(t.started_at) < SHELL_MAX_RUN_LIFETIME)
    }

    pub(super) fn set_active_session_draft(
        &mut self,
        draft: String,
        now: Instant,
        reduced: bool,
    ) {
        let idx = self.active_session_idx();
        let has_text = !draft.trim().is_empty();
        self.shell_sessions[idx].draft = draft;
        self.set_composer_has_text(has_text, now, reduced);
    }

    #[allow(dead_code)]
    pub(super) fn active_session_draft(&self) -> &str {
        &self.shell_sessions[self.active_session_idx()].draft
    }

    #[allow(dead_code)]
    pub(super) fn session_draft(&self, idx: usize) -> &str {
        &self.shell_sessions[idx.min(SHELL_SESSIONS.len() - 1)].draft
    }

    fn composer_duration_ms(&self, fluid_ms: f32) -> f32 {
        match self.shell_mode {
            ShellMotionMode::Fluid => fluid_ms,
            ShellMotionMode::Crisp => 0.0,
        }
    }

    pub(super) fn set_composer_focused(&mut self, focused: bool, now: Instant, reduced: bool) {
        let target = if focused { 1.0 } else { 0.0 };
        let ms = self.composer_duration_ms(COMPOSER_FOCUS_FLUID_MS);
        self.composer_focus_track.set(target, now, ms, reduced);
    }

    pub(super) fn sync_composer_measured_rows(
        &self,
        wrap_row_count: usize,
        line_height_px: Option<f32>,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let target = compute_composer_input_target_height_px(
            wrap_row_count,
            line_height_px,
            self.last_scale_factor.get(),
        );
        let ms = self.composer_duration_ms(COMPOSER_GROW_FLUID_MS);
        let mut track = self.composer_height_track.get();
        let changed = track.set(target, now, ms, reduced);
        if changed {
            self.composer_height_track.set(track);
        }
        changed
    }

    pub(super) fn snap_composer_measured_rows(
        &self,
        wrap_row_count: usize,
        line_height_px: Option<f32>,
    ) {
        let target = compute_composer_input_target_height_px(
            wrap_row_count,
            line_height_px,
            self.last_scale_factor.get(),
        );
        let mut track = self.composer_height_track.get();
        track.snap_to(target);
        self.composer_height_track.set(track);
    }

    pub(super) fn sample_composer_input_height(&self, now: Instant, reduced: bool) -> f32 {
        self.composer_height_track.get().sample(now, reduced)
    }

    pub(super) fn composer_input_target_height(&self) -> f32 {
        self.composer_height_track.get().target()
    }

    pub(super) fn sample_session_highlight(
        &self,
        now: Instant,
        reduced: bool,
    ) -> Option<HighlightRect> {
        let active_idx = self.active_session_idx();
        let mut track = self.session_highlight.get();
        if let Some(measured) = self.session_row_bounds.row_rect(active_idx) {
            let snap = self.shell_mode != ShellMotionMode::Fluid || reduced;
            track.sync_measured_target(measured, now, snap);
            self.session_highlight.set(track);
        }
        let snap = self.shell_mode != ShellMotionMode::Fluid || reduced;
        track.sample(now, snap)
    }

    pub(super) fn is_composer_height_animating(&self, now: Instant, reduced: bool) -> bool {
        self.shell_mode == ShellMotionMode::Fluid
            && self.composer_height_track.get().is_animating(now, reduced)
    }

    pub(super) fn is_composer_height_growing(&self, now: Instant, reduced: bool) -> bool {
        self.composer_height_track.get().is_growing(now, reduced)
    }

    pub(super) fn sample_session_selected(&self, idx: usize, now: Instant, reduced: bool) -> f32 {
        let idx = idx.min(SHELL_SESSIONS.len() - 1);
        if self.shell_mode == ShellMotionMode::Fluid && !reduced {
            self.session_select[idx].sample(now, reduced)
        } else if idx == self.active_session_idx() {
            1.0
        } else {
            0.0
        }
    }

    fn snap_session_selection(&mut self) {
        let active = self.active_session_idx();
        for (i, track) in self.session_select.iter_mut().enumerate() {
            track.snap_to(if i == active { 1.0 } else { 0.0 });
        }
    }

    pub(super) fn set_composer_has_text(&mut self, has_text: bool, now: Instant, reduced: bool) {
        let target = if has_text { 1.0 } else { 0.0 };
        let ms = self.composer_duration_ms(COMPOSER_READY_FLUID_MS);
        self.composer_ready_track.set(target, now, ms, reduced);
        if !has_text && !self.is_shell_working() {
            self.set_shell_control_hover(ShellControl::ComposerAction, false, now, reduced);
        }
    }

    pub(super) fn on_shell_user_scroll(&mut self, offset_y: f32, max_y: f32, delta_y: f32) {
        self.transcript.smooth_scroll.cancel();
        let idx = self.active_session_idx();
        let next_follow = next_auto_follow_after_scroll(offset_y, max_y, delta_y);
        self.shell_auto_follow = next_follow;
        self.shell_sessions[idx].auto_follow = next_follow;
        if !next_follow {
            self.pending_shell_scroll_bottom = false;
            self.shell_sessions[idx].pending_scroll_bottom = false;
        }
    }

    pub(super) fn on_shell_pointer_release(&mut self, offset_y: f32, max_y: f32) {
        self.transcript.smooth_scroll.cancel();
        let idx = self.active_session_idx();
        self.shell_pointer_down = false;
        let next_follow = next_auto_follow_after_pointer_release(offset_y, max_y);
        self.shell_auto_follow = next_follow;
        self.shell_sessions[idx].auto_follow = next_follow;
        if !next_follow {
            self.pending_shell_scroll_bottom = false;
            self.shell_sessions[idx].pending_scroll_bottom = false;
        }
    }

    pub(super) fn note_shell_streaming_scroll(&mut self, offset_y: f32, max_y: f32) {
        let idx = self.active_session_idx();
        let update = decide_streaming_auto_follow(
            self.shell_auto_follow,
            self.transcript.smooth_scroll.is_in_flight_for(idx),
            self.shell_pointer_down,
            offset_y,
            max_y,
        );
        self.shell_auto_follow = update.auto_follow_enabled;
        self.shell_sessions[idx].auto_follow = update.auto_follow_enabled;
        if update.queue_follow_scroll {
            self.pending_shell_scroll_bottom = true;
            self.shell_sessions[idx].pending_scroll_bottom = true;
        }
    }

    pub(super) fn start_shell_send(
        &mut self,
        draft: &str,
        now: Instant,
        reduced: bool,
    ) -> Option<u64> {
        if !can_submit_shell_draft(draft, self.is_shell_working()) {
            return None;
        }
        let session_idx = self.active_session_idx();
        let active_model = self.active_demo_model();
        let prompt = draft.trim().to_string();
        let reply = build_local_mock_reply(&prompt, active_model.name, self.shell_mode);
        let chunk_ends = split_stream_chunk_ends(&reply);
        let chunk_delays_ms = build_stream_chunk_delays_ms(&reply, &chunk_ends);
        let run_id = self.next_shell_run_id;
        self.next_shell_run_id = self.next_shell_run_id.wrapping_add(1).max(1);

        self.shell_turns.push(ShellTurn {
            run_id,
            session_idx,
            model_name: active_model.name,
            provider: active_model.provider,
            prompt,
            reply,
            chunk_ends,
            chunk_delays_ms,
            revealed_chunks: 0,
            visible_len: 0,
            prev_visible_len: 0,
            status: ShellTurnStatus::Thinking,
            started_at: now,
            stream_started_at: None,
            last_chunk_at: None,
        });
        self.shell_sessions[session_idx].active_run_id = Some(run_id);
        self.shell_sessions[session_idx].draft.clear();
        self.shell_sessions[session_idx].auto_follow = true;
        self.shell_sessions[session_idx].pending_scroll_bottom = true;
        self.active_shell_run_id = Some(run_id);
        let work_ms = self.composer_duration_ms(COMPOSER_WORKING_FLUID_MS);
        self.composer_working_track.set(1.0, now, work_ms, reduced);
        let ready_ms = self.composer_duration_ms(COMPOSER_READY_FLUID_MS);
        self.composer_ready_track.set(0.0, now, ready_ms, reduced);
        self.shell_auto_follow = true;
        self.pending_shell_scroll_bottom = true;
        self.transcript
            .on_turn_started(run_id, now, self.shell_mode, reduced);
        Some(run_id)
    }

    /// Advances an active local run by one stage/chunk (`Thinking -> Streaming -> ... -> Completed`),
    /// including runs completing in the background for non-active sessions.
    /// Stale `run_id` ticks are cleanly ignored.
    pub(super) fn advance_shell_run(
        &mut self,
        run_id: u64,
        now: Instant,
        reduced: bool,
    ) -> ShellRunTick {
        let Some(turn_idx) = self
            .shell_turns
            .iter()
            .rposition(|t| t.run_id == run_id && t.status.is_active())
        else {
            return ShellRunTick::Ignored;
        };
        let turn_session = self.shell_turns[turn_idx].session_idx;
        if self
            .shell_sessions
            .get(turn_session)
            .and_then(|s| s.active_run_id)
            != Some(run_id)
        {
            return ShellRunTick::Ignored;
        }

        let status = self.shell_turns[turn_idx].status;
        match status {
            ShellTurnStatus::Thinking => {
                if self.shell_turns[turn_idx].chunk_ends.is_empty() {
                    return if self.complete_shell_run(run_id, now, reduced) {
                        ShellRunTick::Completed
                    } else {
                        ShellRunTick::Ignored
                    };
                }
                let turn = &mut self.shell_turns[turn_idx];
                turn.status = ShellTurnStatus::Streaming;
                turn.stream_started_at = Some(now);
                turn.last_chunk_at = Some(now);
                turn.prev_visible_len = 0;
                turn.revealed_chunks = 1;
                turn.visible_len = turn.chunk_ends[0];
                let next_delay_ms = turn
                    .chunk_delays_ms
                    .first()
                    .copied()
                    .unwrap_or(SHELL_SETTLE_DELAY_MS);
                ShellRunTick::Advanced { next_delay_ms }
            }
            ShellTurnStatus::Streaming => {
                if self.shell_turns[turn_idx].revealed_chunks
                    < self.shell_turns[turn_idx].chunk_ends.len()
                {
                    let turn = &mut self.shell_turns[turn_idx];
                    let next_idx = turn.revealed_chunks;
                    turn.prev_visible_len = turn.visible_len;
                    turn.revealed_chunks += 1;
                    turn.visible_len = turn.chunk_ends[next_idx];
                    turn.last_chunk_at = Some(now);
                    let next_delay_ms = turn
                        .chunk_delays_ms
                        .get(next_idx)
                        .copied()
                        .unwrap_or(SHELL_SETTLE_DELAY_MS);
                    ShellRunTick::Advanced { next_delay_ms }
                } else if self.complete_shell_run(run_id, now, reduced) {
                    ShellRunTick::Completed
                } else {
                    ShellRunTick::Ignored
                }
            }
            ShellTurnStatus::Completed | ShellTurnStatus::Stopped => ShellRunTick::Ignored,
        }
    }

    /// Advances an active local run and updates auto-follow scroll only for that run's own session.
    /// Background runs never disturb the currently visible session's scroll position.
    pub(super) fn advance_shell_run_with_scroll(
        &mut self,
        run_id: u64,
        now: Instant,
        reduced: bool,
        offset_y: f32,
        max_y: f32,
    ) -> ShellRunTick {
        let Some(turn_session) = self.session_index_for_active_run(run_id) else {
            return ShellRunTick::Ignored;
        };
        let in_active_session = turn_session == self.active_session_idx();
        let outcome = self.advance_shell_run(run_id, now, reduced);
        if !matches!(outcome, ShellRunTick::Ignored) {
            if in_active_session {
                self.note_shell_streaming_scroll(offset_y, max_y);
            } else if self.shell_sessions[turn_session].auto_follow {
                self.shell_sessions[turn_session].pending_scroll_bottom = true;
            }
        }
        outcome
    }

    pub(super) fn complete_shell_run(
        &mut self,
        run_id: u64,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let Some(turn_session) = self.session_index_for_active_run(run_id) else {
            return false;
        };
        self.shell_sessions[turn_session].active_run_id = None;
        let mut completed_model: Option<&'static str> = None;
        if let Some(turn) = self
            .shell_turns
            .iter_mut()
            .rev()
            .find(|t| t.run_id == run_id && t.session_idx == turn_session && t.status.is_active())
        {
            turn.status = ShellTurnStatus::Completed;
            turn.revealed_chunks = turn.chunk_ends.len();
            turn.visible_len = turn.reply.len();
            turn.prev_visible_len = turn.reply.len();
            completed_model = Some(turn.model_name);
        }
        self.transcript
            .on_turn_completed(run_id, now, self.shell_mode, reduced);
        if turn_session == self.active_session_idx() {
            self.active_shell_run_id = None;
            let work_ms = self.composer_duration_ms(COMPOSER_WORKING_FLUID_MS);
            self.composer_working_track.set(0.0, now, work_ms, reduced);
            self.set_shell_control_press(ShellControl::ComposerAction, false, now, reduced);
            if self.composer_ready_track.target() < 0.5 {
                self.set_shell_control_hover(ShellControl::ComposerAction, false, now, reduced);
            }
        }
        if let Some(model_name) = completed_model {
            let session_title = SHELL_SESSIONS[turn_session].title;
            let mode = self.shell_mode;
            self.feedback
                .on_shell_run_completed(model_name, session_title, now, mode, reduced);
        }
        true
    }

    pub(super) fn stop_shell_run(&mut self, now: Instant, reduced: bool) -> bool {
        let active_idx = self.active_session_idx();
        let Some(run_id) = self.shell_sessions[active_idx].active_run_id.take() else {
            self.active_shell_run_id = None;
            return false;
        };
        self.active_shell_run_id = None;
        if let Some(turn) = self
            .shell_turns
            .iter_mut()
            .rev()
            .find(|t| t.run_id == run_id && t.session_idx == active_idx && t.status.is_active())
        {
            // Preserve whatever partial text is currently visible; freeze streaming cleanly.
            turn.prev_visible_len = turn.visible_len;
            turn.status = ShellTurnStatus::Stopped;
        }
        self.transcript
            .on_turn_stopped(run_id, now, self.shell_mode, reduced);
        let work_ms = self.composer_duration_ms(COMPOSER_WORKING_FLUID_MS);
        self.composer_working_track.set(0.0, now, work_ms, reduced);
        self.set_shell_control_press(ShellControl::ComposerAction, false, now, reduced);
        if self.composer_ready_track.target() < 0.5 {
            self.set_shell_control_hover(ShellControl::ComposerAction, false, now, reduced);
        }
        true
    }

    /// Switches to `idx`, preserving the outgoing session's exact draft, scroll handle/offset,
    /// auto-follow state, and any in-flight background run.
    /// Returns `Some(restored_draft)` on a real session change, or `None` for a same-session no-op.
    pub(super) fn switch_shell_session(
        &mut self,
        idx: usize,
        outgoing_draft: Option<String>,
        now: Instant,
        reduced: bool,
    ) -> Option<String> {
        let old_idx = self.active_session_idx();
        let new_idx = idx.min(SHELL_SESSIONS.len() - 1);
        if new_idx == old_idx {
            if let Some(draft) = outgoing_draft {
                self.shell_sessions[old_idx].draft = draft;
            }
            return None;
        }

        // Stash outgoing session state without interrupting any active run.
        let _ = self.close_model_popover(now, reduced);
        let _ = self.close_agent_setup(now, reduced);
        self.transcript.on_session_switch();
        if let Some(draft) = outgoing_draft {
            self.shell_sessions[old_idx].draft = draft;
        }
        self.shell_sessions[old_idx].auto_follow = self.shell_auto_follow;
        self.shell_sessions[old_idx].pending_scroll_bottom = self.pending_shell_scroll_bottom;

        // Activate incoming session and restore its isolated state.
        self.active_session = new_idx;
        self.shell_pointer_down = false;
        self.shell_scroll_handle = self.shell_sessions[new_idx].scroll_handle.clone();
        self.shell_auto_follow = self.shell_sessions[new_idx].auto_follow;
        self.pending_shell_scroll_bottom = self.shell_sessions[new_idx].pending_scroll_bottom;
        self.active_shell_run_id = self.shell_sessions[new_idx].active_run_id;

        // Sync composer action state immediately to the incoming session so composer chrome stays stable.
        let incoming_working = self.is_shell_working();
        let incoming_draft = self.shell_sessions[new_idx].draft.clone();
        let incoming_has_text = !incoming_draft.trim().is_empty();
        self.composer_working_track
            .snap_to(if incoming_working { 1.0 } else { 0.0 });
        self.composer_ready_track
            .snap_to(if incoming_has_text { 1.0 } else { 0.0 });
        self.set_shell_control_press(ShellControl::ComposerAction, false, now, true);
        if !incoming_working && !incoming_has_text {
            self.set_shell_control_hover(ShellControl::ComposerAction, false, now, true);
        }

        // Fluid gets a subtle short interruptible transcript settle and sidebar row handoff;
        // Crisp & reduced are instant.
        let switch_ms = self.composer_duration_ms(SHELL_SESSION_SWITCH_FLUID_MS);
        self.session_switch_track
            .restart(0.0, 1.0, now, switch_ms, reduced);
        let select_ms = self.composer_duration_ms(SHELL_SESSION_SELECT_FLUID_MS);
        for (i, track) in self.session_select.iter_mut().enumerate() {
            let target = if i == new_idx { 1.0 } else { 0.0 };
            track.set(target, now, select_ms, reduced);
        }
        let mut highlight = self.session_highlight.get();
        if !highlight.has_target() {
            if let Some(prev_rect) = self.session_row_bounds.row_rect(old_idx) {
                highlight.snap_to(prev_rect);
            }
        }
        if let Some(next_rect) = self.session_row_bounds.row_rect(new_idx) {
            highlight.move_to(next_rect, now, select_ms, reduced);
        }
        self.session_highlight.set(highlight);

        Some(incoming_draft)
    }

    #[allow(dead_code)]
    pub(super) fn select_shell_session(&mut self, idx: usize, now: Instant, reduced: bool) -> bool {
        self.switch_shell_session(idx, None, now, reduced).is_some()
    }

    pub(super) fn should_request_display_frame(&self, now: Instant, reduced: bool) -> bool {
        if reduced {
            return false;
        }
        let sidebar_moving = self.sidebar_track.is_animating(now, reduced);
        let is_fluid = self.shell_mode == ShellMotionMode::Fluid;
        let session_switching = is_fluid
            && (self.session_switch_track.is_animating(now, reduced)
                || self.session_highlight.get().is_animating(now, reduced)
                || self
                    .session_select
                    .iter()
                    .any(|track| track.is_animating(now, reduced)));
        let active_idx = self.active_session_idx();
        let active_turn_animating = is_fluid
            && self.active_shell_turn().is_some_and(|t| {
                t.session_idx == active_idx
                    && now.saturating_duration_since(t.started_at) < SHELL_MAX_RUN_LIFETIME
            });
        let composer_moving = self.composer_focus_track.is_animating(now, reduced)
            || self.composer_working_track.is_animating(now, reduced)
            || self.composer_ready_track.is_animating(now, reduced)
            || (is_fluid && self.composer_height_track.get().is_animating(now, reduced));
        let turn_entering = is_fluid
            && self.shell_turns.iter().any(|t| {
                t.session_idx == active_idx
                    && now.saturating_duration_since(t.started_at).as_secs_f32() * 1000.0
                        < SHELL_TURN_ENTER_MS
            });
        let micro_moving = is_fluid
            && self
                .shell_hover
                .iter()
                .chain(&self.shell_press)
                .any(|track| track.is_animating(now, reduced));
        let overlays_moving = self.model_popover.is_animating(now, self.shell_mode, reduced)
            || self.agent_setup.is_animating(now, self.shell_mode, reduced)
            || self.feedback.is_animating(now, self.shell_mode, reduced)
            || self
                .palette_transition
                .is_animating(now, self.shell_mode, reduced)
            || self.right_panel.is_animating(now, self.shell_mode, reduced);
        let transcript_moving =
            self.transcript
                .is_animating(active_idx, &self.shell_turns, now, self.shell_mode, reduced);
        sidebar_moving
            || session_switching
            || composer_moving
            || turn_entering
            || micro_moving
            || overlays_moving
            || active_turn_animating
            || transcript_moving
    }

    fn interact(&mut self, index: usize, press: bool, active: bool) {
        let ms = self.ms();
        let spring = self.spring();
        let track = if press {
            &mut self.press[index]
        } else {
            &mut self.hover[index]
        };
        track.set(active, Instant::now(), ms, spring);
    }

    pub(super) fn sample_shell_control(
        &self,
        control: ShellControl,
        now: Instant,
        reduced: bool,
    ) -> (f32, f32) {
        let idx = control.index();
        (
            self.shell_hover[idx].sample(now, reduced),
            self.shell_press[idx].sample(now, reduced),
        )
    }

    pub(super) fn set_shell_control_hover(
        &mut self,
        control: ShellControl,
        hovered: bool,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let idx = control.index();
        let target = if hovered { 1.0 } else { 0.0 };
        let ms = self.composer_duration_ms(if hovered {
            SHELL_CONTROL_HOVER_IN_FLUID_MS
        } else {
            SHELL_CONTROL_HOVER_OUT_FLUID_MS
        });
        let mut changed = false;
        if (self.shell_hover[idx].target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.shell_hover[idx].is_animating(now, reduced))
        {
            self.shell_hover[idx].set(target, now, ms, reduced);
            changed = true;
        }
        if !hovered && self.set_shell_control_press(control, false, now, reduced) {
            changed = true;
        }
        changed
    }

    pub(super) fn set_shell_control_press(
        &mut self,
        control: ShellControl,
        pressed: bool,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let idx = control.index();
        let target = if pressed { 1.0 } else { 0.0 };
        let ms = self.composer_duration_ms(if pressed {
            SHELL_CONTROL_PRESS_IN_FLUID_MS
        } else {
            SHELL_CONTROL_PRESS_OUT_FLUID_MS
        });
        if (self.shell_press[idx].target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.shell_press[idx].is_animating(now, reduced))
        {
            self.shell_press[idx].set(target, now, ms, reduced);
            true
        } else {
            false
        }
    }

    pub(super) fn clear_sidebar_control_states(&mut self, now: Instant, reduced: bool) {
        for ctrl in ShellControl::ALL_SIDEBAR {
            self.set_shell_control_hover(ctrl, false, now, reduced);
        }
        let mode = self.shell_mode;
        self.feedback
            .set_settings_trigger_hover(false, now, mode, reduced);
    }

    pub(super) fn reset_shell_controls(&mut self) {
        for track in &mut self.shell_hover {
            track.reset();
        }
        for track in &mut self.shell_press {
            track.reset();
        }
        self.agent_setup.clear_chain_hover_states();
        self.transcript.clear_transient_interactions();
        self.right_panel.clear_control_states();
        self.feedback.clear_trigger_states();
    }

    pub(super) fn toggle_sidebar(&mut self, now: Instant, reduced: bool) {
        let opening = !self.sidebar_open;
        self.set_sidebar_open(opening, now, reduced);
    }

    pub(super) fn set_sidebar_open(&mut self, open: bool, now: Instant, reduced: bool) {
        if self.sidebar_open == open {
            return;
        }
        self.sidebar_open = open;
        let mode = self.shell_mode;
        if open {
            self.last_opened_pane = FloatingPaneSide::Sidebar;
            let vw = self.last_viewport_w.get();
            let narrow_conflict = match self.layout_mode {
                ShellLayoutMode::Floating => !floating::floating_allows_both(vw),
                ShellLayoutMode::Current => vw < NARROW_BREAKPOINT_PX,
            };
            if narrow_conflict && self.right_panel.open {
                let _ = self.right_panel.close(now, mode, reduced);
            }
        } else {
            self.clear_sidebar_control_states(now, reduced);
        }
        self.sidebar_track.set_open(open, now, mode, reduced);
    }

    fn set_layout_mode(
        &mut self,
        layout_mode: ShellLayoutMode,
        viewport_w: f32,
        now: Instant,
        reduced: bool,
    ) {
        self.last_viewport_w.set(viewport_w);
        if self.layout_mode == layout_mode {
            return;
        }
        self.layout_mode = layout_mode;
        if layout_mode == ShellLayoutMode::Floating {
            let _ = self.reconcile_narrow_pane_overlap(viewport_w, now, reduced);
        }
    }

    fn reconcile_narrow_pane_overlap(
        &mut self,
        viewport_w: f32,
        now: Instant,
        reduced: bool,
    ) -> bool {
        self.last_viewport_w.set(viewport_w);
        if !(self.sidebar_open && self.right_panel.open) {
            return false;
        }
        let conflict = match self.layout_mode {
            ShellLayoutMode::Floating => !floating::floating_allows_both(viewport_w),
            ShellLayoutMode::Current => viewport_w < NARROW_BREAKPOINT_PX,
        };
        if !conflict {
            return false;
        }
        let (keep_sidebar, keep_right) = floating::resolve_narrow_pane_conflict(
            viewport_w,
            self.sidebar_open,
            self.right_panel.open,
            self.last_opened_pane,
        );
        let mode = self.shell_mode;
        let mut changed = false;
        if !keep_sidebar && self.sidebar_open {
            self.sidebar_open = false;
            self.clear_sidebar_control_states(now, reduced);
            self.sidebar_track.set_open(false, now, mode, reduced);
            changed = true;
        }
        if !keep_right && self.right_panel.open {
            if self.right_panel.close(now, mode, reduced) {
                changed = true;
            }
        }
        changed
    }

    pub(super) fn set_shell_mode(&mut self, mode: ShellMotionMode, now: Instant, reduced: bool) {
        self.shell_mode = mode;
        self.sidebar_track.set_mode(mode, now, reduced);
        self.right_panel.on_mode_change(mode, now, reduced);
        if mode == ShellMotionMode::Crisp || reduced {
            let mut height_track = self.composer_height_track.get();
            height_track.snap_to_target();
            self.composer_height_track.set(height_track);
            self.composer_focus_track.snap_to_target();
            self.composer_working_track.snap_to_target();
            self.composer_ready_track.snap_to_target();
            self.session_switch_track.snap_to_target();
            let mut highlight = self.session_highlight.get();
            highlight.snap_to_target();
            self.session_highlight.set(highlight);
            for track in &mut self.session_select {
                track.snap_to_target();
            }
            self.model_popover.snap_to_target();
            self.agent_setup.snap_to_target();
            self.feedback.snap_to_target(now, reduced);
            self.palette_transition.snap_to_target();
            self.transcript
                .snap_to_target(&mut self.shell_turns, &self.shell_scroll_handle);
            for track in &mut self.shell_hover {
                track.snap_to_target();
            }
            for track in &mut self.shell_press {
                track.reset();
            }
        }
    }

    pub(crate) fn active_demo_model_idx(&self) -> usize {
        self.shell_sessions[self.active_session_idx()].model_idx
    }

    pub(crate) fn active_demo_model(&self) -> DemoModelOption {
        demo_model_option(self.active_demo_model_idx())
    }

    pub(crate) fn is_model_popover_open(&self) -> bool {
        self.model_popover.open
    }

    pub(crate) fn open_model_popover(&mut self, now: Instant, reduced: bool) {
        let _ = self.close_agent_setup(now, reduced);
        let active_idx = self.active_demo_model_idx();
        let mode = self.shell_mode;
        self.model_popover.open(active_idx, now, mode, reduced);
    }

    pub(crate) fn is_agent_setup_open(&self) -> bool {
        self.agent_setup.open
    }

    #[cfg(test)]
    pub(crate) fn open_agent_setup(&mut self, now: Instant, reduced: bool) {
        let _ = self.close_model_popover(now, reduced);
        let mode = self.shell_mode;
        self.agent_setup.open(now, mode, reduced);
    }

    pub(crate) fn open_agent_setup_for_member(
        &mut self,
        member_id: u64,
        now: Instant,
        reduced: bool,
    ) -> bool {
        let _ = self.close_model_popover(now, reduced);
        let mode = self.shell_mode;
        self.agent_setup
            .open_edit_member(member_id, now, mode, reduced)
    }

    pub(crate) fn open_agent_setup_add_new(&mut self, now: Instant, reduced: bool) {
        let _ = self.close_model_popover(now, reduced);
        let mode = self.shell_mode;
        self.agent_setup.open_add_new(now, mode, reduced);
    }

    pub(crate) fn commit_agent_setup(&mut self, now: Instant, reduced: bool) -> Option<u64> {
        let mode = self.shell_mode;
        self.agent_setup.commit_and_close(now, mode, reduced)
    }

    pub(crate) fn close_agent_setup(&mut self, now: Instant, reduced: bool) -> bool {
        let mode = self.shell_mode;
        self.agent_setup.close(now, mode, reduced)
    }

    pub(crate) fn is_settings_open(&self) -> bool {
        self.feedback.settings_open
    }

    pub(crate) fn close_settings(&mut self, now: Instant, reduced: bool) -> bool {
        let mode = self.shell_mode;
        self.feedback.close_settings(now, mode, reduced)
    }

    pub(crate) fn close_model_popover(&mut self, now: Instant, reduced: bool) -> bool {
        let mode = self.shell_mode;
        self.model_popover.close(now, mode, reduced)
    }

    pub(crate) fn move_model_popover_highlight(&mut self, delta: isize) -> bool {
        self.model_popover.move_highlight(delta)
    }

    pub(crate) fn set_model_popover_highlight(&mut self, idx: usize) -> bool {
        self.model_popover.set_highlight(idx)
    }

    pub(crate) fn select_demo_model(&mut self, idx: usize, now: Instant, reduced: bool) -> bool {
        let clamped = idx.min(crate::motion_lab_popovers::DEMO_MODELS.len() - 1);
        let session_idx = self.active_session_idx();
        self.shell_sessions[session_idx].model_idx = clamped;
        self.model_popover.highlighted_idx = clamped;
        self.close_model_popover(now, reduced)
    }

    pub(crate) fn confirm_model_popover(&mut self, now: Instant, reduced: bool) -> bool {
        if !self.model_popover.open {
            return false;
        }
        let chosen = self.model_popover.highlighted_idx;
        self.select_demo_model(chosen, now, reduced)
    }

    pub(crate) fn open_command_palette_transition(&mut self, now: Instant, reduced: bool) {
        let mode = self.shell_mode;
        self.palette_transition.on_open(now, mode, reduced);
    }

    pub(crate) fn close_command_palette_transition(
        &mut self,
        snapshot: Option<PaletteCloseSnapshot>,
        now: Instant,
        reduced: bool,
    ) {
        let mode = self.shell_mode;
        self.palette_transition
            .on_close(snapshot, now, mode, reduced);
    }

    pub(crate) fn reset_command_palette_transition(&mut self) {
        self.palette_transition.reset();
    }

    pub(crate) fn sample_command_palette_visuals(
        &self,
        is_open: bool,
        now: Instant,
        reduced: bool,
    ) -> OverlayTransitionVisuals {
        self.palette_transition
            .visuals(is_open, self.full_window, now, self.shell_mode, reduced)
    }

    pub(crate) fn palette_close_snapshot(&self) -> Option<&PaletteCloseSnapshot> {
        self.palette_transition.close_snapshot.as_ref()
    }

    pub(crate) fn clear_palette_close_snapshot(&mut self) {
        self.palette_transition.clear_snapshot();
    }

    pub(crate) fn reset_shell_overlays(&mut self) {
        self.model_popover.reset();
        self.agent_setup.reset_overlay();
        self.feedback.reset_transient();
        self.palette_transition.reset();
        self.right_panel.reset();
    }

    pub(super) fn toggle_demo_mic(&mut self) {
        self.demo_mic_active = !self.demo_mic_active;
    }

    pub(super) fn toggle_demo_attach(&mut self) {
        self.demo_attach_active = !self.demo_attach_active;
    }

    pub(super) fn toggle_demo_build_mode(&mut self) {
        self.demo_plan_mode = !self.demo_plan_mode;
    }

    pub(super) fn toggle_demo_bypass(&mut self) {
        self.demo_bypass_active = !self.demo_bypass_active;
    }

    pub(super) fn toggle_demo_engine(&mut self) {
        self.demo_engine_native = !self.demo_engine_native;
    }
}

impl PlaygroundApp {
    pub(super) fn enter_full_window_motion_lab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.motion_lab.return_tab = self.state.tab;
        self.motion_lab.full_window = true;
        self.motion_lab.reset_shell_controls();
        self.motion_lab.reset_shell_overlays();
        self.motion_lab.session_switch_track.snap_to(1.0);
        self.motion_lab.snap_session_selection();
        let (rows, line_height_px) = {
            let input = self.motion_lab_composer_input.read(cx);
            (
                input.display_map().wrap_row_count(),
                input.line_height().map(f32::from),
            )
        };
        self.motion_lab.last_scale_factor.set(window.scale_factor());
        self.motion_lab
            .snap_composer_measured_rows(rows, line_height_px);
        self.motion_lab
            .composer_focus_track
            .set(0.0, Instant::now(), 0.0, true);
        self.motion_lab_trigger_startup_reveal(false, cx);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn exit_full_window_motion_lab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.motion_lab.full_window = false;
        self.motion_lab.reset_shell_controls();
        self.motion_lab.reset_shell_overlays();
        self.motion_lab.session_switch_track.snap_to(1.0);
        self.motion_lab.snap_session_selection();
        let mut height_track = self.motion_lab.composer_height_track.get();
        height_track.snap_to_target();
        self.motion_lab.composer_height_track.set(height_track);
        self.motion_lab
            .composer_focus_track
            .set(0.0, Instant::now(), 0.0, true);
        let target_tab = self.motion_lab.return_tab;
        self.switch_tab(target_tab, window, cx);
        cx.notify();
    }

    pub(super) fn motion_lab_handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.motion_lab.full_window {
            return false;
        }
        if self.motion_lab_handle_feedback_escape(window, cx) {
            return true;
        }
        if self.motion_lab_handle_agent_setup_escape(window, cx) {
            return true;
        }
        let vw: f32 = window.viewport_size().width.into();
        let reduced = self.state.motion_spec().is_reduced();
        let sidebar_is_overlay =
            vw < NARROW_BREAKPOINT_PX || self.motion_lab.layout_mode == ShellLayoutMode::Floating;
        match resolve_shell_escape_target(
            false,
            self.motion_lab.is_model_popover_open(),
            sidebar_is_overlay,
            self.motion_lab.sidebar_open,
        ) {
            ShellEscapeOutcome::DismissCommandPalette => false,
            ShellEscapeOutcome::DismissModelPopover => {
                self.motion_lab_dismiss_model_popover(window, cx);
                true
            }
            _ if self.motion_lab_close_right_panel(cx) => true,
            ShellEscapeOutcome::CloseNarrowSidebar => {
                self.motion_lab.set_sidebar_open(false, Instant::now(), reduced);
                cx.notify();
                true
            }
            ShellEscapeOutcome::ExitLab => {
                self.exit_full_window_motion_lab(window, cx);
                true
            }
        }
    }

    fn motion_lab_set_layout_mode(
        &mut self,
        layout_mode: ShellLayoutMode,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let vw: f32 = window.viewport_size().width.into();
        let reduced = self.state.motion_spec().is_reduced();
        self.motion_lab
            .set_layout_mode(layout_mode, vw, Instant::now(), reduced);
        cx.notify();
    }

    fn motion_lab_reconcile_narrow_overlap(
        &mut self,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) {
        self.motion_lab.narrow_reconcile_pending.set(false);
        let reduced = self.state.motion_spec().is_reduced();
        if self
            .motion_lab
            .reconcile_narrow_pane_overlap(viewport_w, Instant::now(), reduced)
        {
            cx.notify();
        }
    }

    pub(super) fn motion_lab_toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let reduced = self.state.motion_spec().is_reduced();
        self.motion_lab.toggle_sidebar(Instant::now(), reduced);
        cx.notify();
    }

    pub(super) fn motion_lab_set_mode(&mut self, mode: ShellMotionMode, cx: &mut Context<Self>) {
        let reduced = self.state.motion_spec().is_reduced();
        self.motion_lab.set_shell_mode(mode, Instant::now(), reduced);
        cx.notify();
    }

    pub(super) fn motion_lab_on_composer_change(&mut self, cx: &mut Context<Self>) {
        let draft = self.motion_lab_composer_input.read(cx).value().to_string();
        let reduced = self.state.motion_spec().is_reduced();
        self.motion_lab
            .set_active_session_draft(draft, Instant::now(), reduced);
        cx.notify();
    }

    pub(super) fn motion_lab_select_session(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let live_draft = self.motion_lab_composer_input.read(cx).value().to_string();
        let restored = self
            .motion_lab
            .switch_shell_session(idx, Some(live_draft), now, reduced);

        let mut changed = restored.is_some();
        if let Some(draft) = restored {
            self.motion_lab_composer_syncing = true;
            self.motion_lab_composer_input
                .update(cx, |input, cx| input.set_value(draft, window, cx));
            self.motion_lab_composer_syncing = false;
        }

        let vw: f32 = window.viewport_size().width.into();
        if self.motion_lab.layout_mode == ShellLayoutMode::Current
            && vw < NARROW_BREAKPOINT_PX
            && self.motion_lab.sidebar_open
        {
            self.motion_lab.set_sidebar_open(false, now, reduced);
            changed = true;
        }

        if changed {
            cx.notify();
        }
    }

    pub(super) fn motion_lab_on_composer_focus(&mut self, focused: bool, cx: &mut Context<Self>) {
        let reduced = self.state.motion_spec().is_reduced();
        self.motion_lab
            .set_composer_focused(focused, Instant::now(), reduced);
        cx.notify();
    }

    pub(super) fn motion_lab_submit_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.motion_lab_composer_input.read(cx).value().to_string();
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let Some(run_id) = self.motion_lab.start_shell_send(&draft, now, reduced) else {
            return;
        };

        self.motion_lab_composer_syncing = true;
        self.motion_lab_composer_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.motion_lab_composer_syncing = false;
        cx.notify();

        // Purely local staged thinking (~1.3s) -> progressive phrase/word streaming (~3.4s) -> settle;
        // stale timers are rejected by run_id and any next draft typed while working stays untouched.
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(SHELL_THINKING_DURATION)
                .await;

            loop {
                let next_delay = weak.update(cx, |this, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    let was_active_session = this.motion_lab.is_run_in_active_session(run_id);
                    let (offset_y, max_y) = this.motion_lab.scroll_metrics_for_run(run_id);
                    match this.motion_lab.advance_shell_run_with_scroll(
                        run_id,
                        Instant::now(),
                        reduced,
                        offset_y,
                        max_y,
                    ) {
                        ShellRunTick::Advanced { next_delay_ms } => {
                            if was_active_session {
                                cx.notify();
                            }
                            Some(Duration::from_millis(next_delay_ms))
                        }
                        ShellRunTick::Completed => {
                            let scheduled = this.motion_lab_schedule_pending_toast_timers(cx);
                            if was_active_session || scheduled {
                                cx.notify();
                            }
                            None
                        }
                        ShellRunTick::Ignored => None,
                    }
                });

                let Ok(Some(delay)) = next_delay else {
                    break;
                };
                cx.background_executor().timer(delay).await;
            }
        })
        .detach();
    }

    pub(super) fn motion_lab_stop_run(&mut self, cx: &mut Context<Self>) {
        let reduced = self.state.motion_spec().is_reduced();
        if self.motion_lab.stop_shell_run(Instant::now(), reduced) {
            cx.notify();
        }
    }

    fn motion_lab_on_transcript_scroll(
        &mut self,
        ev: &ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let delta_y: f32 = ev.delta.pixel_delta(window.line_height()).y.into();
        let offset_y: f32 = self.motion_lab.shell_scroll_handle.offset().y.into();
        let max_y: f32 = self.motion_lab.shell_scroll_handle.max_offset().y.into();
        self.motion_lab.on_shell_user_scroll(offset_y, max_y, delta_y);
        cx.notify();
    }

    fn motion_lab_on_transcript_mouse_up(&mut self, cx: &mut Context<Self>) {
        let offset_y: f32 = self.motion_lab.shell_scroll_handle.offset().y.into();
        let max_y: f32 = self.motion_lab.shell_scroll_handle.max_offset().y.into();
        self.motion_lab.on_shell_pointer_release(offset_y, max_y);
        cx.notify();
    }

    fn motion_lab_on_transcript_mouse_up_out(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.motion_lab.shell_pointer_down {
            return;
        }
        let session_idx = self.motion_lab.active_session_idx();
        self.motion_lab.shell_pointer_down = false;
        let weak = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.motion_lab.shell_pointer_down
                    || this.motion_lab.active_session_idx() != session_idx
                {
                    return;
                }
                let offset_y: f32 = this.motion_lab.shell_scroll_handle.offset().y.into();
                let max_y: f32 = this.motion_lab.shell_scroll_handle.max_offset().y.into();
                this.motion_lab.on_shell_pointer_release(offset_y, max_y);
                cx.notify();
            });
        });
    }

    fn shell_lab_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.motion_lab.is_shell_working() {
            self.motion_lab_stop_run(cx);
        } else {
            self.motion_lab_submit_composer(window, cx);
        }
        self.motion_lab_composer_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    fn lab_action(&mut self, index: usize, cx: &mut Context<Self>) {
        let now = Instant::now();
        let lab = &mut self.motion_lab;
        let timer = match index {
            0 => {
                lab.compact = !lab.compact;
                None
            }
            1 => {
                cx.write_to_clipboard(ClipboardItem::new_string(PROMPT.into()));
                lab.copied = Some(now);
                Some(Duration::from_millis(1400))
            }
            _ if lab.working(now) => {
                lab.sent = None;
                None
            }
            _ => {
                lab.sent = Some(now);
                Some(WORK)
            }
        };
        // Wake once for state changes even when motion is disabled.
        if let Some(delay) = timer {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(delay).await;
                let _ = weak.update(cx, |this, cx| {
                    if this.motion_lab.copied == Some(now) {
                        this.motion_lab.copied = None;
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn render_motion_lab(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lab = &self.motion_lab;
        let now = Instant::now();
        let motion = self.state.motion_spec();
        let reduced = motion.is_reduced();
        let working = lab.working(now);
        let age = lab
            .sent
            .map_or(0., |t| now.saturating_duration_since(t).as_secs_f32());
        let moving = lab.hover.iter().chain(&lab.press).any(|track| {
            track
                .start
                .is_some_and(|t| now.saturating_duration_since(t).as_secs_f32() * 1000. < lab.ms())
        });
        let compare_moving = lab.compare_demo.is_animating(now, motion);
        if !reduced && (moving || working || compare_moving) {
            self.request_paced_animation_frame(window, cx);
        }

        let lane = |fluid: bool, cx: &mut Context<Self>| {
            let animate = fluid && !reduced;
            let travel = if lab.long { 5. } else { 2.5 };
            let button = |i: usize, cx: &mut Context<Self>| {
                let hover = &lab.hover[i];
                let h = if animate {
                    hover.sample(now, lab.ms(), lab.spring())
                } else {
                    0.
                };
                let down = if animate {
                    lab.press[i].sample(now, lab.ms(), lab.spring())
                } else {
                    lab.press[i].target
                };
                let (path, rotation, dy) = match i {
                    0 => ("icons/settings.svg", 0.44 * h, 0.),
                    1 if lab.copied.is_some() => ("icons/check.svg", 0., 0.),
                    1 => ("icons/copy.svg", -0.09 * h, -travel * h * 0.6),
                    _ if working => ("icons/stop.svg", 0., 0.),
                    _ => ("icons/arrow-up.svg", 0., -travel * h),
                };
                let scale = if animate {
                    1. + h * 0.05 - down * 0.15
                } else {
                    1.
                };
                let bg = if i == 2 {
                    p.ink_1
                } else if hover.target > 0. {
                    p.hover
                } else {
                    p.bg_1
                };
                let width = if animate { 32. - down * 2. } else { 32. };
                div()
                    .id(("lab-icon", i + 3 * fluid as usize))
                    .size(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        this.motion_lab.interact(i, false, *over);
                        if !*over {
                            this.motion_lab.interact(i, true, false);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.motion_lab.interact(i, true, true);
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.motion_lab.interact(i, true, false);
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.lab_action(i, cx)))
                    .child(
                        div()
                            .size(px(width))
                            .rounded(px(if i == 2 { 16. } else { 6. }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(bg)
                            .opacity(1. - down.clamp(0., 1.) * 0.18)
                            .child(
                                svg()
                                    .path(path)
                                    .size(px(17.))
                                    .text_color(if i == 2 { p.bg_1 } else { p.ink_1 })
                                    .with_transformation(
                                        Transformation::rotate(gpui_kit::radians(rotation))
                                            .with_scaling(size(scale, scale))
                                            .with_translation(point(px(0.), px(dy))),
                                    ),
                            ),
                    )
            };
            let progress = if reduced {
                1.
            } else {
                (age * 1000. / if fluid { lab.ms() } else { 180. }).min(1.)
            };
            let lift = if animate {
                12. * (1. - progress).powi(3)
            } else {
                0.
            };
            div()
                .flex_1()
                .min_w(px(205.))
                .flex()
                .flex_col()
                .gap_2()
                .text_size(px(13.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_medium()
                                .child(if fluid { "Fluid" } else { "Crisp" }),
                        )
                        .child(
                            div()
                                .text_color(p.ink_2)
                                .text_size(px(11.))
                                .child(if fluid { "Prototype" } else { "Reference" }),
                        ),
                )
                .child(
                    div()
                        .h(px(80.))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap_2()
                        .when(lab.sent.is_some(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .opacity(progress)
                                    .relative()
                                    .top(px(lift))
                                    .child(
                                        div()
                                            .rounded(px(10.))
                                            .bg(p.bg_2)
                                            .px_2()
                                            .py_1()
                                            .child(PROMPT),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_color(p.ink_2)
                                .child(if working {
                                    "Thinking"
                                } else if lab.sent.is_some() {
                                    "Review complete"
                                } else {
                                    "Ready"
                                })
                                .when(working, |d| {
                                    d.children((0..3).map(|i| {
                                        let phase = age * 5. - i as f32 * 0.8;
                                        let wave = if reduced { 0. } else { phase.sin() };
                                        div()
                                            .size(px(4.))
                                            .rounded(px(2.))
                                            .bg(p.signal)
                                            .opacity(0.65 + 0.35 * wave)
                                            .relative()
                                            .top(px(if animate { -travel * wave } else { 0. }))
                                    }))
                                }),
                        ),
                )
                .child(
                    div()
                        .bg(p.bg_1)
                        .rounded(px(10.))
                        .border_1()
                        .border_color(p.line_strong)
                        .p_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .px_1()
                                .text_color(if working { p.ink_2 } else { p.ink_1 })
                                .child(if working { "Ask Mu…" } else { PROMPT }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(button(0, cx))
                                .child(button(1, cx))
                                .when(lab.copied.is_some(), |d| {
                                    d.child(div().text_size(px(11.)).child("Copied"))
                                })
                                .child(div().flex_1())
                                .child(button(2, cx)),
                        ),
                )
        };
        let controls = [
            if lab.slow { "520 ms" } else { "260 ms" },
            if lab.long {
                "Long travel"
            } else {
                "Short travel"
            },
            if lab.soft { "Ease out" } else { "Spring" },
            "Reset",
        ];
        let full_window_banner = surface_card(p, true, px(10.))
            .px_3()
            .py_2p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        svg()
                                            .path("icons/sidebar.svg")
                                            .size(px(14.))
                                            .text_color(p.signal),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_semibold()
                                            .text_color(p.ink_1)
                                            .child("Full-Window Shell Motion Lab"),
                                    )
                                    .child(status_badge(
                                        p,
                                        lab.shell_mode.label(),
                                        BadgeTone::Accent,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_2)
                                    .child("Compare Crisp (200ms drawer) and Fluid (500ms cubic-bezier(0.30, 0.18, 0.32, 1)) in a full-viewport Mu workspace. QA launch: --motion-lab"),
                            ),
                    )
                    .child(
                        action_button(
                            "open-full-window-motion-lab",
                            p,
                            ButtonVariant::Primary,
                            "Open Full-Window Lab",
                            px(12.),
                            px(6.),
                        )
                        .px(px(12.))
                        .py(px(6.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.enter_full_window_motion_lab(window, cx);
                        })),
                    ),
            );

        let refresh_policy = self.state.refresh_policy();
        let refresh_selector = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.ink_2)
                    .child("Refresh pacing"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(7.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line)
                    .children(RefreshPolicy::ALL.into_iter().enumerate().map(|(i, policy)| {
                        let active = refresh_policy == policy;
                        let hover_bg = p.hover;
                        div()
                            .id(("motion-lab-refresh-policy", i))
                            .px(px(9.))
                            .h(px(22.))
                            .rounded(px(5.))
                            .bg(if active { p.signal_soft } else { p.bg_2 })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(!active, |d| d.hover(move |s| s.bg(hover_bg)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    this.set_refresh_policy(policy, cx);
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(if active {
                                        accent_label_ink(p)
                                    } else {
                                        p.ink_2
                                    })
                                    .child(policy.label()),
                            )
                    })),
            );

        div().flex().flex_col().gap_3().py_2()
            .child(div().font_medium().text_size(px(17.)).child("Motion Lab"))
            .child(full_window_banner)
            .child(refresh_selector)
            .child(lab.compare_demo.render(p, self.workspace_panel_bg(p), now, motion, cx))
            .child(div().text_color(p.ink_2).text_size(px(12.)).child(if reduced { "Motion is off. Check the Instant and reduced motion settings in Appearance." } else { "Hover, press or send in either preview. Both play together. No request leaves the playground." }))
            .child(div().flex().flex_wrap().gap_4().child(lane(false,cx)).child(lane(true,cx)))
            .when(!lab.compact, |d| d.child(div().flex().flex_wrap().gap_1().items_center().text_size(px(12.)).child("Tune Fluid")
                .children(controls.into_iter().enumerate().map(|(i,label)| action_button(("motion-control",i),p,ButtonVariant::Secondary,label,px(12.),px(6.))
                    .on_click(cx.listener(move |this,_,_,cx| {
                        let lab = &mut this.motion_lab;
                        match i { 0 => lab.slow = !lab.slow, 1 => lab.long = !lab.long, 2 => lab.soft = !lab.soft, _ => *lab = MotionLab::default() }
                        cx.notify();
                    }))))))
            .into_any_element()
    }

    pub(super) fn render_full_window_motion_lab(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lab = &self.motion_lab;
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = lab.shell_mode;
        let raw_progress = lab.sidebar_track.sample(now, reduced);

        let shell_working = lab.is_shell_working_at(now);

        lab.last_scale_factor.set(window.scale_factor());
        let (composer_rows, composer_line_height_px) = {
            let input = self.motion_lab_composer_input.read(cx);
            (
                input.display_map().wrap_row_count(),
                input.line_height().map(f32::from),
            )
        };
        let _ = lab.sync_composer_measured_rows(
            composer_rows,
            composer_line_height_px,
            now,
            reduced,
        );

        if lab.should_request_display_frame(now, reduced) {
            self.request_paced_animation_frame(window, cx);
        }

        let viewport_w: f32 = window.viewport_size().width.into();
        lab.last_viewport_w.set(viewport_w);
        let session = SHELL_SESSIONS[lab.active_session.min(SHELL_SESSIONS.len() - 1)];

        // Static Mu chrome & flat split shared by Crisp and Fluid (no unified topbar or inset sheet).
        let chrome_bg = p.bg_0;

        let floating_geom = if lab.layout_mode == ShellLayoutMode::Floating {
            let right_progress = lab
                .right_panel
                .slide_track
                .sample(now, reduced)
                .clamp(0.0, 1.0);
            Some(floating::compute_floating_shell_geometry(
                viewport_w,
                lab.sidebar_open,
                raw_progress,
                lab.right_panel.open,
                right_progress,
                lab.last_opened_pane,
            ))
        } else {
            None
        };

        let (geom, right_panel_geom) = if let Some(fg) = floating_geom {
            (fg.workspace, None)
        } else {
            let base_geom = compute_shell_geometry(viewport_w, mode, raw_progress, reduced);
            let rp_geom = lab.right_panel.compute_geometry(
                viewport_w,
                base_geom,
                lab.sidebar_open,
                now,
                mode,
                reduced,
            );
            let adj_geom =
                motion_lab_panels::adjust_workspace_geometry_for_right_panel(base_geom, rp_geom);
            (adj_geom, Some(rp_geom))
        };

        let needs_narrow_reconcile = if let Some(fg) = floating_geom {
            !fg.can_show_both
        } else {
            geom.is_narrow
        };
        if needs_narrow_reconcile
            && lab.sidebar_open
            && lab.right_panel.open
            && !lab.narrow_reconcile_pending.get()
        {
            lab.narrow_reconcile_pending.set(true);
            cx.spawn(async move |weak, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.motion_lab_reconcile_narrow_overlap(viewport_w, cx);
                });
            })
            .detach();
        }

        let top_bar = self.render_shell_top_bar(
            p, chrome_bg, viewport_w, geom, session, now, reduced, cx,
        );

        let docked_sidebar = if floating_geom.is_none() && !geom.is_narrow {
            Some(
                div()
                    .id("motion-shell-sidebar-clip")
                    .w(px(geom.sidebar_docked_w))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .overflow_hidden()
                    .bg(chrome_bg)
                    .when(geom.sidebar_docked_w > 0.5, |d| {
                        d.border_r_1()
                            .border_color(p.line)
                            .child(self.render_shell_sidebar_contents(
                                p, chrome_bg, geom, false, now, reduced, cx,
                            ))
                    }),
            )
        } else {
            None
        };

        let main_workspace = div()
            .id("motion-shell-workspace-panel")
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(chrome_bg)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.render_shell_transcript(
                p, geom, session, now, reduced, cx,
            ))
            .child(self.render_shell_composer(
                p,
                geom,
                shell_working,
                now,
                reduced,
                window,
                cx,
            ));

        let narrow_overlay =
            if floating_geom.is_none() && geom.is_narrow && geom.sidebar_clip_w > 0.5 {
                let mut backdrop = p.backdrop;
                backdrop.a = geom.overlay_backdrop_opacity;
                Some(
                    div()
                        .id("motion-shell-narrow-overlay")
                        .absolute()
                        .inset_0()
                        .child(
                            div()
                                .id("motion-shell-narrow-backdrop")
                                .absolute()
                                .inset_0()
                                .bg(backdrop)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        let reduced = this.state.motion_spec().is_reduced();
                                        this.motion_lab.set_sidebar_open(
                                            false,
                                            Instant::now(),
                                            reduced,
                                        );
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("motion-shell-narrow-drawer")
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(px(geom.sidebar_clip_w))
                                .flex()
                                .overflow_hidden()
                                .bg(chrome_bg)
                                .border_r_1()
                                .border_color(p.line_strong)
                                .child(self.render_shell_sidebar_contents(
                                    p, chrome_bg, geom, false, now, reduced, cx,
                                )),
                        ),
                )
            } else {
                None
            };

        let right_panel_docked = right_panel_geom.and_then(|rp| {
            self.render_right_panel_docked(p, chrome_bg, rp, session, now, reduced, cx)
        });
        let right_panel_overlay = right_panel_geom.and_then(|rp| {
            self.render_right_panel_overlay(p, chrome_bg, rp, session, now, reduced, cx)
        });

        let floating_left_spacer = floating_geom.and_then(|fg| {
            if fg.left_spacer_w <= 0.5 {
                return None;
            }
            Some(
                div()
                    .id("motion-shell-floating-left-spacer")
                    .w(px(fg.left_spacer_w))
                    .h_full()
                    .flex_shrink_0(),
            )
        });

        let floating_right_spacer = floating_geom.and_then(|fg| {
            if fg.right_spacer_w <= 0.5 {
                return None;
            }
            Some(
                div()
                    .id("motion-shell-floating-right-spacer")
                    .w(px(fg.right_spacer_w))
                    .h_full()
                    .flex_shrink_0(),
            )
        });

        let floating_left_sheet = floating_geom.and_then(|fg| {
            if !fg.left_sheet.visible {
                return None;
            }
            let sheet = fg.left_sheet;
            let sheet_bg = self.workspace_panel_bg(p);
            Some(
                div()
                    .id("motion-shell-floating-sidebar")
                    .absolute()
                    .top(px(sheet.inset_px))
                    .bottom(px(sheet.inset_px))
                    .left(px(sheet.edge_offset_px))
                    .w(px(sheet.width_px))
                    .flex()
                    .overflow_hidden()
                    .rounded(px(sheet.radius_px))
                    .bg(sheet_bg)
                    .border_1()
                    .border_color(p.line_strong)
                    .shadow(floating::floating_sheet_shadows(
                        p,
                        FloatingPaneSide::Sidebar,
                        sheet.progress,
                    ))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(self.render_shell_sidebar_contents(
                        p, sheet_bg, geom, true, now, reduced, cx,
                    )),
            )
        });

        let floating_right_sheet = floating_geom.and_then(|fg| {
            self.render_right_panel_floating(p, fg.right_sheet, session, now, reduced, cx)
        });

        div()
            .id("full-window-motion-lab")
            .relative()
            .size_full()
            .bg(chrome_bg)
            .text_color(p.ink_1)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(top_bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .bg(chrome_bg)
                    .children(docked_sidebar)
                    .children(floating_left_spacer)
                    .child(main_workspace)
                    .children(floating_right_spacer)
                    .children(right_panel_docked)
                    .children(narrow_overlay)
                    .children(right_panel_overlay)
                    .children(floating_left_sheet)
                    .children(floating_right_sheet),
            )
            .children(self.render_shell_model_popover_backdrop(cx))
            .children(self.render_shell_agent_setup_backdrop(cx))
            .children(self.render_shell_feedback_overlays(p, window, now, reduced, cx))
            .into_any_element()
    }

    pub(crate) fn attach_shell_control_hover_release(
        el: Stateful<Div>,
        control: ShellControl,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        el.on_hover(cx.listener(move |this, over: &bool, _, cx| {
            let reduced = this.state.motion_spec().is_reduced();
            if this
                .motion_lab
                .set_shell_control_hover(control, *over, Instant::now(), reduced)
            {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                if this
                    .motion_lab
                    .set_shell_control_press(control, false, Instant::now(), reduced)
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
                    .set_shell_control_press(control, false, Instant::now(), reduced)
                {
                    cx.notify();
                }
            }),
        )
    }

    fn attach_shell_control_feedback(
        el: Stateful<Div>,
        control: ShellControl,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        Self::attach_shell_control_hover_release(el, control, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                if this
                    .motion_lab
                    .set_shell_control_press(control, true, Instant::now(), reduced)
                {
                    cx.notify();
                }
            }),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shell_top_bar(
        &self,
        p: &OledPalette,
        chrome_bg: Rgba,
        viewport_w: f32,
        geom: ShellFrameGeometry,
        session: SampleSession,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let mode = lab.shell_mode;
        let layout_mode = lab.layout_mode;
        let density = floating::compute_top_bar_density(viewport_w);
        let rad = px(6.);
        let selected_ink = accent_label_ink(p);

        let (toggle_h, toggle_d) = lab.sample_shell_control(ShellControl::SidebarToggle, now, reduced);
        let toggle_vis = compute_shell_control_visuals(
            if lab.sidebar_open { p.bg_2 } else { chrome_bg },
            p.hover,
            toggle_h,
            toggle_d,
            mode,
            reduced,
        );
        let toggle_icon_color = if lab.sidebar_open {
            p.ink_1
        } else {
            lerp_rgba(p.ink_2, p.ink_1, toggle_h)
        };

        // Anchored left cluster: toggle + Mu mark stay invariant at x=12px across all frames.
        let toggle_btn = Self::attach_shell_control_hover_release(
            div()
                .id("motion-shell-sidebar-toggle")
                .flex_shrink_0()
                .w(px(28.))
                .h(px(28.))
                .rounded(rad)
                .bg(toggle_vis.bg_color)
                .opacity(toggle_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer(),
            ShellControl::SidebarToggle,
            cx,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                // TitleBar is a drag region on Windows; act immediately on press.
                window.prevent_default();
                let reduced = this.state.motion_spec().is_reduced();
                this.motion_lab.set_shell_control_press(
                    ShellControl::SidebarToggle,
                    true,
                    Instant::now(),
                    reduced,
                );
                this.motion_lab_toggle_sidebar(cx);
            }),
        )
        .on_click(cx.listener(|this, ev: &gpui_kit::ClickEvent, _, cx| {
            if ev.is_keyboard() {
                this.motion_lab_toggle_sidebar(cx);
            }
        }))
        .child(
            svg()
                .path("icons/sidebar.svg")
                .size(px(15.))
                .text_color(toggle_icon_color)
                .with_transformation(
                    Transformation::default()
                        .with_scaling(size(toggle_vis.icon_scale, toggle_vis.icon_scale))
                        .with_translation(point(px(0.), px(toggle_vis.icon_dy_px))),
                ),
        );

        let anchored_cluster = div()
            .flex_shrink_0()
            .w(px(ANCHORED_CLUSTER_WIDTH_PX))
            .pl(px(geom.anchored_toggle_x))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(toggle_btn)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(p.is_light, |d| {
                        d.size(px(22.)).rounded(px(5.)).bg(rgb(0x1C1C20))
                    })
                    .child(
                        img("icons/mu-logo.png")
                            .size(px(if p.is_light { 17. } else { 20. }))
                            .rounded(px(3.)),
                    ),
            );

        // Static title cluster: omitted under 800px so controls + native window buttons never clip;
        // truncated cleanly within leftover flex space at wider sizes.
        let title_cluster = if density.show_title {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .font_medium()
                        .text_color(p.ink_1)
                        .truncate()
                        .child(session.title),
                )
                .when(density.show_branch_badge, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(p.bg_2)
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                svg()
                                    .path("icons/branch.svg")
                                    .size(px(11.5))
                                    .text_color(p.ink_3),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.ink_2)
                                    .child(session.repo_branch),
                            ),
                    )
                })
        } else {
            div().flex_1().min_w_0()
        };

        // Segmented Crisp | Fluid mode switcher
        let mode_switcher = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line)
            .children(ShellMotionMode::ALL.into_iter().enumerate().map(|(i, m)| {
                let ctrl = ShellControl::Mode(i);
                let active = mode == m;
                let (m_h, m_d) = lab.sample_shell_control(ctrl, now, reduced);
                let base_bg = if active { p.signal_soft } else { p.bg_2 };
                let hover_bg = if active { p.signal_soft } else { p.hover };
                let vis = compute_shell_control_visuals(base_bg, hover_bg, m_h, m_d, mode, reduced);
                let label_color = if active {
                    selected_ink
                } else {
                    lerp_rgba(p.ink_2, p.ink_1, m_h * 0.65)
                };
                Self::attach_shell_control_hover_release(
                    div()
                        .id(("motion-shell-mode", i))
                        .px(px(if geom.is_narrow { 5. } else { 8. }))
                        .h(px(22.))
                        .rounded(px(5.))
                        .bg(vis.bg_color)
                        .opacity(vis.button_opacity)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer(),
                    ctrl,
                    cx,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        let reduced = this.state.motion_spec().is_reduced();
                        this.motion_lab_set_mode(m, cx);
                        this.motion_lab.set_shell_control_press(
                            ctrl,
                            true,
                            Instant::now(),
                            reduced,
                        );
                    }),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_medium()
                        .text_color(label_color)
                        .child(m.label()),
                )
            }));

        // Segmented Current | Floating layout switcher
        let layout_switcher = div()
            .id("motion-shell-layout-switcher")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(p.bg_2)
            .border_1()
            .border_color(if layout_mode == ShellLayoutMode::Floating {
                p.line_strong
            } else {
                p.line
            })
            .children(ShellLayoutMode::ALL.into_iter().enumerate().map(|(i, lm)| {
                let ctrl = ShellControl::Layout(i);
                let active = layout_mode == lm;
                let (l_h, l_d) = lab.sample_shell_control(ctrl, now, reduced);
                let base_bg = if active { p.signal_soft } else { p.bg_2 };
                let hover_bg = if active { p.signal_soft } else { p.hover };
                let vis = compute_shell_control_visuals(base_bg, hover_bg, l_h, l_d, mode, reduced);
                let label_color = if active {
                    selected_ink
                } else {
                    lerp_rgba(p.ink_2, p.ink_1, l_h * 0.7)
                };
                let tip = lm.tooltip();
                Self::attach_shell_control_hover_release(
                    div()
                        .id(("motion-shell-layout", i))
                        .px(px(if geom.is_narrow { 5. } else { 8. }))
                        .h(px(22.))
                        .rounded(px(5.))
                        .bg(vis.bg_color)
                        .opacity(vis.button_opacity)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer(),
                    ctrl,
                    cx,
                )
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        let reduced = this.state.motion_spec().is_reduced();
                        this.motion_lab_set_layout_mode(lm, window, cx);
                        this.motion_lab.set_shell_control_press(
                            ctrl,
                            true,
                            Instant::now(),
                            reduced,
                        );
                    }),
                )
                .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                    if ev.is_keyboard() {
                        this.motion_lab_set_layout_mode(lm, window, cx);
                    }
                }))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_medium()
                        .text_color(label_color)
                        .child(if density.compact_layout_labels {
                            lm.compact_label()
                        } else {
                            lm.label()
                        }),
                )
            }));

        // Segmented Display | 60 FPS refresh pacing selector (local playground policy).
        let active_refresh = self.state.refresh_policy();
        let refresh_switcher = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line)
            .children(RefreshPolicy::ALL.into_iter().enumerate().map(|(i, policy)| {
                let active = active_refresh == policy;
                let hover_bg = p.hover;
                div()
                    .id(("motion-shell-refresh", i))
                    .px(px(if geom.is_narrow {
                        5.
                    } else if density.compact_refresh_labels {
                        6.
                    } else {
                        8.
                    }))
                    .h(px(22.))
                    .rounded(px(5.))
                    .bg(if active { p.signal_soft } else { p.bg_2 })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(!active, |d| d.hover(move |s| s.bg(hover_bg)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            this.set_refresh_policy(policy, cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(if active { selected_ink } else { p.ink_2 })
                            .child(if density.compact_refresh_labels {
                                policy.short_label()
                            } else {
                                policy.label()
                            }),
                    )
            }));

        let (exit_h, exit_d) = lab.sample_shell_control(ShellControl::Exit, now, reduced);
        let exit_vis =
            compute_shell_control_visuals(p.bg_0, p.hover, exit_h, exit_d, mode, reduced);
        let exit_button = Self::attach_shell_control_hover_release(
            div()
                .id("motion-shell-exit")
                .flex_shrink_0()
                .h(px(26.))
                .px(px(if density.icon_only_exit { 6. } else { 8. }))
                .rounded(rad)
                .bg(exit_vis.bg_color)
                .border_1()
                .border_color(lerp_rgba(p.line, p.line_strong, exit_h))
                .opacity(exit_vis.button_opacity)
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer(),
            ShellControl::Exit,
            cx,
        )
        .when(density.icon_only_exit, |d| {
            d.tooltip(|window, cx| Tooltip::new("Back to Playground (Esc)").build(window, cx))
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                window.prevent_default();
                this.exit_full_window_motion_lab(window, cx);
            }),
        )
        .child(
            svg()
                .path("icons/reply.svg")
                .size(px(12.5))
                .text_color(lerp_rgba(p.ink_2, p.ink_1, exit_h))
                .with_transformation(
                    Transformation::default()
                        .with_scaling(size(exit_vis.icon_scale, exit_vis.icon_scale))
                        .with_translation(point(px(0.), px(exit_vis.icon_dy_px))),
                ),
        )
        .when(!density.icon_only_exit, |d| {
            d.child(
                div()
                    .text_size(px(11.5))
                    .font_medium()
                    .text_color(p.ink_1)
                    .child(if density.compact_exit_label {
                        "Exit"
                    } else {
                        "Back to Playground"
                    }),
            )
        });

        div().w_full().bg(chrome_bg).child(
            TitleBar::new()
                .h(px(42.))
                .bg(chrome_bg)
                .border_color(p.line)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr(px(if geom.is_narrow { 4. } else { 8. }))
                        .flex()
                        .items_center()
                        .gap(px(density.group_gap_px))
                        .overflow_hidden()
                        .child(anchored_cluster)
                        .child(title_cluster)
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(density.group_gap_px))
                                .when(reduced && density.show_reduced_badge, |d| {
                                    d.child(status_badge(
                                        p,
                                        "Reduced motion",
                                        BadgeTone::Warning,
                                    ))
                                })
                                .child(mode_switcher)
                                .child(layout_switcher)
                                .child(refresh_switcher)
                                .child(div().w(px(1.)).h(px(14.)).bg(p.line))
                                .child(self.render_right_panel_toolbar_trigger(
                                    p, geom, now, reduced, cx,
                                ))
                                .child(exit_button),
                        ),
                ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shell_sidebar_contents(
        &self,
        p: &OledPalette,
        chrome_bg: Rgba,
        geom: ShellFrameGeometry,
        floating: bool,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let mode = lab.shell_mode;
        let rad = px(6.);

        let groups = ["Pinned", "Today", "Yesterday"];
        let active_session_idx = lab.active_session_idx();
        let highlight_rect = lab.sample_session_highlight(now, reduced);
        let mut list_col = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(10.))
            .py(px(6.))
            .child(bounds_capture_canvas(
                lab.session_row_bounds.container_cell(),
            ))
            .when_some(highlight_rect, |d, rect| {
                d.child(render_sliding_highlight(
                    rect,
                    p.bg_2,
                    Some(p.line),
                    p.signal,
                    7.0,
                ))
            });

        for group in groups {
            let items: Vec<(usize, SampleSession)> = SHELL_SESSIONS
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, s)| s.group == group)
                .collect();
            if items.is_empty() {
                continue;
            }
            let mut section = div().w_full().flex().flex_col().gap(px(2.)).child(
                crate::ui::primitives::section_label(p, group.to_uppercase())
                    .px(px(8.))
                    .pt(px(2.))
                    .pb(px(2.)),
            );
            for (idx, sess) in items {
                let ctrl = ShellControl::SessionRow(idx);
                let selected_t = lab.sample_session_selected(idx, now, reduced);
                let (row_h, row_d) = lab.sample_shell_control(ctrl, now, reduced);
                let vis = compute_session_row_visuals(
                    p,
                    chrome_bg,
                    selected_t,
                    row_h,
                    row_d,
                    mode,
                    reduced,
                );
                let pre_measure_selected = highlight_rect.is_none() && idx == active_session_idx;
                let row_bg = if pre_measure_selected {
                    p.bg_2
                } else {
                    vis.bg_color
                };
                section = section.child(
                    Self::attach_shell_control_feedback(
                        div()
                            .id(("motion-shell-session", idx))
                            .relative()
                            .w_full()
                            .px(px(8.))
                            .py(px(7.))
                            .rounded(px(7.))
                            .bg(row_bg)
                            .when(pre_measure_selected, |d| d.border_1().border_color(p.line))
                            .opacity(vis.row_opacity)
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer(),
                        ctrl,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.motion_lab_select_session(idx, window, cx);
                    }))
                    .child(bounds_capture_canvas(lab.session_row_bounds.row_cell(idx)))
                    .when(pre_measure_selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(2.5))
                                .rounded_r(px(2.))
                                .bg(p.signal),
                        )
                    })
                    .child(
                        svg()
                            .path(provider_svg_path(sess.provider))
                            .size(px(13.))
                            .flex_shrink_0()
                            .text_color(vis.icon_color)
                            .with_transformation(
                                Transformation::default()
                                    .with_scaling(size(vis.icon_scale, vis.icon_scale))
                                    .with_translation(point(px(0.), px(vis.icon_dy_px))),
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
                                    .text_size(px(12.5))
                                    .font_medium()
                                    .text_color(vis.title_color)
                                    .truncate()
                                    .child(sess.title),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(vis.meta_color)
                                    .truncate()
                                    .child(sess.repo_branch),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(vis.meta_color)
                            .child(sess.age),
                    ),
                );
            }
            list_col = list_col.child(section);
        }

        let (folder_h, _) = lab.sample_shell_control(ShellControl::SidebarFolder, now, reduced);
        let folder_vis =
            compute_shell_control_visuals(chrome_bg, p.hover, folder_h, 0.0, mode, reduced);
        let (compose_h, compose_d) =
            lab.sample_shell_control(ShellControl::SidebarCompose, now, reduced);
        let compose_vis =
            compute_shell_control_visuals(chrome_bg, p.hover, compose_h, compose_d, mode, reduced);

        // Fixed-width inner container inside outer clip box so text & controls never reflow mid-motion.
        div()
            .w(px(geom.rail_content_w))
            .min_w(px(geom.rail_content_w))
            .flex_shrink_0()
            .h_full()
            .relative()
            .left(px(geom.sidebar_content_shift_x))
            .when(floating, |d| d.pt(px(6.)).pb(px(4.)))
            .flex()
            .flex_col()
            .child(
                // Top rail utility row (Search + Folder + Compose — native Mu left rail feel)
                div()
                    .w_full()
                    .px(px(10.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(rad)
                            .bg(if p.is_light { p.bg_0 } else { p.bg_1 })
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/search.svg")
                                    .size(px(12.5))
                                    .flex_shrink_0()
                                    .text_color(p.ink_3),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_3)
                                    .truncate()
                                    .child("Search sessions…"),
                            ),
                    )
                    .child(
                        div()
                            .id("motion-shell-folder")
                            .flex_shrink_0()
                            .size(px(28.))
                            .rounded(rad)
                            .bg(folder_vis.bg_color)
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                                let reduced = this.state.motion_spec().is_reduced();
                                if this.motion_lab.set_shell_control_hover(
                                    ShellControl::SidebarFolder,
                                    *over,
                                    Instant::now(),
                                    reduced,
                                ) {
                                    cx.notify();
                                }
                            }))
                            .child(
                                svg()
                                    .path("icons/folder.svg")
                                    .size(px(14.))
                                    .text_color(lerp_rgba(p.ink_2, p.ink_1, folder_h))
                                    .with_transformation(Transformation::default().with_scaling(
                                        size(folder_vis.icon_scale, folder_vis.icon_scale),
                                    )),
                            ),
                    )
                    .child(
                        Self::attach_shell_control_feedback(
                            div()
                                .id("motion-shell-compose")
                                .flex_shrink_0()
                                .size(px(28.))
                                .rounded(rad)
                                .bg(compose_vis.bg_color)
                                .opacity(compose_vis.button_opacity)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer(),
                            ShellControl::SidebarCompose,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.motion_lab_select_session(0, window, cx);
                            this.motion_lab_composer_input
                                .update(cx, |input, cx| input.focus(window, cx));
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/compose.svg")
                                .size(px(14.))
                                .text_color(lerp_rgba(p.ink_2, p.ink_1, compose_h))
                                .with_transformation(
                                    Transformation::default()
                                        .with_scaling(size(
                                            compose_vis.icon_scale,
                                            compose_vis.icon_scale,
                                        ))
                                        .with_translation(point(
                                            px(0.),
                                            px(compose_vis.icon_dy_px),
                                        )),
                                ),
                        ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("motion-shell-sidebar-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&self.motion_lab.sidebar_scroll_handle)
                            .child(div().w_full().flex_none().child(list_col)),
                    )
                    .vertical_scrollbar(&self.motion_lab.sidebar_scroll_handle),
            )
            .child(self.render_shell_sidebar_footer(p, chrome_bg, now, reduced, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shell_transcript(
        &self,
        p: &OledPalette,
        geom: ShellFrameGeometry,
        session: SampleSession,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let active_session = lab.active_session_idx();
        let scroll_max_y: f32 = lab.shell_scroll_handle.max_offset().y.into();
        let _ = lab.step_transcript_scroll_nav_with_metrics(scroll_max_y, now, reduced);
        let code_bg = p.bg_1;
        let user_bg = p.bg_2;
        let switch_progress = lab.session_switch_track.sample(now, reduced);
        let switch_vis = compute_session_switch_visuals(switch_progress, lab.shell_mode, reduced);

        // Smoothly reserve right clearance for the floating scroll-nav buttons (52px) from actual
        // remaining_panel_w and restore symmetric margins once excess room is available.
        let transcript_layout =
            compute_transcript_column_layout(geom.remaining_panel_w, geom.content_pad_x);
        let transcript_col_w = transcript_layout.transcript_col_w;
        let user_bubble_max_w = 560.0_f32.min(transcript_col_w).max(0.0);

        let mut thread = div()
            .w(px(transcript_col_w))
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(20.))
            .when(switch_vis.opacity < 0.999, |d| d.opacity(switch_vis.opacity))
            .when(switch_vis.offset_y_px.abs() > 0.01, |d| {
                d.relative().top(px(switch_vis.offset_y_px))
            });

        // Session context strip
        thread = thread.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .pb(px(4.))
                .border_b_1()
                .border_color(p.line)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            svg()
                                .path(provider_svg_path(session.provider))
                                .size(px(14.))
                                .text_color(p.signal),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_medium()
                                .text_color(p.ink_1)
                                .child(session.model_name),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.ink_3)
                                .child(session.repo_branch),
                        ),
                )
                .child(status_badge(
                    p,
                    lab.shell_mode.spec_label(reduced),
                    if reduced {
                        BadgeTone::Warning
                    } else {
                        BadgeTone::Neutral
                    },
                )),
        );

        // User turn 1
        thread = thread.child(
            div().w_full().min_w_0().flex().justify_end().child(
                div()
                    .min_w_0()
                    .max_w(px(user_bubble_max_w))
                    .overflow_hidden()
                    .rounded(px(12.))
                    .bg(user_bg)
                    .border_1()
                    .border_color(p.line)
                    .px(px(14.))
                    .py(px(10.))
                    .text_size(px(13.))
                    .text_color(p.ink_1)
                    .child(session.user_turn_1),
            ),
        );

        // Assistant turn 1 (tool summary + prose + code card + bullets)
        thread = thread.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(18.))
                                .rounded(px(5.))
                                .bg(p.signal_soft)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    svg()
                                        .path(provider_svg_path(session.provider))
                                        .size(px(11.))
                                        .text_color(p.signal_soft_fg),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(p.ink_2)
                                .child(session.model_name),
                        ),
                )
                .child(self.render_shell_tool_activity_card(
                    p,
                    ToolCardId::SessionSample(active_session),
                    session.tool_summary,
                    Some(session.code_file),
                    false,
                    transcript_col_w,
                    now,
                    reduced,
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.ink_1)
                        .child(session.assistant_intro),
                )
                .child(
                    div()
                        .w_full()
                        .rounded(px(9.))
                        .bg(code_bg)
                        .border_1()
                        .border_color(p.line)
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .border_b_1()
                                .border_color(p.line)
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            svg()
                                                .path("icons/terminal.svg")
                                                .size(px(12.))
                                                .text_color(p.ink_3),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_medium()
                                                .text_color(p.ink_2)
                                                .child(session.code_file),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.ink_3)
                                        .child("Rust"),
                                ),
                        )
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(10.))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .children(session.code_lines.iter().map(|line| {
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.syn_type)
                                        .child(*line)
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .children(session.assistant_bullets.iter().map(|bullet| {
                            div()
                                .flex()
                                .items_start()
                                .gap_2()
                                .child(
                                    div()
                                        .mt(px(7.))
                                        .size(px(4.5))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(p.signal),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.5))
                                        .text_color(p.ink_2)
                                        .child(*bullet),
                                )
                        })),
                ),
        );

        // User turn 2 + assistant follow-up
        thread = thread
            .child(
                div().w_full().min_w_0().flex().justify_end().child(
                    div()
                        .min_w_0()
                        .max_w(px(user_bubble_max_w))
                        .overflow_hidden()
                        .rounded(px(12.))
                        .bg(user_bg)
                        .border_1()
                        .border_color(p.line)
                        .px(px(14.))
                        .py(px(10.))
                        .text_size(px(13.))
                        .text_color(p.ink_1)
                        .child(session.user_turn_2),
                ),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(13.))
                    .text_color(p.ink_1)
                    .child(session.assistant_followup),
            );

        // Local mock turns sent from the interactive full-window Motion Lab composer
        for turn in lab
            .shell_turns
            .iter()
            .filter(|t| t.session_idx == active_session)
        {
            let run_id = turn.run_id;
            let turn_age = now.saturating_duration_since(turn.started_at).as_secs_f32();
            let turn_state = lab.transcript.turn_states.get(&run_id);
            let enter_t = turn_state.map_or(1.0, |s| s.enter_track.sample(now, reduced));
            let arr_vis = compute_turn_arrival_visuals(enter_t, lab.shell_mode, reduced);
            let is_removing = turn_state.is_some_and(|s| s.removing);
            let remove_t = turn_state.map_or(0.0, |s| s.remove_track.sample(now, reduced));
            let collapse_h = estimate_turn_collapse_height_px(&turn.prompt, &turn.reply);
            let rem_vis = compute_turn_removal_visuals(
                is_removing,
                remove_t,
                collapse_h,
                lab.shell_mode,
                reduced,
            );
            if !rem_vis.visible {
                continue;
            }
            let hover_t = turn_state.map_or(0.0, |s| s.hover_track.sample(now, reduced));
            let del_hover_t = turn_state.map_or(0.0, |s| s.delete_hover_track.sample(now, reduced));
            let removable = !turn.status.is_active() && !is_removing;
            let delete_opacity = if removable {
                hover_t * (0.78 + 0.22 * del_hover_t)
            } else {
                0.0
            };

            let prompt_lines = div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(turn.prompt.split('\n').map(|line| {
                    let rendered = if line.is_empty() {
                        "\u{00a0}".to_string()
                    } else {
                        line.to_string()
                    };
                    div()
                        .min_w_0()
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .text_color(p.ink_1)
                        .child(rendered)
                }));

            // Stable assistant header row kept identical across Thinking -> Streaming -> Completed/Stopped
            // so handoff into the first streamed words has zero vertical jump.
            let (badge_label, badge_tone) = match turn.status {
                ShellTurnStatus::Thinking => ("Thinking", BadgeTone::Accent),
                ShellTurnStatus::Streaming => ("Streaming", BadgeTone::Accent),
                ShellTurnStatus::Completed => ("Local mock", BadgeTone::Neutral),
                ShellTurnStatus::Stopped => ("Stopped", BadgeTone::Warning),
            };
            let assistant_header = div()
                .h(px(20.))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(18.))
                        .rounded(px(5.))
                        .bg(p.signal_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path(provider_svg_path(turn.provider))
                                .size(px(11.))
                                .text_color(p.signal_soft_fg),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_medium()
                        .text_color(p.ink_2)
                        .child(turn.model_name),
                )
                .child(status_badge(p, badge_label, badge_tone));

            let assistant_body: AnyElement = match turn.status {
                ShellTurnStatus::Thinking => {
                    let think_vis = compute_thinking_visuals(turn_age, lab.shell_mode, reduced);
                    if think_vis.animated {
                        div()
                            .w_full()
                            .min_h(px(20.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .children((0..3).map(|i| {
                                        div()
                                            .size(px(4.))
                                            .rounded_full()
                                            .bg(p.signal)
                                            .opacity(think_vis.dot_opacities[i])
                                            .relative()
                                            .top(px(think_vis.dot_offsets_y[i]))
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(19.5))
                                    .text_color(p.ink_2)
                                    .opacity(think_vis.label_opacity)
                                    .child("Thinking"),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .min_h(px(20.))
                            .flex()
                            .items_center()
                            .text_size(px(12.5))
                            .line_height(px(19.5))
                            .text_color(p.ink_2)
                            .child("Thinking…")
                            .into_any_element()
                    }
                }
                ShellTurnStatus::Streaming => {
                    let stream_elapsed_ms = turn
                        .stream_started_at
                        .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32() * 1000.0);
                    let chunk_elapsed_ms = turn
                        .last_chunk_at
                        .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32() * 1000.0);
                    let stream_vis = compute_streaming_visuals(
                        stream_elapsed_ms,
                        chunk_elapsed_ms,
                        true,
                        lab.shell_mode,
                        reduced,
                    );

                    let visible = turn.visible_reply();
                    let mut prev_len = turn.prev_visible_len.min(visible.len());
                    while prev_len > 0 && !visible.is_char_boundary(prev_len) {
                        prev_len -= 1;
                    }

                    let mut display = String::with_capacity(visible.len() + 6);
                    display.push_str(visible);
                    let mut highlights = Vec::new();
                    // Keep previously streamed text rock-steady in `p.ink_1`; only soften the
                    // freshly appended trailing phrase gently in Fluid mode.
                    if prev_len > 0 && prev_len < visible.len() && stream_vis.latest_chunk_t < 0.999
                    {
                        let chunk_color = lerp_rgba(p.ink_2, p.ink_1, stream_vis.latest_chunk_t);
                        highlights.push((
                            prev_len..visible.len(),
                            HighlightStyle::color(Hsla::from(chunk_color)),
                        ));
                    }
                    if stream_vis.show_cursor {
                        display.push(' ');
                        let cursor_start = display.len();
                        display.push('▎');
                        let mut cursor_color = if stream_vis.cursor_animated {
                            p.signal
                        } else {
                            p.ink_3
                        };
                        cursor_color.a = stream_vis.cursor_opacity;
                        highlights.push((
                            cursor_start..display.len(),
                            HighlightStyle::color(Hsla::from(cursor_color)),
                        ));
                    }

                    div()
                        .w_full()
                        .min_h(px(20.))
                        .text_size(px(13.))
                        .line_height(px(19.5))
                        .text_color(p.ink_1)
                        .opacity(stream_vis.handoff_opacity)
                        .child(StyledText::new(display).with_highlights(highlights))
                        .into_any_element()
                }
                ShellTurnStatus::Completed => div()
                    .w_full()
                    .min_h(px(20.))
                    .text_size(px(13.))
                    .line_height(px(19.5))
                    .text_color(p.ink_1)
                    .child(turn.reply.clone())
                    .into_any_element(),
                ShellTurnStatus::Stopped => {
                    let partial = turn.visible_reply();
                    if partial.is_empty() {
                        div()
                            .w_full()
                            .min_h(px(20.))
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .line_height(px(19.5))
                            .text_color(p.ink_3)
                            .child("Stopped before reply started — next draft preserved.")
                            .into_any_element()
                    } else {
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .w_full()
                                    .min_h(px(20.))
                                    .text_size(px(13.))
                                    .line_height(px(19.5))
                                    .text_color(p.ink_1)
                                    .child(partial.to_string()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_3)
                                    .child("Stopped mid-stream — partial reply & next draft preserved."),
                            )
                            .into_any_element()
                    }
                }
            };

            let turn_tool_summary = format!("Local run · {}", turn.model_name);
            let response_block = div()
                .id(("motion-shell-assistant-turn", run_id as usize))
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(assistant_header)
                .child(self.render_shell_tool_activity_card(
                    p,
                    ToolCardId::LocalTurn(run_id),
                    &turn_tool_summary,
                    None,
                    turn.status.is_active(),
                    transcript_col_w,
                    now,
                    reduced,
                    cx,
                ))
                .child(assistant_body);

            let delete_btn = removable.then(|| {
                div()
                    .id(("motion-shell-turn-delete", run_id as usize))
                    .size(px(22.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .bg(lerp_rgba(p.bg_1, p.diff_del_bg, del_hover_t))
                    .border_1()
                    .border_color(lerp_rgba(p.line, p.diff_del_fg, del_hover_t))
                    .opacity(delete_opacity)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(delete_opacity > 0.05, |d| d.cursor_pointer())
                    .tooltip(|window, cx| Tooltip::new("Remove mock turn").build(window, cx))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        let reduced = this.state.motion_spec().is_reduced();
                        if this.motion_lab.set_turn_delete_hovered(
                            run_id,
                            *over,
                            Instant::now(),
                            reduced,
                        ) {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.motion_lab_remove_turn(run_id, cx);
                        }),
                    )
                    .child(
                        svg()
                            .path("icons/trash.svg")
                            .size(px(11.))
                            .text_color(lerp_rgba(p.ink_3, p.diff_del_fg, del_hover_t)),
                    )
            });

            let group_opacity = (arr_vis.opacity * rem_vis.opacity).clamp(0.0, 1.0);
            let group_offset_y = arr_vis.offset_y_px + rem_vis.offset_y_px;
            // Reserve 22px delete button + 6px gap_1p5 when removable so the bubble never overflows left.
            let mock_bubble_max_w = 560.0_f32
                .min((transcript_col_w - if removable { 28.0 } else { 0.0 }).max(0.0));
            let turn_group = div()
                .id(("motion-shell-turn-group", run_id as usize))
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(14.))
                .when(group_opacity < 0.999, |d| d.opacity(group_opacity))
                .when(group_offset_y.abs() > 0.01, |d| {
                    d.relative().top(px(group_offset_y))
                })
                .when(is_removing, |d| {
                    d.max_h(px(rem_vis.max_h_px)).overflow_hidden()
                })
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    if this
                        .motion_lab
                        .set_turn_hovered(run_id, *over, Instant::now(), reduced)
                    {
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .id(("motion-shell-user-turn", run_id as usize))
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1p5()
                        .children(delete_btn)
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(mock_bubble_max_w))
                                .overflow_hidden()
                                .rounded(px(12.))
                                .bg(user_bg)
                                .border_1()
                                .border_color(p.line)
                                .px(px(14.))
                                .py(px(10.))
                                .child(prompt_lines),
                        ),
                )
                .child(response_block);

            thread = thread.child(turn_group);
        }

        let scroll_area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, _, _| {
                if ev.button == MouseButton::Left {
                    this.motion_lab.shell_pointer_down = true;
                    this.motion_lab.transcript.smooth_scroll.cancel();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.motion_lab_on_transcript_mouse_up(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.motion_lab_on_transcript_mouse_up_out(window, cx)
                }),
            )
            .child(
                div()
                    .id(("motion-shell-transcript-scroll", active_session))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.motion_lab.shell_scroll_handle)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                        this.motion_lab_on_transcript_scroll(ev, window, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .justify_center()
                            .pl(px(transcript_layout.pad_left))
                            .pr(px(transcript_layout.pad_right))
                            .py(px(20.))
                            .child(thread),
                    ),
            )
            .vertical_scrollbar(&self.motion_lab.shell_scroll_handle);

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(scroll_area)
            .children(self.render_shell_scroll_nav_controls(p, now, reduced, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shell_composer(
        &self,
        p: &OledPalette,
        geom: ShellFrameGeometry,
        shell_working: bool,
        now: Instant,
        reduced: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let fluid_micro = lab.shell_mode == ShellMotionMode::Fluid && !reduced;
        let travel = if lab.long { 4.5 } else { 2.5 };

        let draft = self.motion_lab_composer_input.read(cx).value().to_string();
        let has_draft_text = !draft.trim().is_empty();
        let can_send = can_submit_shell_draft(&draft, shell_working);
        let composer_focused = self
            .motion_lab_composer_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);

        let focus_t = if fluid_micro && lab.composer_focus_track.is_animating(now, reduced) {
            lab.composer_focus_track.sample(now, reduced)
        } else if composer_focused {
            1.0
        } else {
            0.0
        };
        let working_t = if fluid_micro && lab.composer_working_track.is_animating(now, reduced) {
            lab.composer_working_track.sample(now, reduced)
        } else if shell_working {
            1.0
        } else {
            0.0
        };
        let ready_t = if fluid_micro && lab.composer_ready_track.is_animating(now, reduced) {
            lab.composer_ready_track.sample(now, reduced)
        } else if has_draft_text {
            1.0
        } else {
            0.0
        };

        let focus_visuals = compute_composer_focus_visuals(p, focus_t);
        let composer_bg = focus_visuals.surface_bg;
        let composer_row_h = lab.sample_composer_input_height(now, reduced);
        let composer_target_h = lab.composer_input_target_height();
        let toolbar_layout =
            compute_composer_toolbar_layout(geom.composer_w, lab.agent_setup.chain.len());

        // Right toolbar local-only demo buttons (mic, paperclip, Build, burgundy Bypass, Engine: Pi).
        let (mic_h, mic_d) = lab.sample_shell_control(ShellControl::ComposerMic, now, reduced);
        let mic_vis = compute_shell_control_visuals(
            if lab.demo_mic_active {
                p.signal_soft
            } else {
                composer_bg
            },
            p.hover,
            mic_h,
            mic_d,
            lab.shell_mode,
            reduced,
        );
        let mic_active = lab.demo_mic_active;
        let mic_btn = Self::attach_shell_control_feedback(
            div()
                .id("motion-shell-composer-mic")
                .flex_shrink_0()
                .size(px(28.))
                .rounded(px(7.))
                .bg(mic_vis.bg_color)
                .opacity(mic_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer(),
            ShellControl::ComposerMic,
            cx,
        )
        .tooltip(move |window, cx| {
            Tooltip::new(if mic_active {
                "Voice listening (local demo only — microphone never enabled)"
            } else {
                "Voice input (local demo only — microphone never enabled)"
            })
            .build(window, cx)
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.motion_lab.toggle_demo_mic();
            cx.notify();
        }))
        .child(
            svg()
                .path("icons/mic.svg")
                .size(px(14.))
                .text_color(if mic_active {
                    p.signal_soft_fg
                } else {
                    lerp_rgba(p.ink_3, p.ink_2, mic_h)
                })
                .with_transformation(
                    Transformation::default()
                        .with_scaling(size(mic_vis.icon_scale, mic_vis.icon_scale))
                        .with_translation(point(px(0.), px(mic_vis.icon_dy_px))),
                ),
        );

        let (attach_h, attach_d) =
            lab.sample_shell_control(ShellControl::ComposerAttach, now, reduced);
        let attach_vis = compute_shell_control_visuals(
            if lab.demo_attach_active {
                p.bg_2
            } else {
                composer_bg
            },
            p.hover,
            attach_h,
            attach_d,
            lab.shell_mode,
            reduced,
        );
        let attach_active = lab.demo_attach_active;
        let attach_btn = Self::attach_shell_control_feedback(
            div()
                .id("motion-shell-composer-attach")
                .flex_shrink_0()
                .size(px(28.))
                .rounded(px(7.))
                .bg(attach_vis.bg_color)
                .opacity(attach_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer(),
            ShellControl::ComposerAttach,
            cx,
        )
        .tooltip(move |window, cx| {
            Tooltip::new(if attach_active {
                "Attachment staged (local demo only)"
            } else {
                "Attach files (local demo only)"
            })
            .build(window, cx)
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.motion_lab.toggle_demo_attach();
            cx.notify();
        }))
        .child(
            svg()
                .path("icons/attach.svg")
                .size(px(14.))
                .text_color(if attach_active {
                    p.signal_soft_fg
                } else {
                    lerp_rgba(p.ink_3, p.ink_2, attach_h)
                })
                .with_transformation(
                    Transformation::default()
                        .with_scaling(size(attach_vis.icon_scale, attach_vis.icon_scale))
                        .with_translation(point(px(0.), px(attach_vis.icon_dy_px))),
                ),
        );

        let (build_h, build_d) =
            lab.sample_shell_control(ShellControl::ComposerBuildMode, now, reduced);
        let plan_mode = lab.demo_plan_mode;
        let build_vis = compute_shell_control_visuals(
            if plan_mode { p.signal_soft } else { composer_bg },
            p.hover,
            build_h,
            build_d,
            lab.shell_mode,
            reduced,
        );
        let build_btn = Self::attach_shell_control_feedback(
            div()
                .id("motion-shell-composer-build")
                .flex_shrink_0()
                .h(px(28.))
                .px(px(9.))
                .rounded(px(7.))
                .bg(build_vis.bg_color)
                .opacity(build_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer(),
            ShellControl::ComposerBuildMode,
            cx,
        )
        .tooltip(move |window, cx| {
            Tooltip::new(if plan_mode {
                "Mode: Plan (local demo only — no real settings changed)"
            } else {
                "Mode: Build (local demo only — no real settings changed)"
            })
            .build(window, cx)
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.motion_lab.toggle_demo_build_mode();
            cx.notify();
        }))
        .child(
            div()
                .text_size(px(12.5))
                .when(plan_mode, |d| d.font_medium())
                .text_color(if plan_mode {
                    p.signal_soft_fg
                } else {
                    lerp_rgba(p.ink_3, p.ink_2, build_h)
                })
                .child(if plan_mode { "Plan" } else { "Build" }),
        );

        let (bypass_h, bypass_d) =
            lab.sample_shell_control(ShellControl::ComposerBypass, now, reduced);
        let bypass_active = lab.demo_bypass_active;
        let (burgundy_bg, burgundy_hover, burgundy_border, burgundy_fg) = if p.is_light {
            (
                rgba(0x9F12391C),
                rgba(0x9F12392B),
                rgba(0x9F123944),
                rgb(0x9F1239),
            )
        } else {
            (
                rgb(0x2B1018),
                rgb(0x3A1621),
                rgba(0x8F234055),
                rgb(0xF57B9A),
            )
        };
        let bypass_vis = compute_shell_control_visuals(
            if bypass_active {
                burgundy_bg
            } else {
                composer_bg
            },
            if bypass_active {
                burgundy_hover
            } else {
                p.hover
            },
            bypass_h,
            bypass_d,
            lab.shell_mode,
            reduced,
        );
        let bypass_btn = Self::attach_shell_control_feedback(
            div()
                .id("motion-shell-composer-bypass")
                .flex_shrink_0()
                .h(px(28.))
                .px(px(10.))
                .rounded(px(7.))
                .bg(bypass_vis.bg_color)
                .when(bypass_active, |d| d.border_1().border_color(burgundy_border))
                .opacity(bypass_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer(),
            ShellControl::ComposerBypass,
            cx,
        )
        .tooltip(move |window, cx| {
            Tooltip::new(if bypass_active {
                "Permissions: Bypass (visual demo only — real permissions never modified)"
            } else {
                "Permissions: Ask (visual demo only — real permissions never modified)"
            })
            .build(window, cx)
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.motion_lab.toggle_demo_bypass();
            cx.notify();
        }))
        .child(
            div()
                .text_size(px(12.5))
                .when(bypass_active, |d| d.font_medium())
                .text_color(if bypass_active {
                    burgundy_fg
                } else {
                    lerp_rgba(p.ink_3, p.ink_2, bypass_h)
                })
                .child(if bypass_active { "Bypass" } else { "Ask" }),
        );

        let (engine_h, engine_d) =
            lab.sample_shell_control(ShellControl::ComposerEngine, now, reduced);
        let engine_native = lab.demo_engine_native;
        let engine_vis = compute_shell_control_visuals(
            composer_bg,
            p.hover,
            engine_h,
            engine_d,
            lab.shell_mode,
            reduced,
        );
        let engine_label = if toolbar_layout.compact_engine_label {
            if engine_native { "CLI" } else { "Pi" }
        } else if engine_native {
            "Engine: Native"
        } else {
            "Engine: Pi"
        };
        let engine_btn = Self::attach_shell_control_feedback(
            div()
                .id("motion-shell-composer-engine")
                .flex_shrink_0()
                .h(px(28.))
                .px(px(9.))
                .rounded(px(7.))
                .bg(engine_vis.bg_color)
                .opacity(engine_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer(),
            ShellControl::ComposerEngine,
            cx,
        )
        .tooltip(move |window, cx| {
            Tooltip::new(if engine_native {
                "Engine: Native (local demo only — no provider or runtime changed)"
            } else {
                "Engine: Pi (local demo only — no provider or runtime changed)"
            })
            .build(window, cx)
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.motion_lab.toggle_demo_engine();
            cx.notify();
        }))
        .child(
            div()
                .text_size(px(12.5))
                .text_color(lerp_rgba(p.ink_3, p.ink_2, engine_h))
                .child(engine_label),
        );

        let action_interactive = can_send || shell_working;
        let (send_h, raw_send_down) = if action_interactive {
            lab.sample_shell_control(ShellControl::ComposerAction, now, reduced)
        } else {
            (0.0, 0.0)
        };
        let send_down = if reduced { 0.0 } else { raw_send_down };
        let action_vis = compute_composer_action_visuals(
            p,
            working_t,
            ready_t,
            send_h,
            send_down,
            shell_working,
            can_send,
            fluid_micro,
            travel,
        );
        let action_path = if action_vis.show_stop_icon {
            "icons/stop.svg"
        } else {
            "icons/arrow-up.svg"
        };
        let action_btn = div()
            .id(("motion-shell-composer-btn", 2usize))
            .flex_shrink_0()
            .size(px(30.))
            .rounded(px(action_vis.corner_radius_px))
            .bg(action_vis.bg_color)
            .border_1()
            .border_color(action_vis.border_color)
            .opacity(action_vis.button_opacity)
            .flex()
            .items_center()
            .justify_center()
            .tooltip(move |window, cx| {
                Tooltip::new(if shell_working {
                    "Stop current demo run"
                } else {
                    "Send message (Enter)"
                })
                .build(window, cx)
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                if this.motion_lab.set_shell_control_hover(
                    ShellControl::ComposerAction,
                    action_interactive && *over,
                    Instant::now(),
                    reduced,
                ) {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    if this.motion_lab.set_shell_control_press(
                        ShellControl::ComposerAction,
                        false,
                        Instant::now(),
                        reduced,
                    ) {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let reduced = this.state.motion_spec().is_reduced();
                    if this.motion_lab.set_shell_control_press(
                        ShellControl::ComposerAction,
                        false,
                        Instant::now(),
                        reduced,
                    ) {
                        cx.notify();
                    }
                }),
            )
            .when(action_vis.interactive, |d| {
                d.cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            let reduced = this.state.motion_spec().is_reduced();
                            if this.motion_lab.set_shell_control_press(
                                ShellControl::ComposerAction,
                                true,
                                Instant::now(),
                                reduced,
                            ) {
                                cx.notify();
                            }
                        }),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.shell_lab_action(window, cx);
                    }))
            })
            .child(
                svg()
                    .path(action_path)
                    .size(px(if action_vis.show_stop_icon { 12. } else { 14.5 }))
                    .text_color(action_vis.icon_color)
                    .with_transformation(
                        Transformation::default()
                            .with_scaling(size(action_vis.icon_scale, action_vis.icon_scale))
                            .with_translation(point(px(0.), px(action_vis.icon_dy_px))),
                    ),
            );

        let mut halo_color = p.signal;
        halo_color.a = focus_visuals.halo_alpha;
        // `gpui-component`'s medium Textarea includes 8 px internal top/bottom `input_py`;
        // subtract it from `SHELL_COMPOSER_INPUT_PAD_Y_PX` (14 px) so the rendered row matches
        // `compute_composer_input_target_height_px` without clipping or post-settle jump.
        let inner_pad_y = (SHELL_COMPOSER_INPUT_PAD_Y_PX - 8.0).max(0.0);

        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .justify_center()
            .px(px(geom.content_pad_x))
            .pt(px(8.))
            .pb(px(14.))
            .child(
                div()
                    .id("motion-shell-composer-card")
                    .w(px(geom.composer_w))
                    .min_h(px(SHELL_COMPOSER_CARD_HEIGHT_PX))
                    .flex_shrink_0()
                    .rounded(px(SHELL_COMPOSER_CARD_RADIUS_PX))
                    .bg(composer_bg)
                    .border_1()
                    .border_color(focus_visuals.border_color)
                    .when(focus_visuals.halo_alpha > 0.002, |d| {
                        d.shadow(vec![BoxShadow {
                            color: halo_color.into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(focus_visuals.halo_blur_px),
                            spread_radius: px(focus_visuals.halo_spread_px),
                            inset: false,
                        }])
                    })
                    .flex()
                    .flex_col()
                    .child(
                        // Outer animated clip container: always height-clamped and bottom-anchored
                        // so only the composer's top edge glides while text stays pinned above the toolbar.
                        div()
                            .id("motion-shell-composer-input-row")
                            .w_full()
                            .h(px(composer_row_h))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .justify_end()
                            .child(
                                // Inner target-height container laid out at its final height
                                // immediately and anchored to the bottom of the clip container.
                                div()
                                    .w_full()
                                    .h(px(composer_target_h))
                                    .flex_shrink_0()
                                    .pl(px(SHELL_COMPOSER_INPUT_PAD_LEFT_PX))
                                    .pr(px(SHELL_COMPOSER_INPUT_PAD_RIGHT_PX))
                                    .py(px(inner_pad_y))
                                    .flex()
                                    .flex_col()
                                    .justify_end()
                                    .child(
                                        div().w_full().flex_shrink_0().child(
                                            Textarea::new(&self.motion_lab_composer_input)
                                                .appearance(false)
                                                .bordered(false),
                                        ),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(focus_visuals.divider_color))
                    .child(
                        div()
                            .id("motion-shell-composer-toolbar")
                            .w_full()
                            .h(px(SHELL_COMPOSER_TOOLBAR_HEIGHT_PX))
                            .px(px(SHELL_COMPOSER_TOOLBAR_PAD_X_PX))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(toolbar_layout.cluster_gap_px))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .child(self.render_shell_model_selector(
                                        p,
                                        geom,
                                        toolbar_layout,
                                        now,
                                        reduced,
                                        cx,
                                    ))
                                    .child(self.render_shell_agent_chain_row(
                                        p,
                                        geom,
                                        toolbar_layout,
                                        shell_working,
                                        now,
                                        reduced,
                                        window,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(toolbar_layout.right_gap_px))
                                    .when(toolbar_layout.show_mic, |d| d.child(mic_btn))
                                    .when(toolbar_layout.show_attach, |d| d.child(attach_btn))
                                    .when(toolbar_layout.show_build_mode, |d| d.child(build_btn))
                                    .child(bypass_btn)
                                    .when(toolbar_layout.show_engine, |d| d.child(engine_btn))
                                    .child(action_btn),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Preserved baseline tests
    #[test]
    fn reversing_keeps_position_and_settles() {
        let mut track = Track::default();
        let start = Instant::now();
        track.set(true, start, 260., 2.2);
        let turn = start + Duration::from_millis(60);
        let before = track.sample(turn, 260., 2.2);
        assert!(before > 0. && before < 1.);
        track.set(false, turn, 260., 2.2);
        assert_eq!(track.sample(turn, 260., 2.2), before);
        assert_eq!(
            track.sample(turn + Duration::from_millis(260), 260., 2.2),
            0.
        );
    }

    #[test]
    fn mock_work_has_a_finite_lifetime() {
        let start = Instant::now();
        let lab = MotionLab {
            sent: Some(start),
            ..Default::default()
        };
        assert!(lab.working(start));
        assert!(!lab.working(start + WORK));
    }

    // Full-window Motion Lab focused tests
    #[test]
    fn defaults_to_fluid_mode_with_only_crisp_and_fluid_and_parses_cli_flag() {
        assert_eq!(
            ShellMotionMode::ALL,
            [ShellMotionMode::Crisp, ShellMotionMode::Fluid]
        );
        let lab = MotionLab::default();
        assert_eq!(lab.shell_mode, ShellMotionMode::Fluid);
        assert!(!lab.full_window);
        assert!(lab.sidebar_open);

        let launched = MotionLab::new(true);
        assert!(launched.full_window);
        assert_eq!(launched.shell_mode, ShellMotionMode::Fluid);

        assert!(!parse_launch_motion_lab_args(["--other", "foo"]));
        assert!(parse_launch_motion_lab_args(["--motion-lab"]));
        assert!(parse_launch_motion_lab_args([
            "--foo",
            "--motion-lab",
            "--bar"
        ]));
    }

    #[test]
    fn fluid_500ms_pane_ease_is_mirrored_both_ways_with_gentler_curve() {
        let t0 = Instant::now();

        let mut open_track = SidebarTrack::settled(false, ShellMotionMode::Fluid);
        assert!(!open_track.target_open());
        open_track.set_open(true, t0, ShellMotionMode::Fluid, false);
        assert!(open_track.target_open());

        let mut close_track = SidebarTrack::settled(true, ShellMotionMode::Fluid);
        assert!(close_track.target_open());
        close_track.set_open(false, t0, ShellMotionMode::Fluid, false);
        assert!(!close_track.target_open());

        assert_eq!(open_track.sample(t0, false), 0.0);
        assert_eq!(close_track.sample(t0, false), 1.0);

        let mut prev_open = 0.0;
        let mut prev_close = 1.0;
        for ms in [50, 100, 125, 200, 250, 300, 375, 400, 450, 499] {
            let now = t0 + Duration::from_millis(ms);
            assert!(open_track.is_animating(now, false));
            assert!(close_track.is_animating(now, false));

            let u_open = open_track.sample(now, false);
            let u_close = close_track.sample(now, false);

            // Strictly monotonic with zero spring overshoot in either direction.
            assert!(
                u_open > prev_open && u_open <= 1.0,
                "expected monotonic open progress at {ms}ms: prev={prev_open}, u={u_open}"
            );
            assert!(
                u_close < prev_close && u_close >= 0.0,
                "expected monotonic close progress at {ms}ms: prev={prev_close}, u={u_close}"
            );
            // Mirrored progress in both directions at every elapsed timestamp.
            assert!(
                (u_open + u_close - 1.0).abs() < 1e-4,
                "open & close must mirror at {ms}ms: open={u_open}, close={u_close}"
            );

            prev_open = u_open;
            prev_close = u_close;
        }

        // Exact cubic-bezier(0.30, 0.18, 0.32, 1.0) checkpoints: gentler initial ramp (~0.357 at
        // 125ms, ~0.775 at 250ms, ~0.956 at 375ms) and mirrored open/close progress.
        let open_q1 = open_track.sample(t0 + Duration::from_millis(125), false);
        let open_mid = open_track.sample(t0 + Duration::from_millis(250), false);
        let open_q3 = open_track.sample(t0 + Duration::from_millis(375), false);
        let close_q1 = close_track.sample(t0 + Duration::from_millis(125), false);
        let close_mid = close_track.sample(t0 + Duration::from_millis(250), false);
        let close_q3 = close_track.sample(t0 + Duration::from_millis(375), false);

        assert!((open_q1 - 0.3567).abs() < 1e-3, "open_q1={open_q1}");
        assert!((open_mid - 0.7749).abs() < 1e-3, "open_mid={open_mid}");
        assert!((open_q3 - 0.9555).abs() < 1e-3, "open_q3={open_q3}");
        assert!((close_mid - 0.2251).abs() < 1e-3, "close_mid={close_mid}");
        assert!((open_q1 + close_q1 - 1.0).abs() < 1e-4);
        assert!((open_mid + close_mid - 1.0).abs() < 1e-4);
        assert!((open_q3 + close_q3 - 1.0).abs() < 1e-4);
        assert!(open_mid - open_q1 > open_q3 - open_mid);
        assert!(open_q3 - open_mid > 1.0 - open_q3);

        // Other Fluid micro tracks (ScalarTrack) keep the unchanged expo-out curve.
        let mut micro = ScalarTrack::settled(0.0);
        micro.set(1.0, t0, 500.0, false);
        assert!(
            (micro.sample(t0 + Duration::from_millis(250), false) - 0.9718).abs() < 1e-3
        );

        let done = t0 + Duration::from_millis(500);
        assert!(!open_track.is_animating(done, false));
        assert!(!close_track.is_animating(done, false));
        assert_eq!(open_track.sample(done, false), 1.0);
        assert_eq!(close_track.sample(done, false), 0.0);

        // Display-frame requests stay active throughout the 500ms slide and stop once settled.
        let mut lab = MotionLab::new(true);
        assert!(!lab.should_request_display_frame(t0, false));
        lab.toggle_sidebar(t0, false); // closing
        assert!(lab.should_request_display_frame(t0, false));
        assert!(lab.should_request_display_frame(t0 + Duration::from_millis(250), false));
        assert!(lab.should_request_display_frame(t0 + Duration::from_millis(499), false));
        assert!(!lab.should_request_display_frame(done, false));
    }

    #[test]
    fn fluid_click_reversals_preserve_position_and_settle_cleanly() {
        let mut track = SidebarTrack::settled(false, ShellMotionMode::Fluid);
        let t0 = Instant::now();
        track.set_open(true, t0, ShellMotionMode::Fluid, false);

        // First mid-flight reversal at 150ms (closing before open finishes)
        let t1 = t0 + Duration::from_millis(150);
        let pos1 = track.sample(t1, false);
        assert!(pos1 > 0.1 && pos1 < 0.9);
        track.set_open(false, t1, ShellMotionMode::Fluid, false);
        assert!(
            (track.sample(t1, false) - pos1).abs() < 1e-6,
            "reversal must not jump"
        );

        // Second rapid reversal 80ms later (re-opening mid-close)
        let t2 = t1 + Duration::from_millis(80);
        let pos2 = track.sample(t2, false);
        assert!(pos2 < pos1 && pos2 > 0.0);
        track.set_open(true, t2, ShellMotionMode::Fluid, false);
        assert!(
            (track.sample(t2, false) - pos2).abs() < 1e-6,
            "second reversal must not jump"
        );

        let settled = t2 + Duration::from_millis(550);
        assert!(!track.is_animating(settled, false));
        assert_eq!(track.sample(settled, false), 1.0);
    }

    #[test]
    fn reduced_motion_snaps_immediately_with_zero_animation_frames() {
        let mut lab = MotionLab::default();
        let t0 = Instant::now();
        lab.toggle_sidebar(t0, true);
        assert!(!lab.sidebar_open);
        assert!(!lab.sidebar_track.is_animating(t0, true));
        assert!(!lab.should_request_display_frame(t0, true));
        assert_eq!(lab.sidebar_track.sample(t0, true), 0.0);

        let closed = compute_shell_geometry(1160.0, ShellMotionMode::Fluid, 0.0, true);
        assert_eq!(closed.sidebar_clip_w, 0.0);
        assert_eq!(closed.sidebar_offset_px, 0.0);
        assert_eq!(closed.sidebar_content_shift_x, 0.0);

        lab.toggle_sidebar(t0, true);
        assert!(lab.sidebar_open);
        assert!(!lab.sidebar_track.is_animating(t0, true));
        assert!(!lab.should_request_display_frame(t0, true));
        assert_eq!(lab.sidebar_track.sample(t0, true), 1.0);

        let open = compute_shell_geometry(1160.0, ShellMotionMode::Fluid, 1.0, true);
        assert_eq!(open.sidebar_clip_w, DESKTOP_RAIL_WIDTH_PX);
        assert_eq!(open.sidebar_content_shift_x, 0.0);
    }

    #[test]
    fn shared_continuous_offset_and_smooth_column_resize_across_both_directions() {
        let t0 = Instant::now();
        let mut open_track = SidebarTrack::settled(false, ShellMotionMode::Fluid);
        open_track.set_open(true, t0, ShellMotionMode::Fluid, false);
        let mut close_track = SidebarTrack::settled(true, ShellMotionMode::Fluid);
        close_track.set_open(false, t0, ShellMotionMode::Fluid, false);

        let mid_open_u = open_track.sample(t0 + Duration::from_millis(250), false);
        let mid_close_u = close_track.sample(t0 + Duration::from_millis(250), false);

        for (viewport_w, closed_col_w, open_col_w) in [(1160.0, 720.0, 720.0), (900.0, 720.0, 596.0)] {
            let closed = compute_shell_geometry(viewport_w, ShellMotionMode::Fluid, 0.0, false);
            let mid_open =
                compute_shell_geometry(viewport_w, ShellMotionMode::Fluid, mid_open_u, false);
            let mid_close =
                compute_shell_geometry(viewport_w, ShellMotionMode::Fluid, mid_close_u, false);
            let open = compute_shell_geometry(viewport_w, ShellMotionMode::Fluid, 1.0, false);

            assert_eq!(closed.chat_column_w, closed_col_w);
            assert_eq!(open.chat_column_w, open_col_w);

            for g in [closed, mid_open, mid_close, open] {
                assert_eq!(g.anchored_toggle_x, ANCHORED_TOGGLE_X_PX);
                assert_eq!(g.rail_content_w, DESKTOP_RAIL_WIDTH_PX);
                assert!(g.chat_column_w + 2.0 * g.content_pad_x <= g.remaining_panel_w + 1e-4);
                assert!(g.composer_w + 2.0 * g.content_pad_x <= g.remaining_panel_w + 1e-4);
                // One shared continuous offset drives clip width, docked width, and rail content shift.
                assert_eq!(g.sidebar_clip_w, g.sidebar_offset_px);
                assert_eq!(g.sidebar_docked_w, g.sidebar_offset_px);
                assert!(
                    (g.sidebar_content_shift_x + g.rail_content_w - g.sidebar_offset_px).abs()
                        < 1e-4
                );
            }

            // At 250ms, cubic-bezier(0.30, 0.18, 0.32, 1.0) is ~77.5% through travel and
            // open/close geometry remains exactly mirrored across the full 256px rail travel.
            assert!(
                mid_open.sidebar_offset_px > DESKTOP_RAIL_WIDTH_PX * 0.75
                    && mid_open.sidebar_offset_px < DESKTOP_RAIL_WIDTH_PX * 0.80
            );
            assert!(
                mid_close.sidebar_offset_px > DESKTOP_RAIL_WIDTH_PX * 0.20
                    && mid_close.sidebar_offset_px < DESKTOP_RAIL_WIDTH_PX * 0.25
            );
            assert!(
                (mid_open.sidebar_offset_px + mid_close.sidebar_offset_px - DESKTOP_RAIL_WIDTH_PX)
                    .abs()
                    < 1e-3
            );
            assert!(
                (mid_open.sidebar_content_shift_x
                    + mid_close.sidebar_content_shift_x
                    + DESKTOP_RAIL_WIDTH_PX)
                    .abs()
                    < 1e-3
            );

            // Chat & bottom composer glide centered in remaining width.
            assert!((closed.chat_center_x - viewport_w * 0.5).abs() < 1e-4);
            assert!((open.chat_center_x - (256.0 + (viewport_w - 256.0) * 0.5)).abs() < 1e-4);
            let linear_mid_center = (closed.chat_center_x + open.chat_center_x) * 0.5;
            assert!(
                mid_open.chat_center_x > linear_mid_center
                    && mid_open.chat_center_x < open.chat_center_x
            );
            assert!(
                mid_close.chat_center_x < linear_mid_center
                    && mid_close.chat_center_x > closed.chat_center_x
            );
            assert!(
                ((mid_open.chat_center_x + mid_close.chat_center_x) * 0.5 - linear_mid_center)
                    .abs()
                    < 1e-3
            );
        }

        // Sweep across the full interval [0, 1] at vw=900 (crossing the 720px cap + nav clearance
        // zone 796..824): monotonic, proportional per-step shifts, no 28px jump, nav buttons clear.
        let mut prev_g = compute_shell_geometry(900.0, ShellMotionMode::Fluid, 0.0, false);
        let mut prev_t =
            compute_transcript_column_layout(prev_g.remaining_panel_w, prev_g.content_pad_x);
        assert!((prev_t.left_edge_x - prev_t.right_gap_px).abs() < 1e-3);
        for step in 1..=50 {
            let u = step as f32 / 50.0;
            let g = compute_shell_geometry(900.0, ShellMotionMode::Fluid, u, false);
            let t = compute_transcript_column_layout(g.remaining_panel_w, g.content_pad_x);
            let d_rem = (prev_g.remaining_panel_w - g.remaining_panel_w).abs();
            assert!(g.chat_column_w <= prev_g.chat_column_w + 1e-4);
            assert!(g.composer_w <= prev_g.composer_w + 1e-4);
            assert!((prev_g.chat_column_w - g.chat_column_w).abs() <= d_rem + 1e-3);
            assert!((prev_g.composer_w - g.composer_w).abs() <= d_rem + 1e-3);
            assert!(t.transcript_col_w <= prev_t.transcript_col_w + 1e-4);
            assert!((prev_t.transcript_col_w - t.transcript_col_w).abs() <= d_rem + 1e-3);
            assert!((prev_t.left_edge_x - t.left_edge_x).abs() <= d_rem + 1e-3);
            assert!(t.right_gap_px >= TRANSCRIPT_NAV_CLEARANCE_PX - 1e-3);
            prev_g = g;
            prev_t = t;
        }
    }

    #[test]
    fn crisp_mode_uses_200ms_ease_drawer_and_static_flat_split() {
        let mut track = SidebarTrack::settled(false, ShellMotionMode::Crisp);
        let t0 = Instant::now();
        track.set_open(true, t0, ShellMotionMode::Crisp, false);
        assert!(track.is_animating(t0 + Duration::from_millis(100), false));
        assert!(!track.is_animating(t0 + Duration::from_millis(200), false));
        assert_eq!(track.sample(t0 + Duration::from_millis(200), false), 1.0);

        let open = compute_shell_geometry(1160.0, ShellMotionMode::Crisp, 1.0, false);
        assert_eq!(open.sidebar_docked_w, DESKTOP_RAIL_WIDTH_PX);
        assert_eq!(open.remaining_panel_w, 1160.0 - DESKTOP_RAIL_WIDTH_PX);
        assert_eq!(open.chat_column_w, CHAT_CONTENT_MAX_WIDTH_PX);
    }

    #[test]
    fn narrow_viewports_switch_to_overlay_without_crushing_transcript_or_header() {
        let closed = compute_shell_geometry(560.0, ShellMotionMode::Fluid, 0.0, false);
        let mid = compute_shell_geometry(560.0, ShellMotionMode::Fluid, 0.5, false);
        let open = compute_shell_geometry(560.0, ShellMotionMode::Fluid, 1.0, false);

        for g in [closed, mid, open] {
            assert!(g.is_narrow);
            assert!(g.compact_header);
            assert_eq!(g.sidebar_docked_w, 0.0);
            assert_eq!(g.remaining_panel_w, 560.0);
            assert_eq!(g.chat_column_w, closed.chat_column_w);
            assert_eq!(g.chat_center_x, 280.0);
            assert_eq!(g.sidebar_clip_w, g.sidebar_offset_px);
            assert!(
                (g.sidebar_content_shift_x + g.rail_content_w - g.sidebar_offset_px).abs() < 1e-4
            );
        }
        assert!(open.sidebar_clip_w >= 212.0 && open.sidebar_clip_w <= 260.0);
        assert!((mid.sidebar_clip_w - open.sidebar_clip_w * 0.5).abs() < 1e-4);
        assert!(mid.overlay_backdrop_opacity > 0.2 && mid.overlay_backdrop_opacity < 0.3);
        assert!(open.overlay_backdrop_opacity > 0.4);
    }

    #[test]
    fn midflight_mode_switch_between_crisp_and_fluid_stays_continuous() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        assert_eq!(lab.shell_mode, ShellMotionMode::Fluid);
        lab.toggle_sidebar(t0, false); // closing in Fluid (500ms)
        assert!(!lab.sidebar_open);

        let t1 = t0 + Duration::from_millis(120);
        let before = lab.sidebar_track.sample(t1, false);
        assert!(before > 0.0 && before < 1.0);

        // Switching to Crisp mid-flight keeps exact position and settles cleanly to closed.
        lab.set_shell_mode(ShellMotionMode::Crisp, t1, false);
        let after = lab.sidebar_track.sample(t1, false);
        assert!((after - before).abs() < 1e-6);

        let settled = t1 + Duration::from_millis(250);
        assert!(!lab.sidebar_track.is_animating(settled, false));
        assert_eq!(lab.sidebar_track.sample(settled, false), 0.0);

        // Switching back to Fluid mid-open also preserves position continuity.
        let t2 = settled + Duration::from_millis(10);
        lab.toggle_sidebar(t2, false); // opening in Crisp
        let t3 = t2 + Duration::from_millis(60);
        let before_open = lab.sidebar_track.sample(t3, false);
        assert!(before_open > 0.0 && before_open < 1.0);
        lab.set_shell_mode(ShellMotionMode::Fluid, t3, false);
        assert!((lab.sidebar_track.sample(t3, false) - before_open).abs() < 1e-6);

        let open_settled = t3 + Duration::from_millis(550);
        assert!(!lab.sidebar_track.is_animating(open_settled, false));
        assert_eq!(lab.sidebar_track.sample(open_settled, false), 1.0);
    }

    #[test]
    fn empty_and_whitespace_drafts_cannot_submit_and_enter_vs_shift_enter_policy() {
        assert!(!can_submit_shell_draft("", false));
        assert!(!can_submit_shell_draft("   ", false));
        assert!(!can_submit_shell_draft("\n\t  \n", false));
        assert!(can_submit_shell_draft("Hello Mu", false));
        assert!(can_submit_shell_draft("Line 1\nLine 2", false));
        assert!(!can_submit_shell_draft("Next draft while busy", true));

        assert!(should_submit_shell_enter(false));
        assert!(!should_submit_shell_enter(true));

        assert!(SHELL_COMPOSER_MIN_ROWS >= 1);
        assert!(SHELL_COMPOSER_MAX_ROWS > SHELL_COMPOSER_MIN_ROWS);
        assert!(SHELL_COMPOSER_MAX_ROWS <= 8);
        assert!(!SHELL_COMPOSER_PLACEHOLDER.trim().is_empty());

        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        assert_eq!(lab.start_shell_send("", t0, false), None);
        assert_eq!(lab.start_shell_send("   \n\t ", t0, false), None);
        assert!(lab.shell_turns.is_empty());
        assert!(!lab.is_shell_working());
        assert!(!lab.should_request_display_frame(t0, false));
    }

    #[test]
    fn local_mock_send_displays_actual_text_completes_cleanly_and_preserves_next_draft() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        let run_id = lab
            .start_shell_send("  Check focus ring\nwith multiline text  ", t0, false)
            .expect("non-empty multiline draft should send");
        assert!(lab.is_shell_working());
        assert!(lab.is_shell_working_at(t0));
        assert!(lab.pending_shell_scroll_bottom);
        assert!(lab.shell_auto_follow);
        assert_eq!(lab.shell_turns.len(), 1);
        assert_eq!(
            lab.shell_turns[0].prompt,
            "Check focus ring\nwith multiline text"
        );
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Thinking);
        assert_eq!(lab.shell_turns[0].visible_reply(), "");
        assert!(lab.shell_turns[0].reply.contains("Check focus ring"));
        assert!(lab.shell_turns[0].reply.contains("2 lines"));
        assert!(lab.shell_turns[0].reply.contains("No provider request"));

        // While working, user types their next draft; concurrent submit is rejected.
        let t_next = t0 + Duration::from_millis(400);
        lab.set_composer_has_text(true, t_next, false);
        assert_eq!(lab.start_shell_send("Next draft queued", t_next, false), None);
        assert_eq!(lab.shell_turns.len(), 1);

        // Step through staged thinking -> progressive streaming -> clean completion.
        let mut clock = t0 + SHELL_THINKING_DURATION;
        let mut steps = 0usize;
        let mut prev_len = 0usize;
        loop {
            match lab.advance_shell_run(run_id, clock, false) {
                ShellRunTick::Advanced { next_delay_ms } => {
                    steps += 1;
                    assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Streaming);
                    assert!(lab.is_shell_working());
                    assert!(lab.is_shell_working_at(clock));
                    let vis_len = lab.shell_turns[0].visible_reply().len();
                    assert!(vis_len > prev_len, "each tick must reveal additional text");
                    assert!(lab.shell_turns[0].reply.starts_with(lab.shell_turns[0].visible_reply()));
                    prev_len = vis_len;
                    clock += Duration::from_millis(next_delay_ms);
                }
                ShellRunTick::Completed => break,
                ShellRunTick::Ignored => panic!("active run tick should not be ignored"),
            }
        }
        assert!(steps >= 10, "expected readable progressive phrase chunks, got {steps}");
        assert!(!lab.is_shell_working());
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Completed);
        assert_eq!(lab.shell_turns[0].visible_reply(), lab.shell_turns[0].reply);
        assert_eq!(
            lab.composer_ready_track
                .sample(clock + Duration::from_millis(300), false),
            1.0
        );
        // Stale duplicate ticks and completion are ignored cleanly.
        assert_eq!(
            lab.advance_shell_run(run_id, clock + Duration::from_millis(50), false),
            ShellRunTick::Ignored
        );
        assert!(!lab.complete_shell_run(run_id, clock + Duration::from_millis(50), false));
        // Once settled, no display frames are requested (no idle loop).
        assert!(!lab.should_request_display_frame(clock + Duration::from_millis(400), false));

        // Now the preserved next draft can be sent as a second turn.
        let run2 = lab
            .start_shell_send("Next draft queued", clock + Duration::from_millis(450), false)
            .expect("preserved next draft should send after completion");
        assert_ne!(run2, run_id);
        assert_eq!(lab.shell_turns.len(), 2);
        assert_eq!(lab.shell_turns[1].prompt, "Next draft queued");
    }

    #[test]
    fn stopping_local_mock_run_keeps_sent_text_ignores_stale_timer_and_preserves_next_draft() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        let run_id = lab
            .start_shell_send("Inspect Fluid send-to-stop", t0, false)
            .expect("should start local mock run");
        assert!(lab.is_shell_working());
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Thinking);

        // User starts drafting the next message while local run is thinking.
        let t_typing = t0 + Duration::from_millis(300);
        lab.set_composer_has_text(true, t_typing, false);

        // Stopping during Thinking keeps sent user turn visible as Stopped with empty partial reply.
        let t_stop = t0 + Duration::from_millis(600);
        assert!(lab.stop_shell_run(t_stop, false));
        assert!(!lab.is_shell_working());
        assert_eq!(lab.shell_turns.len(), 1);
        assert_eq!(lab.shell_turns[0].prompt, "Inspect Fluid send-to-stop");
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Stopped);
        assert_eq!(lab.shell_turns[0].visible_reply(), "");
        assert_eq!(
            lab.composer_ready_track
                .sample(t_stop + Duration::from_millis(300), false),
            1.0
        );

        // Stopping again is a clean no-op, and stale timer ticks/completion cannot overwrite Stopped.
        assert!(!lab.stop_shell_run(t_stop + Duration::from_millis(10), false));
        assert_eq!(
            lab.advance_shell_run(run_id, t0 + SHELL_THINKING_DURATION, false),
            ShellRunTick::Ignored
        );
        assert!(!lab.complete_shell_run(run_id, t0 + WORK, false));
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Stopped);
        assert_eq!(lab.shell_turns[0].visible_reply(), "");

        // Once the Stop->Send transition settles, no display frames are requested (no idle loop).
        let t_idle = t_stop + Duration::from_millis(400);
        assert!(!lab.should_request_display_frame(t_idle, false));
    }

    #[test]
    fn stopping_mid_stream_preserves_partial_text_next_draft_and_rejects_stale_timers() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        let run1 = lab
            .start_shell_send("Stream partial stop check — café", t0, false)
            .expect("should start local run");
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Thinking);

        // Handoff into streaming and reveal 5 phrase chunks.
        let mut clock = t0 + SHELL_THINKING_DURATION;
        for _ in 0..5 {
            match lab.advance_shell_run(run1, clock, false) {
                ShellRunTick::Advanced { next_delay_ms } => {
                    clock += Duration::from_millis(next_delay_ms);
                }
                other => panic!("expected streaming advance, got {other:?}"),
            }
        }
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Streaming);
        let partial_before_stop = lab.shell_turns[0].visible_reply().to_string();
        assert!(!partial_before_stop.is_empty());
        assert!(partial_before_stop.len() < lab.shell_turns[0].reply.len());

        // User types a next draft while streaming, then presses Stop.
        lab.set_composer_has_text(true, clock, false);
        assert!(lab.stop_shell_run(clock, false));
        assert!(!lab.is_shell_working());
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Stopped);
        assert_eq!(lab.shell_turns[0].visible_reply(), partial_before_stop);
        assert_eq!(
            lab.composer_ready_track
                .sample(clock + Duration::from_millis(300), false),
            1.0
        );

        // Stale timer ticks for run1 cannot mutate partial text or status.
        assert_eq!(
            lab.advance_shell_run(run1, clock + Duration::from_millis(150), false),
            ShellRunTick::Ignored
        );
        assert!(!lab.complete_shell_run(run1, clock + Duration::from_millis(300), false));
        assert_eq!(lab.shell_turns[0].status, ShellTurnStatus::Stopped);
        assert_eq!(lab.shell_turns[0].visible_reply(), partial_before_stop);

        // No idle frames once Stop->Send settles.
        assert!(!lab.should_request_display_frame(clock + Duration::from_millis(400), false));

        // Next draft submits cleanly as a fresh run_id while stale run1 ticks stay rejected.
        let run2 = lab
            .start_shell_send("Follow-up after partial stop", clock + Duration::from_millis(450), false)
            .expect("next draft should send after stop");
        assert_ne!(run2, run1);
        assert_eq!(
            lab.advance_shell_run(run1, clock + Duration::from_millis(500), false),
            ShellRunTick::Ignored
        );
        assert_eq!(lab.shell_turns[1].status, ShellTurnStatus::Thinking);
    }

    #[test]
    fn staged_timing_stays_in_target_band_and_chunk_boundaries_respect_utf8() {
        assert_eq!(SHELL_THINKING_DURATION, Duration::from_millis(1300));
        for prompt in ["Hi", "Review unicode: café — naïve 🚀", "Line 1\nLine 2\nLine 3"] {
            let reply = build_local_mock_reply(prompt, "Claude Sonnet 4.6", ShellMotionMode::Fluid);
            let ends = split_stream_chunk_ends(&reply);
            let delays = build_stream_chunk_delays_ms(&reply, &ends);
            assert!(ends.len() >= 10, "expected phrase chunks for {prompt:?}");
            assert_eq!(ends.len(), delays.len());
            assert_eq!(ends.last().copied(), Some(reply.len()));
            let mut prev = 0;
            for &end in &ends {
                assert!(end > prev && end <= reply.len());
                assert!(reply.is_char_boundary(end));
                prev = end;
            }
            let total_stream_ms: u64 = delays.iter().sum();
            assert!(
                (2900..=4100).contains(&total_stream_ms),
                "expected ~3-4s streaming duration for {prompt:?}, got {total_stream_ms}ms"
            );
        }
    }

    #[test]
    fn fluid_vs_crisp_and_reduced_motion_thinking_streaming_visuals_and_idle_frames() {
        let t0 = Instant::now();

        // Fluid thinking animates rhythmically within subtle bounds.
        let think_a = compute_thinking_visuals(0.15, ShellMotionMode::Fluid, false);
        let think_b = compute_thinking_visuals(0.55, ShellMotionMode::Fluid, false);
        assert!(think_a.animated);
        assert_ne!(think_a.dot_opacities, think_b.dot_opacities);
        for i in 0..3 {
            assert!(think_a.dot_opacities[i] >= 0.35 && think_a.dot_opacities[i] <= 1.0);
            assert!(think_a.dot_offsets_y[i].abs() <= 1.5);
        }

        // Fluid streaming: smooth one-time handoff (never reanimates whole text on later chunks),
        // gentle latest-chunk settle, subtle breathing live cursor, cursor hidden on settle.
        let handoff_start = compute_streaming_visuals(0.0, 0.0, true, ShellMotionMode::Fluid, false);
        let handoff_mid = compute_streaming_visuals(80.0, 80.0, true, ShellMotionMode::Fluid, false);
        let later_chunk = compute_streaming_visuals(950.0, 20.0, true, ShellMotionMode::Fluid, false);
        let settled = compute_streaming_visuals(3500.0, 200.0, false, ShellMotionMode::Fluid, false);
        assert!(handoff_start.handoff_opacity < handoff_mid.handoff_opacity);
        assert_eq!(later_chunk.handoff_opacity, 1.0);
        assert!(later_chunk.latest_chunk_t > 0.0 && later_chunk.latest_chunk_t < 1.0);
        assert!(later_chunk.show_cursor && later_chunk.cursor_animated);
        assert!(later_chunk.cursor_opacity >= 0.25 && later_chunk.cursor_opacity <= 0.95);
        assert!(!settled.show_cursor && !settled.cursor_animated);
        assert_eq!(settled.handoff_opacity, 1.0);

        // Crisp is a simple non-animated reference with zero display frames during thinking/streaming.
        let crisp_think = compute_thinking_visuals(0.4, ShellMotionMode::Crisp, false);
        assert!(!crisp_think.animated);
        assert_eq!(crisp_think.dot_offsets_y, [0.0; 3]);
        let crisp_stream = compute_streaming_visuals(40.0, 20.0, true, ShellMotionMode::Crisp, false);
        assert_eq!(crisp_stream.handoff_opacity, 1.0);
        assert_eq!(crisp_stream.latest_chunk_t, 1.0);
        assert!(crisp_stream.show_cursor && !crisp_stream.cursor_animated);

        let mut crisp_lab = MotionLab::new(true);
        crisp_lab.set_shell_mode(ShellMotionMode::Crisp, t0, false);
        let crisp_run = crisp_lab.start_shell_send("Crisp reference", t0, false).unwrap();
        assert!(!crisp_lab.should_request_display_frame(t0, false));
        let _ = crisp_lab.advance_shell_run(crisp_run, t0 + SHELL_THINKING_DURATION, false);
        assert!(!crisp_lab.should_request_display_frame(t0 + SHELL_THINKING_DURATION, false));

        // Reduced motion is completely nonanimated with zero display frames in every phase.
        let red_think = compute_thinking_visuals(0.4, ShellMotionMode::Fluid, true);
        let red_stream = compute_streaming_visuals(40.0, 20.0, true, ShellMotionMode::Fluid, true);
        assert!(!red_think.animated);
        assert!(!red_stream.cursor_animated);
        assert_eq!(red_stream.handoff_opacity, 1.0);

        let mut reduced_lab = MotionLab::new(true);
        let red_run = reduced_lab.start_shell_send("Reduced run", t0, true).unwrap();
        assert!(!reduced_lab.should_request_display_frame(t0, true));
        let _ = reduced_lab.advance_shell_run(red_run, t0 + SHELL_THINKING_DURATION, true);
        assert!(!reduced_lab.should_request_display_frame(t0 + SHELL_THINKING_DURATION, true));
        assert!(reduced_lab.complete_shell_run(red_run, t0 + Duration::from_secs(4), true));
        assert!(!reduced_lab.should_request_display_frame(t0 + Duration::from_secs(4), true));
    }

    #[test]
    fn shell_scroll_follows_on_send_and_at_bottom_without_yanking_manual_scroll() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Even if the user had scrolled up before sending, sending scrolls to latest & enables follow.
        lab.shell_auto_follow = false;
        lab.pending_shell_scroll_bottom = false;
        let run_id = lab
            .start_shell_send("Ensure new turn is visible", t0, false)
            .expect("should start run");
        assert!(lab.shell_auto_follow);
        assert!(lab.pending_shell_scroll_bottom);

        // Simulate render consuming the initial send scroll.
        lab.pending_shell_scroll_bottom = false;

        // Streaming tick while near bottom keeps auto-follow active and queues follow scroll.
        let t1 = t0 + SHELL_THINKING_DURATION;
        let tick1 = lab.advance_shell_run_with_scroll(run_id, t1, false, -490.0, 500.0);
        assert!(matches!(tick1, ShellRunTick::Advanced { .. }));
        assert!(lab.shell_auto_follow);
        assert!(lab.pending_shell_scroll_bottom);
        lab.pending_shell_scroll_bottom = false;

        // Manual upward wheel scroll immediately detaches follow and clears any queued snap.
        lab.pending_shell_scroll_bottom = true;
        lab.on_shell_user_scroll(-480.0, 500.0, 16.0);
        assert!(!lab.shell_auto_follow);
        assert!(!lab.pending_shell_scroll_bottom);

        // Subsequent streaming ticks while scrolled away must NOT yank manual scroll.
        let t2 = t1 + Duration::from_millis(160);
        let tick2 = lab.advance_shell_run_with_scroll(run_id, t2, false, -200.0, 560.0);
        assert!(matches!(tick2, ShellRunTick::Advanced { .. }));
        assert!(!lab.shell_auto_follow);
        assert!(!lab.pending_shell_scroll_bottom);

        // Scrolling manually back near bottom re-engages follow.
        lab.on_shell_user_scroll(-545.0, 560.0, -32.0);
        assert!(lab.shell_auto_follow);

        // Holding pointer down (scrollbar drag) suspends follow without yanking.
        lab.shell_pointer_down = true;
        let t3 = t2 + Duration::from_millis(160);
        let tick3 = lab.advance_shell_run_with_scroll(run_id, t3, false, -545.0, 560.0);
        assert!(matches!(tick3, ShellRunTick::Advanced { .. }));
        assert!(!lab.pending_shell_scroll_bottom);

        // Releasing pointer far from bottom disables follow; releasing near bottom keeps it.
        lab.on_shell_pointer_release(-180.0, 560.0);
        assert!(!lab.shell_pointer_down);
        assert!(!lab.shell_auto_follow);
        lab.on_shell_pointer_release(-548.0, 560.0);
        assert!(lab.shell_auto_follow);

        // Next tick near bottom resumes following.
        let t4 = t3 + Duration::from_millis(160);
        let tick4 = lab.advance_shell_run_with_scroll(run_id, t4, false, -550.0, 560.0);
        assert!(matches!(tick4, ShellRunTick::Advanced { .. }));
        assert!(lab.pending_shell_scroll_bottom);
    }

    #[test]
    fn fluid_focus_and_send_to_stop_tracks_animate_smoothly_and_avoid_idle_render_loops() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Idle start requests zero frames and keeps Send disabled.
        assert!(!lab.should_request_display_frame(t0, false));
        let disabled_vis = compute_composer_action_visuals(&p, 0.0, 0.0, 0.0, 0.0, false, false, true, 2.5);
        assert!(!disabled_vis.interactive);
        assert!(!disabled_vis.show_stop_icon);
        assert_eq!(disabled_vis.corner_radius_px, 15.0);
        assert!(disabled_vis.button_opacity < 0.7);

        // Fluid focus animates smoothly, supports mid-flight reversal, and settles with zero idle frames.
        lab.set_composer_focused(true, t0, false);
        assert!(lab.should_request_display_frame(t0 + Duration::from_millis(60), false));
        let mid_focus = lab.composer_focus_track.sample(t0 + Duration::from_millis(60), false);
        assert!(mid_focus > 0.0 && mid_focus < 1.0);
        let rest_focus_vis = compute_composer_focus_visuals(&p, 0.0);
        let focus_vis = compute_composer_focus_visuals(&p, mid_focus);
        let full_focus_vis = compute_composer_focus_visuals(&p, 1.0);
        assert_eq!(rest_focus_vis.surface_bg, p.bg_1);
        assert_eq!(rest_focus_vis.halo_alpha, 0.0);
        assert_ne!(focus_vis.surface_bg, rest_focus_vis.surface_bg);
        assert_ne!(full_focus_vis.surface_bg, rest_focus_vis.surface_bg);
        assert!(focus_vis.halo_alpha > 0.0 && focus_vis.halo_blur_px > 0.0);
        assert!(focus_vis.halo_alpha < full_focus_vis.halo_alpha);

        let t_settled = t0 + Duration::from_millis(300);
        assert_eq!(lab.composer_focus_track.sample(t_settled, false), 1.0);
        assert!(!lab.should_request_display_frame(t_settled, false));

        // Fluid send-to-stop morphs corner radius 15 -> 9 and swaps icon cleanly.
        let t_send = t_settled + Duration::from_millis(20);
        let _ = lab.start_shell_send("Test Fluid morph", t_send, false).unwrap();
        let w_mid = lab.composer_working_track.sample(t_send + Duration::from_millis(40), false);
        assert!(w_mid > 0.0 && w_mid < 1.0);
        let stop_vis = compute_composer_action_visuals(&p, 1.0, 0.0, 0.0, 0.0, true, false, true, 2.5);
        assert!(stop_vis.interactive);
        assert!(stop_vis.show_stop_icon);
        assert_eq!(stop_vis.corner_radius_px, 9.0);
        assert_eq!(stop_vis.icon_scale, 1.0);

        // Reduced motion snaps focus and send-to-stop immediately with zero animation frames.
        let mut reduced_lab = MotionLab::new(true);
        reduced_lab.set_composer_focused(true, t0, true);
        assert_eq!(reduced_lab.composer_focus_track.sample(t0, true), 1.0);
        assert!(!reduced_lab.should_request_display_frame(t0, true));
        let _ = reduced_lab.start_shell_send("Reduced test", t0, true).unwrap();
        assert_eq!(reduced_lab.composer_working_track.sample(t0, true), 1.0);
        assert!(!reduced_lab.should_request_display_frame(t0, true));

        // Crisp mode snaps composer micro-tracks immediately without idle frames.
        let mut crisp_lab = MotionLab::new(true);
        crisp_lab.set_shell_mode(ShellMotionMode::Crisp, t0, false);
        crisp_lab.set_composer_focused(true, t0, false);
        assert_eq!(crisp_lab.composer_focus_track.sample(t0, false), 1.0);
        assert!(!crisp_lab.should_request_display_frame(t0, false));
    }

    #[test]
    fn full_window_key_routing_keeps_ctrl_b_esc_ctrl_k_and_passes_composer_keys_through() {
        let parse = |spec: &'static str| gpui_kit::Keystroke::parse(spec).expect("valid keystroke");

        assert_eq!(
            route_full_window_motion_lab_keystroke(&parse("ctrl-b"), false),
            Some(ShellKeyIntent::ToggleSidebar)
        );
        assert_eq!(
            route_full_window_motion_lab_keystroke(&parse("escape"), false),
            Some(ShellKeyIntent::HandleEscape)
        );
        assert_eq!(
            route_full_window_motion_lab_keystroke(&parse("ctrl-k"), false),
            Some(ShellKeyIntent::ToggleCommandPalette)
        );

        // Composer typing & submit/newline keys must pass through to the local textarea.
        for spec in ["enter", "shift-enter", "ctrl-enter", "space", "left", "right", "ctrl-d", "a"] {
            assert_eq!(
                route_full_window_motion_lab_keystroke(&parse(spec), false),
                Some(ShellKeyIntent::Passthrough),
                "expected passthrough for {spec}"
            );
        }

        // Command palette open defers key routing to palette handlers.
        assert_eq!(
            route_full_window_motion_lab_keystroke(&parse("escape"), true),
            None
        );
        assert_eq!(
            route_full_window_motion_lab_keystroke(&parse("ctrl-b"), true),
            None
        );
    }

    #[test]
    fn fluid_control_hover_fade_and_press_dip_release_settle_without_idle_frames() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let mut lab = MotionLab::new(true);
        let mut clock = Instant::now();

        for ctrl in [
            ShellControl::SidebarToggle,
            ShellControl::Mode(0),
            ShellControl::Exit,
            ShellControl::SidebarCompose,
            ShellControl::SessionRow(1),
            ShellControl::ComposerMic,
            ShellControl::ComposerAttach,
            ShellControl::ComposerBuildMode,
            ShellControl::ComposerBypass,
            ShellControl::ComposerEngine,
            ShellControl::ComposerModel,
            ShellControl::ComposerAction,
        ] {
            // Hover fades smoothly in Fluid and reverses mid-flight without snapping.
            assert!(lab.set_shell_control_hover(ctrl, true, clock, false));
            assert!(!lab.set_shell_control_hover(ctrl, true, clock, false));
            let t_mid = clock + Duration::from_millis(30);
            assert!(lab.should_request_display_frame(t_mid, false));
            let (mid_h, mid_d) = lab.sample_shell_control(ctrl, t_mid, false);
            assert!(mid_h > 0.0 && mid_h < 1.0);
            assert_eq!(mid_d, 0.0);

            let hover_mid_vis = compute_shell_control_visuals(
                p.bg_0,
                p.hover,
                mid_h,
                mid_d,
                ShellMotionMode::Fluid,
                false,
            );
            assert_ne!(hover_mid_vis.bg_color, p.bg_0);
            assert_ne!(hover_mid_vis.bg_color, p.hover);
            assert!(hover_mid_vis.icon_scale > 1.0 && hover_mid_vis.icon_scale < 1.04);
            assert_eq!(hover_mid_vis.icon_dy_px, 0.0);

            // Mid-flight reversal back to hover keeps exact position continuity.
            assert!(lab.set_shell_control_hover(ctrl, false, t_mid, false));
            let (rev_h, _) = lab.sample_shell_control(ctrl, t_mid, false);
            assert!((rev_h - mid_h).abs() < 1e-6);
            assert!(lab.set_shell_control_hover(ctrl, true, t_mid, false));

            // Hover settle reaches full hover bg and stops requesting frames.
            let t_hover_done = t_mid + Duration::from_millis(200);
            assert!(!lab.should_request_display_frame(t_hover_done, false));
            let (full_h, _) = lab.sample_shell_control(ctrl, t_hover_done, false);
            assert_eq!(full_h, 1.0);

            // Press dips icon down and scales gently, then releases smoothly back to rest.
            assert!(lab.set_shell_control_press(ctrl, true, t_hover_done, false));
            assert!(lab.should_request_display_frame(
                t_hover_done + Duration::from_millis(20),
                false
            ));
            let t_pressed = t_hover_done + Duration::from_millis(90);
            let (h_p, d_p) = lab.sample_shell_control(ctrl, t_pressed, false);
            assert_eq!(d_p, 1.0);
            let pressed_vis = compute_shell_control_visuals(
                p.bg_0,
                p.hover,
                h_p,
                d_p,
                ShellMotionMode::Fluid,
                false,
            );
            assert!(pressed_vis.icon_scale < 1.0);
            assert!(pressed_vis.icon_dy_px > 1.0 && pressed_vis.icon_dy_px <= 1.25);
            assert!(pressed_vis.button_opacity < 1.0);

            // Release transitions cleanly and stops requesting frames once settled.
            assert!(lab.set_shell_control_press(ctrl, false, t_pressed, false));
            let t_rel_mid = t_pressed + Duration::from_millis(40);
            let (_, d_mid) = lab.sample_shell_control(ctrl, t_rel_mid, false);
            assert!(d_mid > 0.0 && d_mid < 1.0);
            assert!(lab.set_shell_control_hover(ctrl, false, t_rel_mid, false));
            let t_idle = t_rel_mid + Duration::from_millis(220);
            assert_eq!(lab.sample_shell_control(ctrl, t_idle, false), (0.0, 0.0));
            assert!(!lab.should_request_display_frame(t_idle, false));
            clock = t_idle + Duration::from_millis(10);
        }
    }

    #[test]
    fn active_selection_retained_and_no_stuck_states_on_leave_close_or_mode_switch() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Active mode segment and active session row retain their active bg on hover & release.
        let active_mode = compute_shell_control_visuals(
            p.signal_soft,
            p.signal_soft,
            1.0,
            0.0,
            ShellMotionMode::Fluid,
            false,
        );
        assert_eq!(active_mode.bg_color, p.signal_soft);
        assert_eq!(active_mode.button_opacity, 1.0);

        let active_row = compute_shell_control_visuals(
            p.bg_2,
            p.bg_2,
            1.0,
            0.0,
            ShellMotionMode::Fluid,
            false,
        );
        assert_eq!(active_row.bg_color, p.bg_2);
        assert_eq!(active_row.button_opacity, 1.0);

        // Leaving while pressed releases both hover and press; redundant releases are no-ops.
        assert!(lab.set_shell_control_hover(ShellControl::SidebarCompose, true, t0, false));
        assert!(lab.set_shell_control_press(ShellControl::SidebarCompose, true, t0, false));
        let t_leave = t0 + Duration::from_millis(30);
        assert!(lab.set_shell_control_hover(ShellControl::SidebarCompose, false, t_leave, false));
        assert!(!lab.set_shell_control_press(ShellControl::SidebarCompose, false, t_leave, false));
        let t_settled = t_leave + Duration::from_millis(220);
        assert_eq!(
            lab.sample_shell_control(ShellControl::SidebarCompose, t_settled, false),
            (0.0, 0.0)
        );
        assert!(!lab.should_request_display_frame(t_settled, false));

        // Closing the sidebar clears all sidebar row/control hover & press states cleanly.
        assert!(lab.set_shell_control_hover(ShellControl::SessionRow(2), true, t_settled, false));
        assert!(lab.set_shell_control_press(ShellControl::SessionRow(2), true, t_settled, false));
        assert!(lab.set_shell_control_hover(ShellControl::SidebarFolder, true, t_settled, false));
        let t_close = t_settled + Duration::from_millis(40);
        lab.set_sidebar_open(false, t_close, false);
        let t_closed = t_close + Duration::from_millis(550);
        assert_eq!(
            lab.sample_shell_control(ShellControl::SessionRow(2), t_closed, false),
            (0.0, 0.0)
        );
        assert_eq!(
            lab.sample_shell_control(ShellControl::SidebarFolder, t_closed, false),
            (0.0, 0.0)
        );
        assert!(!lab.should_request_display_frame(t_closed, false));

        // Rapid Fluid -> Crisp switch snaps hover, clears press, and requests zero frames.
        assert!(lab.set_shell_control_hover(ShellControl::Exit, true, t_closed, false));
        assert!(lab.set_shell_control_press(ShellControl::Exit, true, t_closed, false));
        let t_crisp = t_closed + Duration::from_millis(25);
        lab.set_shell_mode(ShellMotionMode::Crisp, t_crisp, false);
        assert_eq!(lab.sample_shell_control(ShellControl::Exit, t_crisp, false), (1.0, 0.0));
        assert!(!lab.should_request_display_frame(t_crisp, false));

        // Stopping an active run with empty draft clears ComposerAction press & hover cleanly.
        lab.set_shell_mode(ShellMotionMode::Fluid, t_crisp, false);
        let _ = lab.start_shell_send("Clear stop hover/press", t_crisp, false).unwrap();
        assert!(lab.set_shell_control_hover(ShellControl::ComposerAction, true, t_crisp, false));
        assert!(lab.set_shell_control_press(ShellControl::ComposerAction, true, t_crisp, false));
        let t_stop = t_crisp + Duration::from_millis(40);
        assert!(lab.stop_shell_run(t_stop, false));
        let t_after_stop = t_stop + Duration::from_millis(300);
        assert_eq!(
            lab.sample_shell_control(ShellControl::ComposerAction, t_after_stop, false),
            (0.0, 0.0)
        );
        assert!(!lab.should_request_display_frame(t_after_stop, false));
    }

    #[test]
    fn crisp_is_immediate_and_reduced_motion_is_static_for_shell_controls() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let t0 = Instant::now();

        // Crisp snaps hover/press immediately with zero icon transform and zero display frames.
        let mut crisp_lab = MotionLab::new(true);
        crisp_lab.set_shell_mode(ShellMotionMode::Crisp, t0, false);
        assert!(crisp_lab.set_shell_control_hover(ShellControl::SidebarToggle, true, t0, false));
        assert!(crisp_lab.set_shell_control_press(ShellControl::SidebarToggle, true, t0, false));
        assert_eq!(
            crisp_lab.sample_shell_control(ShellControl::SidebarToggle, t0, false),
            (1.0, 1.0)
        );
        assert!(!crisp_lab.should_request_display_frame(t0, false));
        let crisp_vis = compute_shell_control_visuals(
            p.bg_0,
            p.hover,
            1.0,
            1.0,
            ShellMotionMode::Crisp,
            false,
        );
        assert_eq!(crisp_vis.bg_color, p.hover);
        assert_eq!(crisp_vis.icon_scale, 1.0);
        assert_eq!(crisp_vis.icon_dy_px, 0.0);
        assert!(crisp_vis.button_opacity < 1.0);

        // Reduced motion stays completely static with zero display frames even in Fluid mode.
        let mut reduced_lab = MotionLab::new(true);
        assert!(reduced_lab.set_shell_control_hover(ShellControl::SessionRow(3), true, t0, true));
        assert!(reduced_lab.set_shell_control_press(ShellControl::SessionRow(3), true, t0, true));
        assert_eq!(
            reduced_lab.sample_shell_control(ShellControl::SessionRow(3), t0, true),
            (1.0, 1.0)
        );
        assert!(!reduced_lab.should_request_display_frame(t0, true));
        let reduced_vis = compute_shell_control_visuals(
            p.bg_0,
            p.hover,
            1.0,
            1.0,
            ShellMotionMode::Fluid,
            true,
        );
        assert_eq!(reduced_vis.bg_color, p.hover);
        assert_eq!(reduced_vis.icon_scale, 1.0);
        assert_eq!(reduced_vis.icon_dy_px, 0.0);
        assert_eq!(reduced_vis.button_opacity, 1.0);

        // Harmonized composer Send/Stop action visuals dip on press in Fluid and stay static in Crisp.
        let send_hover =
            compute_composer_action_visuals(&p, 0.0, 1.0, 1.0, 0.0, false, true, true, 2.5);
        let send_press =
            compute_composer_action_visuals(&p, 0.0, 1.0, 1.0, 1.0, false, true, true, 2.5);
        let stop_press =
            compute_composer_action_visuals(&p, 1.0, 0.0, 1.0, 1.0, true, false, true, 2.5);
        let crisp_action =
            compute_composer_action_visuals(&p, 0.0, 1.0, 1.0, 1.0, false, true, false, 2.5);
        assert!(send_hover.icon_dy_px < 0.0);
        assert!(send_press.icon_dy_px > 0.0 && send_press.icon_scale < 1.0);
        assert!(stop_press.icon_dy_px > 0.0 && stop_press.icon_scale < 1.0);
        assert_eq!(crisp_action.icon_dy_px, 0.0);
        assert_eq!(crisp_action.icon_scale, 1.0);
    }

    #[test]
    fn session_switch_transition_is_subtle_interruptible_in_fluid_and_instant_in_crisp_and_reduced() {
        let t0 = Instant::now();

        // Fluid visuals never dip near blank and settle gently to full opacity with zero offset.
        let start_vis = compute_session_switch_visuals(0.0, ShellMotionMode::Fluid, false);
        let mid_vis = compute_session_switch_visuals(0.5, ShellMotionMode::Fluid, false);
        let end_vis = compute_session_switch_visuals(1.0, ShellMotionMode::Fluid, false);
        assert!(start_vis.opacity >= 0.75 && start_vis.opacity < 1.0);
        assert!(start_vis.offset_y_px > 0.0 && start_vis.offset_y_px <= 8.0);
        assert!(mid_vis.opacity > start_vis.opacity && mid_vis.opacity < 1.0);
        assert!(mid_vis.offset_y_px < start_vis.offset_y_px && mid_vis.offset_y_px > 0.0);
        assert_eq!(end_vis.opacity, 1.0);
        assert_eq!(end_vis.offset_y_px, 0.0);

        // Crisp and reduced motion are completely instant even at progress 0.0.
        let crisp_vis = compute_session_switch_visuals(0.0, ShellMotionMode::Crisp, false);
        let reduced_vis = compute_session_switch_visuals(0.0, ShellMotionMode::Fluid, true);
        assert_eq!(crisp_vis, SessionSwitchVisuals { opacity: 1.0, offset_y_px: 0.0 });
        assert_eq!(reduced_vis, SessionSwitchVisuals { opacity: 1.0, offset_y_px: 0.0 });

        // Real session switch in Fluid animates briefly and interrupts cleanly on rapid switch.
        let mut lab = MotionLab::new(true);
        assert_eq!(lab.active_session, 0);
        assert!(!lab.should_request_display_frame(t0, false));
        assert!(lab.select_shell_session(1, t0, false));
        assert_eq!(lab.active_session, 1);

        let t1 = t0 + Duration::from_millis(40);
        assert!(lab.should_request_display_frame(t1, false));
        let p1 = lab.session_switch_track.sample(t1, false);
        assert!(p1 > 0.0 && p1 < 1.0);

        // Interrupt mid-transition to session 2: active session updates immediately, no blank flash.
        assert!(lab.select_shell_session(2, t1, false));
        assert_eq!(lab.active_session, 2);
        let restart_vis = compute_session_switch_visuals(
            lab.session_switch_track.sample(t1, false),
            ShellMotionMode::Fluid,
            false,
        );
        assert!(restart_vis.opacity >= 0.75);
        assert!(lab.should_request_display_frame(t1 + Duration::from_millis(50), false));

        // Settles cleanly with zero idle frames after both transcript settle & row selection handoff.
        let t_done = t1
            + Duration::from_millis(
                SHELL_SESSION_SWITCH_FLUID_MS.max(SHELL_SESSION_SELECT_FLUID_MS) as u64,
            );
        assert_eq!(lab.session_switch_track.sample(t_done, false), 1.0);
        assert!(!lab.should_request_display_frame(t_done, false));

        // Mid-flight Fluid -> Crisp snaps immediately without requesting frames.
        let t2 = t_done + Duration::from_millis(20);
        assert!(lab.select_shell_session(3, t2, false));
        let t3 = t2 + Duration::from_millis(30);
        assert!(lab.should_request_display_frame(t3, false));
        lab.set_shell_mode(ShellMotionMode::Crisp, t3, false);
        assert_eq!(lab.session_switch_track.sample(t3, false), 1.0);
        assert!(!lab.should_request_display_frame(t3, false));

        // Crisp and reduced motion switches are instant with zero display frames.
        assert!(lab.select_shell_session(4, t3, false));
        assert_eq!(lab.active_session, 4);
        assert_eq!(lab.session_switch_track.sample(t3, false), 1.0);
        assert!(!lab.should_request_display_frame(t3, false));

        lab.set_shell_mode(ShellMotionMode::Fluid, t3, true);
        assert!(lab.select_shell_session(0, t3, true));
        assert_eq!(lab.active_session, 0);
        assert_eq!(lab.session_switch_track.sample(t3, true), 1.0);
        assert!(!lab.should_request_display_frame(t3, true));
    }

    #[test]
    fn session_switch_preserves_exact_drafts_scroll_auto_follow_and_history_with_same_session_noop() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Populate session 0 with multiline draft incl. leading/trailing whitespace, manual scroll, and mock turn.
        let draft_0 = "  First line\n\n\tIndented second line  \n".to_string();
        let run_0 = lab.start_shell_send("Session 0 prompt", t0, false).unwrap();
        assert!(lab.complete_shell_run(run_0, t0 + Duration::from_millis(200), false));
        lab.pending_shell_scroll_bottom = false;
        lab.shell_scroll_handle.set_offset(point(px(0.), px(-240.)));
        lab.on_shell_user_scroll(-240.0, 600.0, 24.0);
        assert!(!lab.shell_auto_follow);
        lab.set_active_session_draft(draft_0.clone(), t0 + Duration::from_millis(220), false);

        // Same-session click is a strict no-op: no scroll reset, no auto-follow reset, no draft loss, no animation.
        let t_same = t0 + Duration::from_millis(600);
        assert!(!lab.should_request_display_frame(t_same, false));
        assert_eq!(
            lab.switch_shell_session(0, Some(draft_0.clone()), t_same, false),
            None
        );
        assert_eq!(lab.active_session, 0);
        assert_eq!(lab.active_session_draft(), draft_0);
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-240.)));
        assert!(!lab.shell_auto_follow);
        assert!(!lab.should_request_display_frame(t_same, false));

        // Switch 0 -> 1 and enter a whitespace-only multiline draft with its own scroll offset & auto-follow = true.
        let t1 = t_same + Duration::from_millis(10);
        assert_eq!(
            lab.switch_shell_session(1, Some(draft_0.clone()), t1, false),
            Some(String::new())
        );
        assert_eq!(lab.active_session, 1);
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(0.)));
        assert!(lab.shell_auto_follow);
        let draft_1_ws = "   \n\t  ".to_string();
        lab.set_active_session_draft(draft_1_ws.clone(), t1, false);
        assert_eq!(lab.composer_ready_track.target(), 0.0);
        lab.shell_scroll_handle.set_offset(point(px(0.), px(-95.)));

        // Switch 1 -> 2, send a session-2 mock turn, stash a draft, and scroll away from bottom.
        let t2 = t1 + Duration::from_millis(25);
        assert_eq!(
            lab.switch_shell_session(2, Some(draft_1_ws.clone()), t2, false),
            Some(String::new())
        );
        let run_2 = lab.start_shell_send("Session 2 prompt", t2, false).unwrap();
        assert!(lab.complete_shell_run(run_2, t2 + Duration::from_millis(20), false));
        lab.pending_shell_scroll_bottom = false;
        lab.shell_scroll_handle.set_offset(point(px(0.), px(-410.)));
        lab.on_shell_user_scroll(-410.0, 900.0, 18.0);
        let draft_2 = "Draft for session 2".to_string();
        lab.set_active_session_draft(draft_2.clone(), t2 + Duration::from_millis(25), false);

        // Rapidly switch across sessions: 2 -> 3 -> 4 -> 0 -> 1 -> 2 -> 0.
        let mut clock = t2 + Duration::from_millis(35);
        assert_eq!(
            lab.switch_shell_session(3, Some(draft_2.clone()), clock, false),
            Some(String::new())
        );
        clock += Duration::from_millis(15);
        assert_eq!(
            lab.switch_shell_session(4, Some(String::new()), clock, false),
            Some(String::new())
        );
        clock += Duration::from_millis(15);
        assert_eq!(
            lab.switch_shell_session(0, Some(String::new()), clock, false),
            Some(draft_0.clone())
        );
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-240.)));
        assert!(!lab.shell_auto_follow);
        assert_eq!(lab.composer_ready_track.sample(clock, false), 1.0);

        clock += Duration::from_millis(15);
        assert_eq!(
            lab.switch_shell_session(1, Some(draft_0.clone()), clock, false),
            Some(draft_1_ws.clone())
        );
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-95.)));
        assert!(lab.shell_auto_follow);
        assert_eq!(lab.composer_ready_track.sample(clock, false), 0.0);

        clock += Duration::from_millis(15);
        assert_eq!(
            lab.switch_shell_session(2, Some(draft_1_ws.clone()), clock, false),
            Some(draft_2.clone())
        );
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-410.)));
        assert!(!lab.shell_auto_follow);
        assert_eq!(lab.composer_ready_track.sample(clock, false), 1.0);

        // Verify per-session mock history stays isolated to its own session_idx.
        assert_eq!(lab.shell_turns.iter().filter(|t| t.session_idx == 0).count(), 1);
        assert_eq!(lab.shell_turns.iter().filter(|t| t.session_idx == 1).count(), 0);
        assert_eq!(lab.shell_turns.iter().filter(|t| t.session_idx == 2).count(), 1);
        assert_eq!(lab.session_draft(0), draft_0);
        assert_eq!(lab.session_draft(1), draft_1_ws);
        assert_eq!(lab.session_draft(2), draft_2);

        // After the last switch settles, zero idle display frames are requested.
        let t_settled = clock + Duration::from_millis(300);
        assert!(!lab.should_request_display_frame(t_settled, false));
    }

    #[test]
    fn switching_mid_stream_completes_in_background_without_leaking_messages_scroll_stop_or_timers() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Start streaming in session 0 and draft a next message while streaming.
        let run0 = lab
            .start_shell_send("Session 0 streaming run", t0, false)
            .expect("session 0 run should start");
        lab.pending_shell_scroll_bottom = false;
        let mut clock = t0 + SHELL_THINKING_DURATION;
        for _ in 0..3 {
            match lab.advance_shell_run_with_scroll(run0, clock, false, -490.0, 500.0) {
                ShellRunTick::Advanced { next_delay_ms } => {
                    clock += Duration::from_millis(next_delay_ms);
                }
                other => panic!("expected session 0 streaming tick, got {other:?}"),
            }
        }
        lab.pending_shell_scroll_bottom = false;
        let next_draft_0 = "  Next draft for 0\n  line 2  ".to_string();
        lab.set_active_session_draft(next_draft_0.clone(), clock, false);

        // Switch to session 1 mid-stream: session 0 keeps running in background; session 1 is idle.
        assert_eq!(
            lab.switch_shell_session(1, Some(next_draft_0.clone()), clock, false),
            Some(String::new())
        );
        assert!(!lab.is_shell_working());
        assert!(lab.active_shell_turn().is_none());
        assert_eq!(lab.composer_working_track.sample(clock, false), 0.0);
        assert!(lab.active_shell_turn_for_session(0).is_some());
        assert!(!lab.is_run_in_active_session(run0));

        // Pressing Stop on idle session 1 must NOT stop session 0's background stream.
        assert!(!lab.stop_shell_run(clock, false));
        assert!(lab.active_shell_turn_for_session(0).is_some());

        // Start a separate run in session 1 and scroll session 1 manually up (detaching follow).
        let run1 = lab
            .start_shell_send("Session 1 own run", clock, false)
            .expect("session 1 should send independently");
        lab.pending_shell_scroll_bottom = false;
        lab.shell_scroll_handle.set_offset(point(px(0.), px(-150.)));
        lab.on_shell_user_scroll(-150.0, 620.0, 28.0);
        assert!(!lab.shell_auto_follow);
        assert!(!lab.pending_shell_scroll_bottom);

        // Advance session 0's run all the way to Completed in the background while viewing session 1.
        loop {
            match lab.advance_shell_run_with_scroll(run0, clock, false, -490.0, 500.0) {
                ShellRunTick::Advanced { next_delay_ms } => {
                    // Background ticks must never yank or dirty session 1's scroll or run state.
                    assert!(!lab.pending_shell_scroll_bottom);
                    assert!(!lab.shell_auto_follow);
                    assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-150.)));
                    assert!(lab.is_shell_working());
                    clock += Duration::from_millis(next_delay_ms);
                }
                ShellRunTick::Completed => break,
                ShellRunTick::Ignored => panic!("background run0 should complete cleanly"),
            }
        }

        // Session 0 completed in background; session 1 is still active and completely untouched.
        assert!(lab.active_shell_turn_for_session(0).is_none());
        assert_eq!(
            lab.shell_turns.iter().find(|t| t.run_id == run0).unwrap().status,
            ShellTurnStatus::Completed
        );
        assert!(lab.is_shell_working());
        assert_eq!(lab.active_shell_turn().unwrap().run_id, run1);
        assert_eq!(lab.composer_working_track.sample(clock, false), 1.0);
        assert!(!lab.pending_shell_scroll_bottom);
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-150.)));
        assert_eq!(lab.shell_turns.iter().filter(|t| t.session_idx == 0).count(), 1);
        assert_eq!(lab.shell_turns.iter().filter(|t| t.session_idx == 1).count(), 1);

        // Stop session 1's run and verify stale timers for both run0 and run1 are ignored.
        assert!(lab.stop_shell_run(clock, false));
        assert_eq!(
            lab.advance_shell_run_with_scroll(run0, clock + Duration::from_millis(50), false, 0.0, 500.0),
            ShellRunTick::Ignored
        );
        assert_eq!(
            lab.advance_shell_run_with_scroll(run1, clock + Duration::from_millis(50), false, -150.0, 620.0),
            ShellRunTick::Ignored
        );

        // Returning to session 0 restores its completed turn, queued catch-up scroll, and exact next draft.
        assert_eq!(
            lab.switch_shell_session(0, Some(String::new()), clock, false),
            Some(next_draft_0.clone())
        );
        assert!(!lab.is_shell_working());
        assert!(lab.shell_auto_follow);
        assert!(lab.pending_shell_scroll_bottom);
        assert_eq!(lab.composer_ready_track.sample(clock, false), 1.0);
        assert_eq!(lab.composer_working_track.sample(clock, false), 0.0);

        // If user had scrolled up (auto_follow = false) before switching away mid-stream,
        // background completion must NOT force pending_scroll_bottom on return.
        assert_eq!(
            lab.switch_shell_session(2, Some(next_draft_0), clock, false),
            Some(String::new())
        );
        let run2 = lab.start_shell_send("Session 2 scrolled-up run", clock, false).unwrap();
        lab.pending_shell_scroll_bottom = false;
        lab.shell_scroll_handle.set_offset(point(px(0.), px(-120.)));
        lab.on_shell_user_scroll(-120.0, 500.0, 20.0);
        assert!(!lab.shell_auto_follow);

        assert_eq!(
            lab.switch_shell_session(3, Some(String::new()), clock, false),
            Some(String::new())
        );
        loop {
            match lab.advance_shell_run_with_scroll(run2, clock, false, -120.0, 500.0) {
                ShellRunTick::Advanced { next_delay_ms } => {
                    clock += Duration::from_millis(next_delay_ms);
                }
                ShellRunTick::Completed => break,
                ShellRunTick::Ignored => panic!("background run2 should complete"),
            }
        }
        assert_eq!(
            lab.switch_shell_session(2, Some(String::new()), clock, false),
            Some(String::new())
        );
        assert!(!lab.shell_auto_follow);
        assert!(!lab.pending_shell_scroll_bottom);
        assert_eq!(lab.shell_scroll_handle.offset(), point(px(0.), px(-120.)));
    }

    #[test]
    fn restored_composer_geometry_matches_original_mu_dimensions_and_stays_invariant_across_sidebar_slide() {
        assert_eq!(SHELL_COMPOSER_MAX_WIDTH_PX, 925.0);
        assert_eq!(SHELL_COMPOSER_CARD_HEIGHT_PX, 116.0);
        assert_eq!(SHELL_COMPOSER_CARD_RADIUS_PX, 14.0);
        assert_eq!(SHELL_COMPOSER_INPUT_HEIGHT_PX, 60.0);
        assert_eq!(SHELL_COMPOSER_INPUT_PAD_LEFT_PX, 28.0);
        assert_eq!(SHELL_COMPOSER_TOOLBAR_HEIGHT_PX, 55.0);
        assert_eq!(SHELL_COMPOSER_TOOLBAR_PAD_X_PX, 12.0);
        assert_eq!(
            SHELL_COMPOSER_INPUT_HEIGHT_PX + 1.0 + SHELL_COMPOSER_TOOLBAR_HEIGHT_PX,
            SHELL_COMPOSER_CARD_HEIGHT_PX
        );
        assert_eq!(
            SHELL_COMPOSER_PLACEHOLDER,
            "Direct this session (Enter to run, Shift+Enter for newline)…"
        );

        // Desktop wide viewports cap composer width at 925px and stay invariant across sidebar motion.
        for viewport_w in [1280.0_f32, 1440.0, 1920.0] {
            let closed = compute_shell_geometry(viewport_w, ShellMotionMode::Fluid, 0.0, false);
            let mid = compute_shell_geometry(viewport_w, ShellMotionMode::Fluid, 0.5, false);
            let open = compute_shell_geometry(viewport_w, ShellMotionMode::Fluid, 1.0, false);
            for g in [closed, mid, open] {
                assert_eq!(g.composer_w, 925.0);
                assert!(g.composer_w + 2.0 * g.content_pad_x <= g.remaining_panel_w + 1e-4);
            }
        }

        // White circular send arrow at rest (dark arrow on white circle) and morphs to stop on work.
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let idle_send =
            compute_composer_action_visuals(&p, 0.0, 0.0, 0.0, 0.0, false, false, true, 2.5);
        assert_eq!(idle_send.bg_color, p.ink_1);
        assert_eq!(idle_send.icon_color, p.bg_0);
        assert_eq!(idle_send.corner_radius_px, 15.0);
        assert!(!idle_send.show_stop_icon);
    }

    #[test]
    fn composer_single_toolbar_layout_prevents_overlap_scrolls_agents_and_keeps_add_reachable_across_viewports() {
        // Full 925px card with default 3 agents fits everything inline without scrolling.
        let desktop = compute_composer_toolbar_layout(SHELL_COMPOSER_MAX_WIDTH_PX, 3);
        assert_eq!(desktop.card_w_px, 925.0);
        assert_eq!(desktop.inner_w_px, 901.0);
        assert_eq!(desktop.connector_w_px, 12.0);
        assert!(desktop.show_model_name && desktop.show_model_effort);
        assert!(desktop.show_mic && desktop.show_attach && desktop.show_build_mode);
        assert!(desktop.show_engine && !desktop.compact_engine_label);
        assert!(!desktop.agents_scroll_needed);
        assert!(desktop.add_btn_reachable);
        assert_eq!(desktop.agents_content_w_px, 3.0 * 30.0 + 2.0 * 12.0);

        // Many agents (e.g. 12) trigger horizontal scroll inside the agent strip while keeping `+` reachable.
        let crowded = compute_composer_toolbar_layout(SHELL_COMPOSER_MAX_WIDTH_PX, 12);
        assert!(crowded.agents_scroll_needed);
        assert!(crowded.add_btn_reachable);
        assert!(crowded.agent_viewport_max_w_px >= SHELL_COMPOSER_AGENT_ICON_PX);

        // Exhaustive sweep across narrow, medium, and wide viewports and 0..=20 agents.
        let widths = [
            320.0_f32, 340.0, 360.0, 400.0, 440.0, 480.0, 520.0, 560.0, 620.0, 680.0, 760.0,
            840.0, 960.0, 1160.0, 1280.0, 1440.0, 1920.0,
        ];
        for vw in widths {
            for u in [0.0_f32, 1.0] {
                let geom = compute_shell_geometry(vw, ShellMotionMode::Fluid, u, false);
                for chain_len in [0usize, 1, 3, 6, 12, 20] {
                    let l = compute_composer_toolbar_layout(geom.composer_w, chain_len);
                    assert!(
                        l.add_btn_reachable,
                        "`+` must stay reachable at vw={vw}, u={u}, chain_len={chain_len}: {l:?}"
                    );
                    let left_end = l.add_btn_x_px + SHELL_COMPOSER_ADD_BTN_PX;
                    assert!(
                        left_end + l.cluster_gap_px + l.right_cluster_w_px <= l.inner_w_px + 0.5,
                        "toolbar overlap at vw={vw}, u={u}, chain_len={chain_len}: {l:?}"
                    );
                    if chain_len > 0 {
                        assert!(
                            l.agent_viewport_max_w_px >= SHELL_COMPOSER_AGENT_ICON_PX,
                            "at least one 30px agent icon must fit at vw={vw}, u={u}, chain_len={chain_len}: {l:?}"
                        );
                    } else {
                        assert_eq!(l.agent_viewport_max_w_px, 0.0);
                        assert!(!l.agents_scroll_needed);
                    }
                }
            }
        }
    }

    #[test]
    fn composer_right_toolbar_demo_controls_are_strictly_local_and_never_mutate_real_settings_or_drafts() {
        let mut lab = MotionLab::new(true);
        let pg_before = PlaygroundState::new(false);
        let t0 = Instant::now();
        lab.set_active_session_draft("Keep local draft intact".into(), t0, false);

        // Initial defaults match original Mu screenshot: mic off, attach off, Build, burgundy Bypass, Engine: Pi.
        assert!(!lab.demo_mic_active);
        assert!(!lab.demo_attach_active);
        assert!(!lab.demo_plan_mode);
        assert!(lab.demo_bypass_active);
        assert!(!lab.demo_engine_native);

        lab.toggle_demo_mic();
        lab.toggle_demo_attach();
        lab.toggle_demo_build_mode();
        lab.toggle_demo_bypass();
        lab.toggle_demo_engine();

        assert!(lab.demo_mic_active);
        assert!(lab.demo_attach_active);
        assert!(lab.demo_plan_mode);
        assert!(!lab.demo_bypass_active);
        assert!(lab.demo_engine_native);

        // Local demo toggles never clobber drafts or real playground/app settings.
        assert_eq!(lab.active_session_draft(), "Keep local draft intact");
        assert!(!crate::config::MuConfig::default().safety.bypass_permissions);
        assert_eq!(
            pg_before.selected_model_idx,
            PlaygroundState::new(false).selected_model_idx
        );
    }

    #[test]
    fn composer_measured_auto_grow_height_animates_reverses_clamps_and_idles_cleanly() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Min/max clamping and device-pixel alignment against native wrapped row counts.
        let h1 = compute_composer_input_target_height_px(0, None, 1.0);
        let h1_laid = compute_composer_input_target_height_px(1, Some(20.0), 1.0);
        let h2 = compute_composer_input_target_height_px(2, Some(20.0), 1.0);
        let h5 = compute_composer_input_target_height_px(5, Some(20.0), 1.0);
        let h8 = compute_composer_input_target_height_px(8, Some(20.0), 1.0);
        assert_eq!(h1, SHELL_COMPOSER_INPUT_HEIGHT_PX);
        assert_eq!(h1_laid, SHELL_COMPOSER_INPUT_HEIGHT_PX);
        assert_eq!(h2, 68.0);
        assert_eq!(h5, 128.0);
        assert_eq!(h8, h5); // Capped at 5 rows so overflow past 5 scrolls natively.

        // Idle at rest: syncing 1 row is a no-op with zero frames requested.
        assert!(!lab.sync_composer_measured_rows(1, Some(20.0), t0, false));
        assert!(!lab.should_request_display_frame(t0, false));
        assert_eq!(lab.sample_composer_input_height(t0, false), SHELL_COMPOSER_INPUT_HEIGHT_PX);

        // Grow 1 -> 5 rows smoothly in Fluid (~200-250ms).
        assert!(lab.sync_composer_measured_rows(5, Some(20.0), t0, false));
        assert!(lab.is_composer_height_animating(t0, false));
        assert!(lab.is_composer_height_growing(t0, false));
        assert!(lab.should_request_display_frame(t0 + Duration::from_millis(80), false));
        let mid_grow = lab.sample_composer_input_height(t0 + Duration::from_millis(80), false);
        assert!(mid_grow > SHELL_COMPOSER_INPUT_HEIGHT_PX && mid_grow < h5);

        // Mid-flight reversal: contract back to 1 row from current sampled height without jumping.
        let t_rev = t0 + Duration::from_millis(80);
        assert!(lab.sync_composer_measured_rows(1, Some(20.0), t_rev, false));
        assert!((lab.sample_composer_input_height(t_rev, false) - mid_grow).abs() < 0.01);
        assert!(!lab.is_composer_height_growing(t_rev, false));
        let mid_contract = lab.sample_composer_input_height(t_rev + Duration::from_millis(70), false);
        assert!(mid_contract < mid_grow && mid_contract > SHELL_COMPOSER_INPUT_HEIGHT_PX);

        // Settles cleanly at min height with zero idle frames.
        let t_settled = t_rev + Duration::from_millis(260);
        assert_eq!(lab.sample_composer_input_height(t_settled, false), SHELL_COMPOSER_INPUT_HEIGHT_PX);
        assert!(!lab.is_composer_height_animating(t_settled, false));
        assert!(!lab.should_request_display_frame(t_settled, false));

        // Mid-flight Fluid -> Crisp snaps immediately without requesting frames.
        let t_mode = t_settled + Duration::from_millis(20);
        assert!(lab.sync_composer_measured_rows(4, Some(20.0), t_mode, false));
        let t_mid = t_mode + Duration::from_millis(40);
        assert!(lab.should_request_display_frame(t_mid, false));
        lab.set_shell_mode(ShellMotionMode::Crisp, t_mid, false);
        assert_eq!(lab.sample_composer_input_height(t_mid, false), 108.0);
        assert!(!lab.should_request_display_frame(t_mid, false));

        // Crisp and reduced motion update height immediately with zero display frames.
        assert!(lab.sync_composer_measured_rows(2, Some(20.0), t_mid, false));
        assert_eq!(lab.sample_composer_input_height(t_mid, false), h2);
        assert!(!lab.should_request_display_frame(t_mid, false));

        let reduced_lab = MotionLab::new(true);
        assert!(reduced_lab.sync_composer_measured_rows(5, Some(20.0), t0, true));
        assert_eq!(reduced_lab.sample_composer_input_height(t0, true), h5);
        assert!(!reduced_lab.should_request_display_frame(t0, true));
    }

    #[test]
    fn session_selection_transfer_hands_off_smoothly_reverses_mid_flight_and_settles_idle() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Initial rest state: session 0 selected, others 0, zero frames.
        assert_eq!(lab.sample_session_selected(0, t0, false), 1.0);
        assert_eq!(lab.sample_session_selected(1, t0, false), 0.0);
        assert!(!lab.should_request_display_frame(t0, false));

        // Switch 0 -> 1: row 0 smoothly decays while row 1 smoothly rises over ~200ms.
        assert!(lab.select_shell_session(1, t0, false));
        let t_mid = t0 + Duration::from_millis(60);
        assert!(lab.should_request_display_frame(t_mid, false));
        let s0_mid = lab.sample_session_selected(0, t_mid, false);
        let s1_mid = lab.sample_session_selected(1, t_mid, false);
        assert!(s0_mid > 0.0 && s0_mid < 1.0);
        assert!(s1_mid > 0.0 && s1_mid < 1.0);

        // Hover + selection visuals blend cleanly without snapping back to chrome_bg.
        let hovered_inactive = compute_session_row_visuals(
            &p,
            p.bg_0,
            0.0,
            1.0,
            0.0,
            ShellMotionMode::Fluid,
            false,
        );
        let handoff_mid = compute_session_row_visuals(
            &p,
            p.bg_0,
            s1_mid,
            1.0,
            0.0,
            ShellMotionMode::Fluid,
            false,
        );
        let selected_rest = compute_session_row_visuals(
            &p,
            p.bg_0,
            1.0,
            0.0,
            0.0,
            ShellMotionMode::Fluid,
            false,
        );
        assert_ne!(hovered_inactive.bg_color, rgba(0x00000000));
        assert_ne!(handoff_mid.icon_color, hovered_inactive.icon_color);
        assert_eq!(selected_rest.bg_color, rgba(0x00000000));
        assert_eq!(selected_rest.icon_color, p.signal);
        assert_eq!(selected_rest.title_color, p.ink_1);

        // Rapid mid-flight reversal 1 -> 2 continues smoothly from current row weights.
        assert!(lab.select_shell_session(2, t_mid, false));
        assert!((lab.sample_session_selected(1, t_mid, false) - s1_mid).abs() < 0.01);
        let t_mid2 = t_mid + Duration::from_millis(50);
        let s1_after = lab.sample_session_selected(1, t_mid2, false);
        let s2_after = lab.sample_session_selected(2, t_mid2, false);
        assert!(s1_after < s1_mid && s1_after > 0.0);
        assert!(s2_after > 0.0 && s2_after < 1.0);

        // Settles cleanly with zero idle frames.
        let t_done = t_mid + Duration::from_millis(SHELL_SESSION_SELECT_FLUID_MS as u64 + 10);
        assert_eq!(lab.sample_session_selected(0, t_done, false), 0.0);
        assert_eq!(lab.sample_session_selected(1, t_done, false), 0.0);
        assert_eq!(lab.sample_session_selected(2, t_done, false), 1.0);
        assert!(!lab.should_request_display_frame(t_done, false));

        // Crisp and reduced motion transfer immediately with zero animation frames.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_done, false);
        assert!(lab.select_shell_session(3, t_done, false));
        assert_eq!(lab.sample_session_selected(2, t_done, false), 0.0);
        assert_eq!(lab.sample_session_selected(3, t_done, false), 1.0);
        assert!(!lab.should_request_display_frame(t_done, false));

        lab.set_shell_mode(ShellMotionMode::Fluid, t_done, true);
        assert!(lab.select_shell_session(4, t_done, true));
        assert_eq!(lab.sample_session_selected(3, t_done, true), 0.0);
        assert_eq!(lab.sample_session_selected(4, t_done, true), 1.0);
        assert!(!lab.should_request_display_frame(t_done, true));
    }

    #[test]
    fn composer_grow_is_whole_pixel_monotonic_and_retargets_without_step_spike() {
        let t0 = Instant::now();
        let h1 = compute_composer_input_target_height_px(1, Some(20.0), 1.25);
        let h2 = compute_composer_input_target_height_px(2, Some(20.0), 1.25);
        let h3 = compute_composer_input_target_height_px(3, Some(20.0), 1.25);
        assert_eq!(h1.fract(), 0.0);
        assert_eq!(h2.fract(), 0.0);
        assert_eq!(h3.fract(), 0.0);
        assert!(h1 < h2 && h2 < h3);

        // Helper to sample every 8 ms across a full run and return (samples, max_step).
        let sample_run = |from_rows: usize, to_rows: usize| -> (Vec<f32>, f32) {
            let lab = MotionLab::new(true);
            lab.snap_composer_measured_rows(from_rows, Some(20.0));
            assert!(lab.sync_composer_measured_rows(to_rows, Some(20.0), t0, false));
            let mut samples = Vec::new();
            let mut max_step = 0.0_f32;
            let mut prev: Option<f32> = None;
            for ms in (0..=260).step_by(8) {
                let h = lab.sample_composer_input_height(t0 + Duration::from_millis(ms), false);
                assert_eq!(h.fract(), 0.0, "height at {ms}ms must be whole pixel: {h}");
                if let Some(p) = prev {
                    max_step = max_step.max((h - p).abs());
                }
                prev = Some(h);
                samples.push(h);
            }
            (samples, max_step)
        };

        // 1 -> 2 rows: monotonic, starts at h1, ends at h2, whole pixels throughout.
        let (samples_1_2, max_step_1_2) = sample_run(1, 2);
        assert_eq!(*samples_1_2.first().unwrap(), h1);
        assert_eq!(*samples_1_2.last().unwrap(), h2);
        for w in samples_1_2.windows(2) {
            assert!(w[1] >= w[0], "1->2 height must be monotonic: {} -> {}", w[0], w[1]);
        }

        let (_, max_step_1_3) = sample_run(1, 3);

        // Mid-flight retarget 1 -> 2 -> 3 has no step larger than uninterrupted 1 -> 3.
        let lab_up = MotionLab::new(true);
        assert!(lab_up.sync_composer_measured_rows(2, Some(20.0), t0, false));
        let t_retarget = t0 + Duration::from_millis(48);
        let h_at_retarget = lab_up.sample_composer_input_height(t_retarget, false);
        assert!(lab_up.sync_composer_measured_rows(3, Some(20.0), t_retarget, false));
        assert_eq!(
            lab_up.sample_composer_input_height(t_retarget, false),
            h_at_retarget
        );
        let mut prev = h_at_retarget;
        for ms in (8..=260).step_by(8) {
            let h = lab_up.sample_composer_input_height(
                t_retarget + Duration::from_millis(ms),
                false,
            );
            assert_eq!(h.fract(), 0.0);
            assert!(h >= prev, "retarget to 3 rows must be monotonic: {prev} -> {h}");
            assert!(
                (h - prev) <= max_step_1_3,
                "retarget step {} exceeded uninterrupted 1->3 max step {}",
                h - prev,
                max_step_1_3
            );
            prev = h;
        }
        assert_eq!(prev, h3);

        // Mid-flight retarget 1 -> 2 -> 1 has no step larger than uninterrupted 1 -> 2.
        let lab_back = MotionLab::new(true);
        assert!(lab_back.sync_composer_measured_rows(2, Some(20.0), t0, false));
        let h_back_start = lab_back.sample_composer_input_height(t_retarget, false);
        assert!(lab_back.sync_composer_measured_rows(1, Some(20.0), t_retarget, false));
        assert_eq!(
            lab_back.sample_composer_input_height(t_retarget, false),
            h_back_start
        );
        let mut prev = h_back_start;
        for ms in (8..=260).step_by(8) {
            let h = lab_back.sample_composer_input_height(
                t_retarget + Duration::from_millis(ms),
                false,
            );
            assert_eq!(h.fract(), 0.0);
            assert!(h <= prev, "retarget back to 1 row must be monotonic: {prev} -> {h}");
            assert!(
                (prev - h) <= max_step_1_2,
                "retarget back step {} exceeded uninterrupted 1->2 max step {}",
                prev - h,
                max_step_1_2
            );
            prev = h;
        }
        assert_eq!(prev, h1);
    }

    #[test]
    fn sliding_highlight_track_and_session_selector_slide_monotonically_and_retarget() {
        let t0 = Instant::now();
        // Non-uniform row positions (simulating group headers between rows).
        let row_a = HighlightRect::new(10.0, 26.0, 220.0, 44.0);
        let row_b = HighlightRect::new(10.0, 102.0, 220.0, 44.0);
        let row_c = HighlightRect::new(10.0, 184.0, 220.0, 46.0);

        let mut track = SlidingHighlightTrack::settled(row_a);
        assert!(!track.is_animating(t0, false));
        assert_eq!(track.sample(t0, false), Some(row_a));

        // Move A -> C: monotonic y, first frame equals A, whole pixels, settles at C.
        track.move_to(row_c, t0, SHELL_SESSION_SELECT_FLUID_MS, false);
        assert!(track.is_animating(t0, false));
        let first = track.sample(t0, false).unwrap();
        assert_eq!(first.y_px, row_a.y_px);
        let mut prev_y = first.y_px;
        for ms in (8..=220).step_by(8) {
            let r = track
                .sample(t0 + Duration::from_millis(ms), false)
                .unwrap();
            assert_eq!(r.y_px.fract(), 0.0);
            assert_eq!(r.height_px.fract(), 0.0);
            assert!(r.y_px >= prev_y, "y must be monotonic A->C: {prev_y} -> {}", r.y_px);
            prev_y = r.y_px;
        }
        let t_settled = t0 + Duration::from_millis(SHELL_SESSION_SELECT_FLUID_MS as u64 + 10);
        assert_eq!(track.sample(t_settled, false), Some(row_c));
        assert!(!track.is_animating(t_settled, false));

        // Mid-flight retarget A -> C -> B starts at current y without jumping.
        let mut retarget = SlidingHighlightTrack::settled(row_a);
        retarget.move_to(row_c, t0, SHELL_SESSION_SELECT_FLUID_MS, false);
        let t_mid = t0 + Duration::from_millis(40);
        let mid_y = retarget.sample(t_mid, false).unwrap().y_px;
        assert!(mid_y > row_a.y_px && mid_y < row_c.y_px);
        retarget.move_to(row_b, t_mid, SHELL_SESSION_SELECT_FLUID_MS, false);
        assert_eq!(retarget.sample(t_mid, false).unwrap().y_px, mid_y);
        let t_done = t_mid + Duration::from_millis(SHELL_SESSION_SELECT_FLUID_MS as u64 + 10);
        assert_eq!(retarget.sample(t_done, false), Some(row_b));
        assert!(!retarget.is_animating(t_done, false));

        // Reduced motion snaps immediately and reports not animating.
        let mut reduced = SlidingHighlightTrack::settled(row_a);
        reduced.move_to(row_c, t0, SHELL_SESSION_SELECT_FLUID_MS, true);
        assert_eq!(reduced.sample(t0, true), Some(row_c));
        assert!(!reduced.is_animating(t0, true));

        // Sidebar session selector integration with measured non-uniform group bounds.
        let mut lab = MotionLab::new(true);
        let rects = std::array::from_fn(|i| {
            let group_offset = if i >= 4 {
                56.0
            } else if i >= 2 {
                28.0
            } else {
                0.0
            };
            HighlightRect::new(10.0, 24.0 + i as f32 * 46.0 + group_offset, 220.0, 44.0)
        });
        lab.session_row_bounds.set_test_rects(rects);
        assert_eq!(lab.sample_session_highlight(t0, false), Some(rects[0]));
        assert!(lab.select_shell_session(3, t0, false));
        let mid_session = lab
            .sample_session_highlight(t0 + Duration::from_millis(50), false)
            .unwrap();
        assert!(mid_session.y_px > rects[0].y_px && mid_session.y_px < rects[3].y_px);
        let t_session_done = t0 + Duration::from_millis(SHELL_SESSION_SELECT_FLUID_MS as u64 + 10);
        assert_eq!(
            lab.sample_session_highlight(t_session_done, false),
            Some(rects[3])
        );
        assert!(!lab.should_request_display_frame(t_session_done, false));

        // Crisp snaps sidebar highlight immediately with zero frames.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_session_done, false);
        assert!(lab.select_shell_session(1, t_session_done, false));
        assert_eq!(
            lab.sample_session_highlight(t_session_done, false),
            Some(rects[1])
        );
        assert!(!lab.should_request_display_frame(t_session_done, false));
    }

    #[test]
    fn composer_focus_halo_matches_app_values_and_fades_monotonically() {
        let dark = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let mut light_settings = crate::config::AppearanceSettings::default();
        light_settings.theme = crate::config::SurfaceTheme::PaperLight;
        let light = OledPalette::from_appearance(&light_settings);

        for (palette, expected_alpha) in [(&dark, 0.18_f32), (&light, 0.14_f32)] {
            let unfocused = compute_composer_focus_visuals(palette, 0.0);
            assert_eq!(unfocused.halo_alpha, 0.0);
            assert_eq!(unfocused.halo_blur_px, 0.0);
            assert_eq!(unfocused.halo_spread_px, 0.0);

            let focused = compute_composer_focus_visuals(palette, 1.0);
            assert!((focused.halo_alpha - expected_alpha).abs() < 1e-6);
            assert!((focused.halo_blur_px - 7.0).abs() < 1e-6);
            assert!((focused.halo_spread_px - 1.0).abs() < 1e-6);

            let mut prev_alpha = unfocused.halo_alpha;
            let mut prev_blur = unfocused.halo_blur_px;
            let mut prev_spread = unfocused.halo_spread_px;
            for step in 1..=10 {
                let t = step as f32 / 10.0;
                let v = compute_composer_focus_visuals(palette, t);
                assert!(v.halo_alpha > prev_alpha);
                assert!(v.halo_blur_px > prev_blur);
                assert!(v.halo_spread_px > prev_spread);
                prev_alpha = v.halo_alpha;
                prev_blur = v.halo_blur_px;
                prev_spread = v.halo_spread_px;
            }
        }
    }
}
