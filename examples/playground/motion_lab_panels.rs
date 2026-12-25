//! Right-side tabbed workspace panel (Inspector, Browser, Terminal) for full-window Motion Lab.
//!
//! Purely local in-memory demo content:
//! - No network requests, no webview/browser launch, no PTY or subprocess execution.
//! - Smoothly slides from the right edge in Fluid mode with interruptible close/reverse continuity.
//! - Responsive placement: docks alongside the workspace on wide viewports (clamping workspace
//!   columns so the composer never overflows) and switches to a right-anchored overlay with a
//!   click-to-dismiss occluding backdrop on narrow/constrained viewports.
//! - Polished finite loading transitions (brief skeleton shimmer -> content reveal) on panel open,
//!   tab switch, and Refresh.
//! - Instant zero-frame settlement in Crisp mode and under reduced motion, with zero idle loops.

use std::time::Instant;

use gpui_kit::{
    AnyElement, BoxShadow, ClickEvent, Context, Div, ElementId, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Rgba, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Transformation, Window,
    component::{StyledExt as _, scroll::ScrollableElement as _, tooltip::Tooltip},
    div, point, prelude::FluentBuilder as _, px, rgba, size, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{BadgeTone, kbd_chip, status_badge, surface_card};

use super::floating::{self, FloatingPaneSide, FloatingSheetGeometry, ShellLayoutMode};
use super::{
    HighlightRect, MeasuredListBounds, NARROW_BREAKPOINT_PX, SHELL_CONTROL_HOVER_IN_FLUID_MS,
    SHELL_CONTROL_HOVER_OUT_FLUID_MS, SHELL_CONTROL_PRESS_IN_FLUID_MS,
    SHELL_CONTROL_PRESS_OUT_FLUID_MS, SHELL_SESSION_SELECT_FLUID_MS, SampleSession, ScalarTrack,
    ShellFrameGeometry, ShellMotionMode, SidebarTrack, SlidingHighlightTrack,
    bounds_capture_canvas, compute_shell_control_visuals, fluid_sidebar_ease, lerp_rgba,
    render_sliding_highlight,
};

pub(super) const RIGHT_PANEL_LOAD_SKELETON_MS: f32 = 360.0;
pub(super) const RIGHT_PANEL_CONTENT_REVEAL_MS: f32 = 180.0;
pub(super) const RIGHT_PANEL_TOTAL_LOAD_MS: f32 =
    RIGHT_PANEL_LOAD_SKELETON_MS + RIGHT_PANEL_CONTENT_REVEAL_MS;
pub(super) const RIGHT_PANEL_REVEAL_SLIDE_Y_PX: f32 = 6.0;

pub(super) const RIGHT_PANEL_DESKTOP_W_PX: f32 = 360.0;
pub(super) const RIGHT_PANEL_MIN_DOCKED_W_PX: f32 = 300.0;
pub(super) const RIGHT_PANEL_MIN_CENTER_W_PX: f32 = 380.0;
pub(super) const RIGHT_PANEL_OVERLAY_BACKDROP_ALPHA: f32 = 0.48;

const RIGHT_PANEL_CONTROL_COUNT: usize = 9;
const MAX_DEMO_TERMINAL_ENTRIES: usize = 24;

pub(super) const INSPECTOR_PREVIEW_SYNC_FLUID_MS: f32 = 210.0;
pub(super) const INSPECTOR_REVEAL_CARD_SLOTS: usize = 4;
const INSPECTOR_REVEAL_CARD_STAGGER: f32 = 0.12;
const INSPECTOR_FILE_COUNT: usize = DEMO_INSPECTOR_FILES.len();

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum RightPanelTab {
    #[default]
    Inspector,
    Browser,
    Terminal,
}

impl RightPanelTab {
    pub(super) const ALL: [Self; 3] = [Self::Inspector, Self::Browser, Self::Terminal];

    pub(super) const fn index(self) -> usize {
        match self {
            Self::Inspector => 0,
            Self::Browser => 1,
            Self::Terminal => 2,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Inspector => "Inspector",
            Self::Browser => "Browser",
            Self::Terminal => "Terminal",
        }
    }

    pub(super) const fn icon_path(self) -> &'static str {
        match self {
            Self::Inspector => "icons/files.svg",
            Self::Browser => "icons/browser.svg",
            Self::Terminal => "icons/terminal.svg",
        }
    }

    pub(super) const fn subtitle(self) -> &'static str {
        match self {
            Self::Inspector => "Local workspace · read-only",
            Self::Browser => "Local static preview · offline",
            Self::Terminal => "Mock shell · no PTY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RightPanelControl {
    ToolbarTab(usize),
    ToolbarCompactToggle,
    PanelTab(usize),
    Refresh,
    Close,
}

impl RightPanelControl {
    const fn index(self) -> usize {
        match self {
            Self::ToolbarTab(i) => {
                if i < 3 {
                    i
                } else {
                    2
                }
            }
            Self::ToolbarCompactToggle => 3,
            Self::PanelTab(i) => 4 + if i < 3 { i } else { 2 },
            Self::Refresh => 7,
            Self::Close => 8,
        }
    }

    const ALL_PANEL_INTERNAL: [Self; 5] = [
        Self::PanelTab(0),
        Self::PanelTab(1),
        Self::PanelTab(2),
        Self::Refresh,
        Self::Close,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelContentPhase {
    Skeleton,
    Revealing,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PanelLoadingVisuals {
    pub(super) phase: PanelContentPhase,
    pub(super) animating: bool,
    pub(super) shimmer_t: f32,
    pub(super) content_opacity: f32,
    pub(super) content_offset_y_px: f32,
}

impl PanelLoadingVisuals {
    pub(super) const fn ready() -> Self {
        Self {
            phase: PanelContentPhase::Ready,
            animating: false,
            shimmer_t: 0.0,
            content_opacity: 1.0,
            content_offset_y_px: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct InspectorCardSettle {
    /// Coordinated card settle progress (`0.0` at reveal start -> `1.0` settled).
    #[allow(dead_code)]
    pub(super) progress: f32,
    /// Card surface background settling gently from lifted contrast to `p.bg_1`.
    pub(super) bg_color: Rgba,
    /// Card border color settling gently from emphasized `p.line_strong` to `p.line`.
    pub(super) border_color: Rgba,
    /// Subtle depth shadow alpha (`0.0` once settled).
    pub(super) shadow_alpha: f32,
    /// Subtle depth shadow vertical offset in px (`0.0` once settled).
    pub(super) shadow_offset_y_px: f32,
    /// Subtle depth shadow blur radius in px (`0.0` once settled).
    pub(super) shadow_blur_px: f32,
}

impl InspectorCardSettle {
    pub(super) fn settled(p: &OledPalette) -> Self {
        Self {
            progress: 1.0,
            bg_color: p.bg_1,
            border_color: p.line,
            shadow_alpha: 0.0,
            shadow_offset_y_px: 0.0,
            shadow_blur_px: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct InspectorFileRowVisuals {
    pub(super) bg_color: Rgba,
    pub(super) border_color: Rgba,
    pub(super) icon_color: Rgba,
    pub(super) label_color: Rgba,
}

pub(super) fn compute_inspector_file_row_visuals(
    p: &OledPalette,
    selected_ink: Rgba,
    select_t: f32,
    hover_t: f32,
) -> InspectorFileRowVisuals {
    let s = select_t.clamp(0.0, 1.0);
    let h = hover_t.clamp(0.0, 1.0);
    let transparent = rgba(0x00000000);

    // Per-row fill/border are hover-only (transparent at rest); the shared sliding highlight
    // behind the rows carries the selected fill, border, and left accent bar.
    let hover_weight = h * (1.0 - s);
    let bg_color = lerp_rgba(transparent, p.hover, hover_weight);
    let border_color = lerp_rgba(transparent, p.line, hover_weight * 0.75);

    let unselected_icon = lerp_rgba(p.ink_3, p.ink_2, h);
    let icon_color = lerp_rgba(unselected_icon, selected_ink, s);

    let label_color = lerp_rgba(p.ink_1, selected_ink, s);

    InspectorFileRowVisuals {
        bg_color,
        border_color,
        icon_color,
        label_color,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct InspectorPreviewHeaderVisuals {
    pub(super) bg_color: Rgba,
    pub(super) border_color: Rgba,
    pub(super) title_color: Rgba,
}

pub(super) fn compute_inspector_preview_header_visuals(
    p: &OledPalette,
    selected_ink: Rgba,
    accent_t: f32,
) -> InspectorPreviewHeaderVisuals {
    let t = accent_t.clamp(0.0, 1.0);
    InspectorPreviewHeaderVisuals {
        bg_color: lerp_rgba(p.bg_2, p.signal_soft, t * 0.55),
        border_color: lerp_rgba(p.line, p.signal, t * 0.45),
        title_color: lerp_rgba(p.ink_2, selected_ink, t * 0.65),
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RightPanelGeometry {
    pub(super) progress: f32,
    pub(super) visible: bool,
    pub(super) interactive: bool,
    pub(super) is_overlay: bool,
    /// Fixed inner width so panel content never re-wraps or squishes mid-slide.
    pub(super) content_w_px: f32,
    /// Visible outer clip width (`0.0..=content_w_px`).
    pub(super) clip_w_px: f32,
    /// Width taken from the docked workspace row (`0.0` when overlay or closed).
    pub(super) docked_w_px: f32,
    /// Backdrop opacity when rendered as an overlay (`0.0` when docked).
    pub(super) backdrop_opacity: f32,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellEscapeWithPanelOutcome {
    DismissCommandPalette,
    DismissAgentSetup,
    DismissModelPopover,
    CloseRightPanel,
    CloseNarrowSidebar,
    ExitLab,
}

/// Pure Escape precedence helper reflecting full-window Motion Lab routing:
/// Command Palette -> Agent Setup -> Model Popover -> Right Panel -> Narrow Sidebar -> Exit Lab.
#[allow(dead_code)]
pub(super) fn resolve_shell_escape_with_right_panel(
    command_palette_open: bool,
    agent_setup_open: bool,
    model_popover_open: bool,
    right_panel_open: bool,
    is_narrow: bool,
    sidebar_open: bool,
) -> ShellEscapeWithPanelOutcome {
    if command_palette_open {
        ShellEscapeWithPanelOutcome::DismissCommandPalette
    } else if agent_setup_open {
        ShellEscapeWithPanelOutcome::DismissAgentSetup
    } else if model_popover_open {
        ShellEscapeWithPanelOutcome::DismissModelPopover
    } else if right_panel_open {
        ShellEscapeWithPanelOutcome::CloseRightPanel
    } else if is_narrow && sidebar_open {
        ShellEscapeWithPanelOutcome::CloseNarrowSidebar
    } else {
        ShellEscapeWithPanelOutcome::ExitLab
    }
}

/// Adjusts center workspace column widths when the right panel is docked so neither the
/// transcript nor the bottom composer ever overflows or clips mid-slide or when settled open.
/// Leaves `ShellFrameGeometry` untouched when the right panel is closed or rendered as an overlay.
pub(super) fn adjust_workspace_geometry_for_right_panel(
    mut geom: ShellFrameGeometry,
    panel: RightPanelGeometry,
) -> ShellFrameGeometry {
    if panel.docked_w_px <= 0.0 {
        return geom;
    }
    let center_w = (geom.remaining_panel_w - panel.docked_w_px).max(0.0);
    let usable_w = (center_w - 2.0 * geom.content_pad_x).max(0.0);
    geom.remaining_panel_w = center_w;
    geom.chat_column_w = geom.chat_column_w.min(usable_w);
    geom.composer_w = geom.composer_w.min(usable_w);
    geom.chat_center_x = geom.sidebar_docked_w + center_w * 0.5;
    geom
}

#[derive(Clone, Copy)]
struct DemoInspectorFile {
    path: &'static str,
    status: &'static str,
    added: usize,
    removed: usize,
    preview_lines: &'static [&'static str],
}

const DEMO_INSPECTOR_FILES: [DemoInspectorFile; 4] = [
    DemoInspectorFile {
        path: "examples/playground/motion_lab_panels.rs",
        status: "Added",
        added: 412,
        removed: 0,
        preview_lines: &[
            "+ let clip_w = content_w * progress;",
            "+ let is_overlay = !can_dock;",
            "+ // Brief finite skeleton -> reveal settle",
            "+ if mode == Crisp || reduced { Ready }",
        ],
    },
    DemoInspectorFile {
        path: "examples/playground/motion_lab.rs",
        status: "Modified",
        added: 28,
        removed: 2,
        preview_lines: &[
            "  let geom = compute_shell_geometry(...);",
            "+ let right_panel_geom = lab.right_panel.compute_geometry(...);",
            "+ let geom = adjust_workspace_geometry_for_right_panel(geom, right_panel_geom);",
            "  // Top bar trigger placed right before Exit",
        ],
    },
    DemoInspectorFile {
        path: "src/ui/layout.rs",
        status: "Reference",
        added: 0,
        removed: 0,
        preview_lines: &[
            "  pub const MIN_TRANSCRIPT_WIDTH_PX: f32 = 480.0;",
            "  pub const COMPACT_SESSIONS_DOCK_MIN_WIDTH_PX: f32 = 700.0;",
            "  pub const WIDE_BOTH_PANES_MIN_WIDTH_PX: f32 = 952.0;",
        ],
    },
    DemoInspectorFile {
        path: "src/ui/palette.rs",
        status: "Reference",
        added: 0,
        removed: 0,
        preview_lines: &[
            "  // Theme-aware tokens shared across dark & light presets",
            "  bg_0, bg_1, bg_2, hover, line, line_strong",
            "  signal, signal_soft, diff_add_fg, diff_del_fg",
        ],
    },
];

#[derive(Clone, Copy)]
struct DemoBrowserRoute {
    url: &'static str,
    short_label: &'static str,
    title: &'static str,
    subtitle: &'static str,
    status: &'static str,
}

const DEMO_BROWSER_ROUTES: [DemoBrowserRoute; 3] = [
    DemoBrowserRoute {
        url: "http://localhost:3000/workspace",
        short_label: "Workspace",
        title: "Mu Local Workspace Preview",
        subtitle: "Static in-memory snapshot · zero network sockets",
        status: "200 LOCAL",
    },
    DemoBrowserRoute {
        url: "http://localhost:3000/tokens",
        short_label: "Tokens",
        title: "Surface & Contrast Token Sheet",
        subtitle: "Live theme palette bindings from OledPalette",
        status: "200 LOCAL",
    },
    DemoBrowserRoute {
        url: "http://localhost:3000/motion-spec",
        short_label: "Motion Spec",
        title: "Right-Panel Choreography Spec",
        subtitle: "500ms cubic-bezier(0.30, 0.18, 0.32, 1) slide, finite skeleton shimmer, zero idle loops",
        status: "200 LOCAL",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DemoTerminalEntry {
    pub(super) command: String,
    pub(super) lines: Vec<String>,
    pub(super) ok: bool,
}

fn initial_terminal_entries() -> Vec<DemoTerminalEntry> {
    vec![
        DemoTerminalEntry {
            command: "git status --short".into(),
            lines: vec![
                " M examples/playground/motion_lab.rs".into(),
                "?? examples/playground/motion_lab_panels.rs".into(),
                "   local sandbox · read-only preview".into(),
            ],
            ok: true,
        },
        DemoTerminalEntry {
            command: "mu motion-lab --inspect-panels".into(),
            lines: vec![
                "panel.slide: 500ms open / 500ms close (cubic-bezier 0.30,0.18,0.32,1)".into(),
                "panel.load:  360ms skeleton -> 180ms reveal (instant in Crisp/reduced)".into(),
                "idle.frames: 0 when settled".into(),
            ],
            ok: true,
        },
    ]
}

#[derive(Clone)]
pub(super) struct RightPanelState {
    pub(super) open: bool,
    pub(super) active_tab: RightPanelTab,
    pub(super) slide_track: SidebarTrack,
    pub(super) load_started_at: Option<Instant>,
    pub(super) load_generation: u64,
    control_hover: [ScalarTrack; RIGHT_PANEL_CONTROL_COUNT],
    control_press: [ScalarTrack; RIGHT_PANEL_CONTROL_COUNT],
    inspector_file_select: [ScalarTrack; INSPECTOR_FILE_COUNT],
    inspector_file_hover: [ScalarTrack; INSPECTOR_FILE_COUNT],
    pub(super) inspector_file_highlight: std::cell::Cell<SlidingHighlightTrack>,
    pub(super) inspector_file_bounds: MeasuredListBounds<INSPECTOR_FILE_COUNT>,
    inspector_preview_accent: ScalarTrack,
    scroll_handles: [ScrollHandle; 3],
    pub(super) selected_inspector_file: usize,
    pub(super) active_browser_route: usize,
    pub(super) browser_compact_preview: bool,
    pub(super) terminal_entries: Vec<DemoTerminalEntry>,
}

impl Default for RightPanelState {
    fn default() -> Self {
        Self {
            open: false,
            active_tab: RightPanelTab::Inspector,
            slide_track: SidebarTrack::settled(false, ShellMotionMode::Fluid),
            load_started_at: None,
            load_generation: 0,
            control_hover: [ScalarTrack::default(); RIGHT_PANEL_CONTROL_COUNT],
            control_press: [ScalarTrack::default(); RIGHT_PANEL_CONTROL_COUNT],
            inspector_file_select: Self::settled_inspector_file_select(0),
            inspector_file_hover: [ScalarTrack::default(); INSPECTOR_FILE_COUNT],
            inspector_file_highlight: std::cell::Cell::new(SlidingHighlightTrack::default()),
            inspector_file_bounds: MeasuredListBounds::default(),
            inspector_preview_accent: ScalarTrack::settled(0.0),
            scroll_handles: [ScrollHandle::new(), ScrollHandle::new(), ScrollHandle::new()],
            selected_inspector_file: 0,
            active_browser_route: 0,
            browser_compact_preview: false,
            terminal_entries: initial_terminal_entries(),
        }
    }
}

impl RightPanelState {
    fn settled_inspector_file_select(selected_idx: usize) -> [ScalarTrack; INSPECTOR_FILE_COUNT] {
        let clamped = selected_idx.min(INSPECTOR_FILE_COUNT - 1);
        std::array::from_fn(|i| ScalarTrack::settled(if i == clamped { 1.0 } else { 0.0 }))
    }

    pub(super) fn open_tab(
        &mut self,
        tab: RightPanelTab,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        if self.active_tab != tab {
            for track in &mut self.inspector_file_hover {
                track.reset();
            }
        }
        self.active_tab = tab;
        self.open = true;
        self.slide_track.set_open(true, now, mode, reduced);
        self.trigger_load(now, mode, reduced);
    }

    pub(super) fn toggle_tab(
        &mut self,
        tab: RightPanelTab,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        if self.open && self.active_tab == tab {
            self.close(now, mode, reduced);
        } else {
            self.open_tab(tab, now, mode, reduced);
        }
    }

    pub(super) fn toggle_open(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        if self.open {
            self.close(now, mode, reduced);
        } else {
            self.open_tab(self.active_tab, now, mode, reduced);
        }
    }

    pub(super) fn select_tab(
        &mut self,
        tab: RightPanelTab,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if self.open && self.active_tab == tab {
            return false;
        }
        self.open_tab(tab, now, mode, reduced);
        true
    }

    pub(super) fn close(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        self.load_started_at = None;
        for ctrl in RightPanelControl::ALL_PANEL_INTERNAL {
            self.set_control_hover(ctrl, false, now, mode, reduced);
        }
        for track in &mut self.inspector_file_hover {
            track.reset();
        }
        for track in &mut self.inspector_file_select {
            track.snap_to_target();
        }
        let mut highlight = self.inspector_file_highlight.get();
        highlight.snap_to_target();
        self.inspector_file_highlight.set(highlight);
        self.inspector_preview_accent.snap_to(0.0);
        self.slide_track.set_open(false, now, mode, reduced);
        true
    }

    pub(super) fn refresh(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if !self.open {
            return false;
        }
        self.trigger_load(now, mode, reduced);
        true
    }

    fn trigger_load(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        self.load_generation = self.load_generation.wrapping_add(1);
        for track in &mut self.inspector_file_select {
            track.snap_to_target();
        }
        let mut highlight = self.inspector_file_highlight.get();
        highlight.snap_to_target();
        self.inspector_file_highlight.set(highlight);
        self.inspector_preview_accent.snap_to(0.0);
        if mode == ShellMotionMode::Fluid && !reduced {
            self.load_started_at = Some(now);
        } else {
            self.load_started_at = None;
        }
    }

    pub(super) fn select_inspector_file(
        &mut self,
        idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let clamped = idx.min(INSPECTOR_FILE_COUNT - 1);
        let prev_idx = self.selected_inspector_file;
        if clamped == prev_idx {
            return false;
        }
        self.selected_inspector_file = clamped;
        let fluid_motion = mode == ShellMotionMode::Fluid && !reduced;
        let select_ms = if fluid_motion {
            SHELL_SESSION_SELECT_FLUID_MS
        } else {
            0.0
        };
        for (i, track) in self.inspector_file_select.iter_mut().enumerate() {
            let target = if i == clamped { 1.0 } else { 0.0 };
            track.set(target, now, select_ms, reduced);
        }
        let mut highlight = self.inspector_file_highlight.get();
        if !highlight.has_target() {
            if let Some(prev_rect) = self.inspector_file_bounds.row_rect(prev_idx) {
                highlight.snap_to(prev_rect);
            }
        }
        if let Some(next_rect) = self.inspector_file_bounds.row_rect(clamped) {
            highlight.move_to(next_rect, now, select_ms, reduced);
        }
        self.inspector_file_highlight.set(highlight);
        if fluid_motion {
            self.inspector_preview_accent.restart(
                1.0,
                0.0,
                now,
                INSPECTOR_PREVIEW_SYNC_FLUID_MS,
                false,
            );
        } else {
            self.inspector_preview_accent.snap_to(0.0);
        }
        true
    }

    pub(super) fn sample_inspector_file_highlight(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> Option<HighlightRect> {
        let active_idx = self.selected_inspector_file.min(INSPECTOR_FILE_COUNT - 1);
        let snap = mode != ShellMotionMode::Fluid || reduced;
        let mut track = self.inspector_file_highlight.get();
        if let Some(measured) = self.inspector_file_bounds.row_rect(active_idx) {
            track.sync_measured_target(measured, now, snap);
            self.inspector_file_highlight.set(track);
        }
        track.sample(now, snap)
    }

    pub(super) fn set_inspector_file_hover(
        &mut self,
        idx: usize,
        hovered: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if idx >= INSPECTOR_FILE_COUNT {
            return false;
        }
        let target = if hovered { 1.0 } else { 0.0 };
        let ms = if mode == ShellMotionMode::Fluid {
            if hovered {
                SHELL_CONTROL_HOVER_IN_FLUID_MS
            } else {
                SHELL_CONTROL_HOVER_OUT_FLUID_MS
            }
        } else {
            0.0
        };
        if (self.inspector_file_hover[idx].target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.inspector_file_hover[idx].is_animating(now, reduced))
        {
            self.inspector_file_hover[idx].set(target, now, ms, reduced);
            true
        } else {
            false
        }
    }

    pub(super) fn sample_inspector_file_state(
        &self,
        idx: usize,
        now: Instant,
        reduced: bool,
    ) -> (f32, f32) {
        let clamped = idx.min(INSPECTOR_FILE_COUNT - 1);
        (
            self.inspector_file_select[clamped]
                .sample(now, reduced)
                .clamp(0.0, 1.0),
            self.inspector_file_hover[clamped]
                .sample(now, reduced)
                .clamp(0.0, 1.0),
        )
    }

    pub(super) fn sample_inspector_preview_accent(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode != ShellMotionMode::Fluid || reduced {
            return 0.0;
        }
        self.inspector_preview_accent
            .sample(now, reduced)
            .clamp(0.0, 1.0)
    }

    pub(super) fn sample_inspector_card_settle(
        &self,
        p: &OledPalette,
        card_idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> InspectorCardSettle {
        if !self.open || mode == ShellMotionMode::Crisp || reduced {
            return InspectorCardSettle::settled(p);
        }
        let Some(start) = self.load_started_at else {
            return InspectorCardSettle::settled(p);
        };
        let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
        if elapsed_ms >= RIGHT_PANEL_TOTAL_LOAD_MS {
            return InspectorCardSettle::settled(p);
        }
        let raw_t = ((elapsed_ms - RIGHT_PANEL_LOAD_SKELETON_MS) / RIGHT_PANEL_CONTENT_REVEAL_MS)
            .clamp(0.0, 1.0);
        let slot = card_idx.min(INSPECTOR_REVEAL_CARD_SLOTS - 1) as f32;
        let stagger_start = slot * INSPECTOR_REVEAL_CARD_STAGGER;
        let span = 1.0 - (INSPECTOR_REVEAL_CARD_SLOTS - 1) as f32 * INSPECTOR_REVEAL_CARD_STAGGER;
        let local_t = ((raw_t - stagger_start) / span).clamp(0.0, 1.0);
        let progress = fluid_sidebar_ease(local_t).clamp(0.0, 1.0);
        let energy = 1.0 - progress;
        if energy <= 0.005 {
            return InspectorCardSettle::settled(p);
        }
        let max_shadow_alpha = if p.is_light { 0.07 } else { 0.20 };
        InspectorCardSettle {
            progress,
            bg_color: lerp_rgba(p.bg_1, p.bg_2, energy * 0.42),
            border_color: lerp_rgba(p.line, p.line_strong, energy * 0.72),
            shadow_alpha: max_shadow_alpha * energy,
            shadow_offset_y_px: 1.0 + 1.5 * energy,
            shadow_blur_px: 4.0 + 6.0 * energy,
        }
    }

    pub(super) fn select_browser_route(
        &mut self,
        idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let clamped = idx.min(DEMO_BROWSER_ROUTES.len() - 1);
        if clamped == self.active_browser_route {
            return false;
        }
        self.active_browser_route = clamped;
        if self.open && self.active_tab == RightPanelTab::Browser {
            self.trigger_load(now, mode, reduced);
        }
        true
    }

    pub(super) fn toggle_browser_compact_preview(&mut self) {
        self.browser_compact_preview = !self.browser_compact_preview;
    }

    pub(super) fn run_demo_terminal_command(
        &mut self,
        cmd: &str,
        session_branch: &str,
        model_name: &str,
        mode: ShellMotionMode,
    ) {
        match cmd {
            "clear" => {
                self.terminal_entries.clear();
                self.terminal_entries.push(DemoTerminalEntry {
                    command: "clear".into(),
                    lines: vec!["mock terminal buffer cleared · no PTY active".into()],
                    ok: true,
                });
                return;
            }
            "git status" => {
                self.terminal_entries.push(DemoTerminalEntry {
                    command: "git status --short".into(),
                    lines: vec![
                        format!("On branch {session_branch} (local mock)"),
                        " M examples/playground/motion_lab.rs".into(),
                        "?? examples/playground/motion_lab_panels.rs".into(),
                    ],
                    ok: true,
                });
            }
            "motion stats" => {
                self.terminal_entries.push(DemoTerminalEntry {
                    command: "mu motion-lab --stats".into(),
                    lines: vec![
                        format!("mode: {} · active model: {model_name}", mode.label()),
                        format!("panel.loads: #{} · idle loops: 0", self.load_generation),
                        "easing: cubic-bezier(0.30, 0.18, 0.32, 1) · zero overshoot".into(),
                    ],
                    ok: true,
                });
            }
            "check tokens" => {
                self.terminal_entries.push(DemoTerminalEntry {
                    command: "mu palette --verify-contrast".into(),
                    lines: vec![
                        "bg_0 / bg_1 / bg_2 hierarchy: OK".into(),
                        "accent pill WCAG AA >= 4.5:1: PASS".into(),
                        "network: disabled · sandbox: local-only".into(),
                    ],
                    ok: true,
                });
            }
            other => {
                self.terminal_entries.push(DemoTerminalEntry {
                    command: other.to_string(),
                    lines: vec!["simulated local output · no host shell invoked".into()],
                    ok: true,
                });
            }
        }
        if self.terminal_entries.len() > MAX_DEMO_TERMINAL_ENTRIES {
            let excess = self.terminal_entries.len() - MAX_DEMO_TERMINAL_ENTRIES;
            self.terminal_entries.drain(0..excess);
        }
    }

    pub(super) fn sample_loading_visuals(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> PanelLoadingVisuals {
        if !self.open || mode == ShellMotionMode::Crisp || reduced {
            return PanelLoadingVisuals::ready();
        }
        let Some(start) = self.load_started_at else {
            return PanelLoadingVisuals::ready();
        };
        let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
        if elapsed_ms < RIGHT_PANEL_LOAD_SKELETON_MS {
            let shimmer_t = (elapsed_ms / RIGHT_PANEL_LOAD_SKELETON_MS).clamp(0.0, 1.0);
            PanelLoadingVisuals {
                phase: PanelContentPhase::Skeleton,
                animating: true,
                shimmer_t,
                content_opacity: 0.0,
                content_offset_y_px: RIGHT_PANEL_REVEAL_SLIDE_Y_PX,
            }
        } else if elapsed_ms < RIGHT_PANEL_TOTAL_LOAD_MS {
            let raw_t = ((elapsed_ms - RIGHT_PANEL_LOAD_SKELETON_MS)
                / RIGHT_PANEL_CONTENT_REVEAL_MS)
                .clamp(0.0, 1.0);
            let eased = fluid_sidebar_ease(raw_t);
            PanelLoadingVisuals {
                phase: PanelContentPhase::Revealing,
                animating: true,
                shimmer_t: 1.0,
                content_opacity: eased,
                content_offset_y_px: RIGHT_PANEL_REVEAL_SLIDE_Y_PX * (1.0 - eased),
            }
        } else {
            PanelLoadingVisuals::ready()
        }
    }

    pub(super) fn compute_geometry(
        &self,
        viewport_w: f32,
        base_geom: ShellFrameGeometry,
        sidebar_open: bool,
        now: Instant,
        _mode: ShellMotionMode,
        reduced: bool,
    ) -> RightPanelGeometry {
        let vw = if viewport_w.is_finite() {
            viewport_w.max(320.0)
        } else {
            1160.0
        };
        let progress = self.slide_track.sample(now, reduced).clamp(0.0, 1.0);
        let animating = self.slide_track.is_animating(now, reduced);
        let visible = self.open || (animating && progress > 0.001) || progress > 0.001;
        let interactive = self.open;

        let desired_docked_w = if vw >= 1200.0 {
            RIGHT_PANEL_DESKTOP_W_PX
        } else {
            (vw * 0.30).clamp(RIGHT_PANEL_MIN_DOCKED_W_PX, RIGHT_PANEL_DESKTOP_W_PX)
        };
        let sidebar_reserved_w = if base_geom.is_narrow || !sidebar_open {
            0.0
        } else {
            base_geom.rail_content_w
        };
        let can_dock = !base_geom.is_narrow
            && (vw - sidebar_reserved_w - desired_docked_w) >= RIGHT_PANEL_MIN_CENTER_W_PX;
        let is_overlay = !can_dock;

        let content_w_px = if is_overlay {
            (vw - 44.0).clamp(240.0, RIGHT_PANEL_DESKTOP_W_PX).min(vw)
        } else {
            desired_docked_w
        };
        let clip_w_px = content_w_px * progress;
        let docked_w_px = if is_overlay { 0.0 } else { clip_w_px };
        let backdrop_opacity = if is_overlay {
            RIGHT_PANEL_OVERLAY_BACKDROP_ALPHA * progress
        } else {
            0.0
        };

        RightPanelGeometry {
            progress,
            visible,
            interactive,
            is_overlay,
            content_w_px,
            clip_w_px,
            docked_w_px,
            backdrop_opacity,
        }
    }

    pub(super) fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if reduced {
            return false;
        }
        let slide_moving = self.slide_track.is_animating(now, reduced);
        if mode == ShellMotionMode::Crisp {
            return slide_moving;
        }
        let loading_moving = self.open
            && self.load_started_at.is_some_and(|start| {
                now.saturating_duration_since(start).as_secs_f32() * 1000.0
                    < RIGHT_PANEL_TOTAL_LOAD_MS
            });
        let controls_moving = self
            .control_hover
            .iter()
            .chain(&self.control_press)
            .any(|track| track.is_animating(now, reduced));
        let inspector_moving = self.open
            && self.active_tab == RightPanelTab::Inspector
            && (self.inspector_preview_accent.is_animating(now, reduced)
                || self.inspector_file_highlight.get().is_animating(now, reduced)
                || self
                    .inspector_file_select
                    .iter()
                    .chain(&self.inspector_file_hover)
                    .any(|track| track.is_animating(now, reduced)));
        slide_moving || loading_moving || controls_moving || inspector_moving
    }

    pub(super) fn sample_control(
        &self,
        control: RightPanelControl,
        now: Instant,
        reduced: bool,
    ) -> (f32, f32) {
        let idx = control.index();
        (
            self.control_hover[idx].sample(now, reduced),
            self.control_press[idx].sample(now, reduced),
        )
    }

    pub(super) fn set_control_hover(
        &mut self,
        control: RightPanelControl,
        hovered: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let idx = control.index();
        let target = if hovered { 1.0 } else { 0.0 };
        let ms = if mode == ShellMotionMode::Fluid {
            if hovered {
                SHELL_CONTROL_HOVER_IN_FLUID_MS
            } else {
                SHELL_CONTROL_HOVER_OUT_FLUID_MS
            }
        } else {
            0.0
        };
        let mut changed = false;
        if (self.control_hover[idx].target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.control_hover[idx].is_animating(now, reduced))
        {
            self.control_hover[idx].set(target, now, ms, reduced);
            changed = true;
        }
        if !hovered && self.set_control_press(control, false, now, mode, reduced) {
            changed = true;
        }
        changed
    }

    pub(super) fn set_control_press(
        &mut self,
        control: RightPanelControl,
        pressed: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let idx = control.index();
        let target = if pressed { 1.0 } else { 0.0 };
        let ms = if mode == ShellMotionMode::Fluid {
            if pressed {
                SHELL_CONTROL_PRESS_IN_FLUID_MS
            } else {
                SHELL_CONTROL_PRESS_OUT_FLUID_MS
            }
        } else {
            0.0
        };
        if (self.control_press[idx].target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.control_press[idx].is_animating(now, reduced))
        {
            self.control_press[idx].set(target, now, ms, reduced);
            true
        } else {
            false
        }
    }

    pub(super) fn on_mode_change(&mut self, mode: ShellMotionMode, now: Instant, reduced: bool) {
        self.slide_track.set_mode(mode, now, reduced);
        if mode == ShellMotionMode::Crisp || reduced {
            self.load_started_at = None;
            for track in &mut self.control_hover {
                track.snap_to_target();
            }
            for track in &mut self.control_press {
                track.reset();
            }
            for track in &mut self.inspector_file_hover {
                track.snap_to_target();
            }
            for track in &mut self.inspector_file_select {
                track.snap_to_target();
            }
            let mut highlight = self.inspector_file_highlight.get();
            highlight.snap_to_target();
            self.inspector_file_highlight.set(highlight);
            self.inspector_preview_accent.snap_to(0.0);
        }
    }

    pub(super) fn clear_control_states(&mut self) {
        for track in &mut self.control_hover {
            track.reset();
        }
        for track in &mut self.control_press {
            track.reset();
        }
        for track in &mut self.inspector_file_hover {
            track.reset();
        }
    }

    pub(super) fn reset(&mut self) {
        self.open = false;
        self.slide_track = SidebarTrack::settled(false, ShellMotionMode::Fluid);
        self.load_started_at = None;
        self.inspector_file_select =
            Self::settled_inspector_file_select(self.selected_inspector_file);
        let mut highlight = self.inspector_file_highlight.get();
        highlight.snap_to_target();
        self.inspector_file_highlight.set(highlight);
        self.inspector_preview_accent.snap_to(0.0);
        self.clear_control_states();
    }
}

fn skeleton_bar_color(p: &OledPalette, shimmer_t: f32, band_idx: usize) -> Rgba {
    let phase =
        (shimmer_t * std::f32::consts::PI * 2.0 - band_idx as f32 * 0.45).sin() * 0.5 + 0.5;
    lerp_rgba(p.bg_2, p.hover, 0.25 + 0.55 * phase)
}

fn skeleton_bar(p: &OledPalette, shimmer_t: f32, band_idx: usize, w_px: f32, h_px: f32) -> Div {
    div()
        .w(px(w_px))
        .max_w_full()
        .h(px(h_px))
        .rounded(px(4.))
        .bg(skeleton_bar_color(p, shimmer_t, band_idx))
}

fn half_card(p: &OledPalette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .rounded(px(8.))
        .bg(p.bg_1)
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
        .flex()
        .flex_col()
}

fn apply_inspector_card_settle(card: Div, p: &OledPalette, settle: InspectorCardSettle) -> Div {
    let mut shadow_color = if p.is_light {
        rgba(0x121216ff)
    } else {
        rgba(0x000000ff)
    };
    shadow_color.a = settle.shadow_alpha;
    card.bg(settle.bg_color)
        .border_color(settle.border_color)
        .when(settle.shadow_alpha > 0.002, |d| {
            d.shadow(vec![BoxShadow {
                color: shadow_color.into(),
                offset: point(px(0.), px(settle.shadow_offset_y_px)),
                blur_radius: px(settle.shadow_blur_px),
                spread_radius: px(0.),
                inset: false,
            }])
        })
}

impl PlaygroundApp {
    fn attach_right_panel_control_hover_release(
        el: Stateful<Div>,
        control: RightPanelControl,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        el.on_hover(cx.listener(move |this, over: &bool, _, cx| {
            let reduced = this.state.motion_spec().is_reduced();
            let mode = this.motion_lab.shell_mode;
            if this
                .motion_lab
                .right_panel
                .set_control_hover(control, *over, Instant::now(), mode, reduced)
            {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                let mode = this.motion_lab.shell_mode;
                if this
                    .motion_lab
                    .right_panel
                    .set_control_press(control, false, Instant::now(), mode, reduced)
                {
                    cx.notify();
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                let reduced = this.state.motion_spec().is_reduced();
                let mode = this.motion_lab.shell_mode;
                if this
                    .motion_lab
                    .right_panel
                    .set_control_press(control, false, Instant::now(), mode, reduced)
                {
                    cx.notify();
                }
            }),
        )
    }

    pub(super) fn motion_lab_toggle_right_panel_tab(
        &mut self,
        tab: RightPanelTab,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        let will_open = !(self.motion_lab.right_panel.open
            && self.motion_lab.right_panel.active_tab == tab);
        if will_open {
            let vw: f32 = window.viewport_size().width.into();
            self.motion_lab.last_viewport_w.set(vw);
            self.motion_lab.last_opened_pane = FloatingPaneSide::RightPanel;
            let narrow_conflict = match self.motion_lab.layout_mode {
                ShellLayoutMode::Floating => !floating::floating_allows_both(vw),
                ShellLayoutMode::Current => vw < NARROW_BREAKPOINT_PX,
            };
            if narrow_conflict && self.motion_lab.sidebar_open {
                self.motion_lab.set_sidebar_open(false, now, reduced);
            }
        }
        self.motion_lab
            .right_panel
            .toggle_tab(tab, now, mode, reduced);
        cx.notify();
    }

    pub(super) fn motion_lab_toggle_right_panel_open(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if !self.motion_lab.right_panel.open {
            let vw: f32 = window.viewport_size().width.into();
            self.motion_lab.last_viewport_w.set(vw);
            self.motion_lab.last_opened_pane = FloatingPaneSide::RightPanel;
            let narrow_conflict = match self.motion_lab.layout_mode {
                ShellLayoutMode::Floating => !floating::floating_allows_both(vw),
                ShellLayoutMode::Current => vw < NARROW_BREAKPOINT_PX,
            };
            if narrow_conflict && self.motion_lab.sidebar_open {
                self.motion_lab.set_sidebar_open(false, now, reduced);
            }
        }
        self.motion_lab.right_panel.toggle_open(now, mode, reduced);
        cx.notify();
    }

    pub(super) fn motion_lab_select_right_panel_tab(
        &mut self,
        tab: RightPanelTab,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if self
            .motion_lab
            .right_panel
            .select_tab(tab, now, mode, reduced)
        {
            cx.notify();
        }
    }

    pub(super) fn motion_lab_close_right_panel(&mut self, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if self.motion_lab.right_panel.close(now, mode, reduced) {
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn motion_lab_refresh_right_panel(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if self.motion_lab.right_panel.refresh(now, mode, reduced) {
            cx.notify();
        }
    }

    /// Discoverable compact top-bar trigger placed immediately before `Exit`.
    /// Wide headers (`>= 860px`) show a compact 3-tab icon capsule for Inspector / Browser / Terminal;
    /// compact headers (`< 860px`) collapse cleanly to a single toggle button so the top bar never overflows.
    pub(super) fn render_right_panel_toolbar_trigger(
        &self,
        p: &OledPalette,
        geom: ShellFrameGeometry,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lab = &self.motion_lab;
        let panel = &lab.right_panel;
        let mode = lab.shell_mode;
        let selected_ink = accent_label_ink(p);

        if geom.compact_header {
            let ctrl = RightPanelControl::ToolbarCompactToggle;
            let (h, d) = panel.sample_control(ctrl, now, reduced);
            let base_bg = if panel.open { p.signal_soft } else { p.bg_0 };
            let hover_bg = if panel.open { p.signal_soft } else { p.hover };
            let vis = compute_shell_control_visuals(base_bg, hover_bg, h, d, mode, reduced);
            let border = if panel.open {
                p.signal
            } else {
                lerp_rgba(p.line, p.line_strong, h)
            };
            let icon_color = if panel.open {
                selected_ink
            } else {
                lerp_rgba(p.ink_2, p.ink_1, h)
            };
            let icon_path = if panel.open {
                panel.active_tab.icon_path()
            } else {
                "icons/tools.svg"
            };
            let tip = if panel.open {
                format!("Close {} panel (Esc)", panel.active_tab.label())
            } else {
                "Open Inspector / Browser / Terminal panel".to_string()
            };

            return Self::attach_right_panel_control_hover_release(
                div()
                    .id("motion-shell-right-panel-compact-trigger")
                    .flex_shrink_0()
                    .w(px(28.))
                    .h(px(26.))
                    .rounded(px(6.))
                    .bg(vis.bg_color)
                    .border_1()
                    .border_color(border)
                    .opacity(vis.button_opacity)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer(),
                ctrl,
                cx,
            )
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    this.motion_lab.right_panel.set_control_press(
                        RightPanelControl::ToolbarCompactToggle,
                        true,
                        Instant::now(),
                        mode,
                        reduced,
                    );
                    this.motion_lab_toggle_right_panel_open(window, cx);
                }),
            )
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.is_keyboard() {
                    this.motion_lab_toggle_right_panel_open(window, cx);
                }
            }))
            .child(
                svg()
                    .path(icon_path)
                    .size(px(13.5))
                    .text_color(icon_color)
                    .with_transformation(
                        Transformation::default()
                            .with_scaling(size(vis.icon_scale, vis.icon_scale))
                            .with_translation(point(px(0.), px(vis.icon_dy_px))),
                    ),
            )
            .into_any_element();
        }

        div()
            .id("motion-shell-right-panel-toolbar-group")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(p.bg_2)
            .border_1()
            .border_color(if panel.open { p.line_strong } else { p.line })
            .children(RightPanelTab::ALL.into_iter().enumerate().map(|(i, tab)| {
                let ctrl = RightPanelControl::ToolbarTab(i);
                let active = panel.open && panel.active_tab == tab;
                let (h, d) = panel.sample_control(ctrl, now, reduced);
                let base_bg = if active { p.signal_soft } else { p.bg_2 };
                let hover_bg = if active { p.signal_soft } else { p.hover };
                let vis = compute_shell_control_visuals(base_bg, hover_bg, h, d, mode, reduced);
                let icon_color = if active {
                    selected_ink
                } else {
                    lerp_rgba(p.ink_2, p.ink_1, h)
                };
                let tip = if active {
                    format!("Close {} panel", tab.label())
                } else {
                    format!("Open {} panel", tab.label())
                };

                Self::attach_right_panel_control_hover_release(
                    div()
                        .id(("motion-shell-right-panel-trigger", i))
                        .h(px(22.))
                        .px(px(7.))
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
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        let reduced = this.state.motion_spec().is_reduced();
                        let mode = this.motion_lab.shell_mode;
                        this.motion_lab.right_panel.set_control_press(
                            ctrl,
                            true,
                            Instant::now(),
                            mode,
                            reduced,
                        );
                        this.motion_lab_toggle_right_panel_tab(tab, window, cx);
                    }),
                )
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if ev.is_keyboard() {
                        this.motion_lab_toggle_right_panel_tab(tab, window, cx);
                    }
                }))
                .child(
                    svg()
                        .path(tab.icon_path())
                        .size(px(13.))
                        .text_color(icon_color)
                        .with_transformation(
                            Transformation::default()
                                .with_scaling(size(vis.icon_scale, vis.icon_scale))
                                .with_translation(point(px(0.), px(vis.icon_dy_px))),
                        ),
                )
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_right_panel_docked(
        &self,
        p: &OledPalette,
        chrome_bg: Rgba,
        panel_geom: RightPanelGeometry,
        session: SampleSession,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if panel_geom.is_overlay || !panel_geom.visible || panel_geom.docked_w_px <= 0.5 {
            return None;
        }
        Some(
            div()
                .id("motion-shell-right-panel-docked")
                .w(px(panel_geom.docked_w_px))
                .h_full()
                .flex_shrink_0()
                .flex()
                .overflow_hidden()
                .bg(chrome_bg)
                .border_l_1()
                .border_color(p.line)
                .occlude()
                .child(self.render_right_panel_contents(
                    p, chrome_bg, panel_geom, false, session, now, reduced, cx,
                ))
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_right_panel_overlay(
        &self,
        p: &OledPalette,
        chrome_bg: Rgba,
        panel_geom: RightPanelGeometry,
        session: SampleSession,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !panel_geom.is_overlay || !panel_geom.visible || panel_geom.clip_w_px <= 0.5 {
            return None;
        }
        let mut backdrop = p.backdrop;
        backdrop.a = panel_geom.backdrop_opacity;
        let shadow_color = if p.is_light {
            rgba(0x12121622)
        } else {
            rgba(0x00000072)
        };

        Some(
            div()
                .id("motion-shell-right-panel-overlay")
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("motion-shell-right-panel-overlay-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(backdrop)
                        .occlude()
                        .when(panel_geom.interactive, |d| {
                            d.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.motion_lab_close_right_panel(cx);
                                }),
                            )
                        }),
                )
                .child(
                    div()
                        .id("motion-shell-right-panel-overlay-drawer")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(panel_geom.clip_w_px))
                        .flex()
                        .overflow_hidden()
                        .bg(chrome_bg)
                        .border_l_1()
                        .border_color(p.line_strong)
                        .shadow(vec![BoxShadow {
                            color: shadow_color.into(),
                            offset: point(px(-6.), px(0.)),
                            blur_radius: px(20.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(self.render_right_panel_contents(
                            p, chrome_bg, panel_geom, false, session, now, reduced, cx,
                        )),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_right_panel_floating(
        &self,
        p: &OledPalette,
        sheet: FloatingSheetGeometry,
        session: SampleSession,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !sheet.visible {
            return None;
        }
        let sheet_bg = self.workspace_panel_bg(p);
        let panel_geom = RightPanelGeometry {
            progress: sheet.progress,
            visible: sheet.visible,
            interactive: sheet.interactive,
            is_overlay: true,
            content_w_px: sheet.width_px,
            clip_w_px: sheet.width_px,
            docked_w_px: 0.0,
            backdrop_opacity: 0.0,
        };
        Some(
            div()
                .id("motion-shell-right-panel-floating")
                .absolute()
                .top(px(sheet.inset_px))
                .bottom(px(sheet.inset_px))
                .right(px(sheet.edge_offset_px))
                .w(px(sheet.width_px))
                .flex()
                .overflow_hidden()
                .rounded(px(sheet.radius_px))
                .bg(sheet_bg)
                .border_1()
                .border_color(p.line_strong)
                .shadow(floating::floating_sheet_shadows(
                    p,
                    FloatingPaneSide::RightPanel,
                    sheet.progress,
                ))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(self.render_right_panel_contents(
                    p, sheet_bg, panel_geom, true, session, now, reduced, cx,
                ))
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_right_panel_contents(
        &self,
        p: &OledPalette,
        chrome_bg: Rgba,
        panel_geom: RightPanelGeometry,
        floating: bool,
        session: SampleSession,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let panel = &lab.right_panel;
        let mode = lab.shell_mode;
        let selected_ink = accent_label_ink(p);
        let load_vis = panel.sample_loading_visuals(now, mode, reduced);
        let active_tab = panel.active_tab;
        let scroll_handle = &panel.scroll_handles[active_tab.index()];
        let compact_panel = panel_geom.content_w_px < 280.0;
        let icon_only_tabs = panel_geom.content_w_px < 320.0;
        let header_btn_bg = if floating { chrome_bg } else { p.bg_1 };

        let tab_bar = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line)
            .children(RightPanelTab::ALL.into_iter().enumerate().map(|(i, tab)| {
                let ctrl = RightPanelControl::PanelTab(i);
                let active = active_tab == tab;
                let (h, d) = panel.sample_control(ctrl, now, reduced);
                let base_bg = if active { p.signal_soft } else { p.bg_2 };
                let hover_bg = if active { p.signal_soft } else { p.hover };
                let vis = compute_shell_control_visuals(base_bg, hover_bg, h, d, mode, reduced);
                let fg = if active {
                    selected_ink
                } else {
                    lerp_rgba(p.ink_2, p.ink_1, h * 0.7)
                };

                Self::attach_right_panel_control_hover_release(
                    div()
                        .id(("motion-shell-right-panel-tab", i))
                        .flex_1()
                        .min_w_0()
                        .h(px(22.))
                        .px(px(if icon_only_tabs { 4. } else { 6. }))
                        .rounded(px(5.))
                        .bg(vis.bg_color)
                        .opacity(vis.button_opacity)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(if icon_only_tabs { 0. } else { 4. }))
                        .when(panel_geom.interactive, |d| d.cursor_pointer()),
                    ctrl,
                    cx,
                )
                .tooltip(move |window, cx| Tooltip::new(tab.label()).build(window, cx))
                .when(panel_geom.interactive, |d| {
                    d.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let reduced = this.state.motion_spec().is_reduced();
                            let mode = this.motion_lab.shell_mode;
                            this.motion_lab.right_panel.set_control_press(
                                ctrl,
                                true,
                                Instant::now(),
                                mode,
                                reduced,
                            );
                            this.motion_lab_select_right_panel_tab(tab, cx);
                        }),
                    )
                })
                .child(
                    svg()
                        .path(tab.icon_path())
                        .size(px(12.))
                        .text_color(fg)
                        .flex_shrink_0(),
                )
                .when(!icon_only_tabs, |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(fg)
                            .truncate()
                            .child(tab.label()),
                    )
                })
            }));

        let (ref_h, ref_d) = panel.sample_control(RightPanelControl::Refresh, now, reduced);
        let ref_vis =
            compute_shell_control_visuals(header_btn_bg, p.hover, ref_h, ref_d, mode, reduced);
        let refresh_btn = Self::attach_right_panel_control_hover_release(
            div()
                .id("motion-shell-right-panel-refresh")
                .flex_shrink_0()
                .size(px(24.))
                .rounded(px(6.))
                .bg(ref_vis.bg_color)
                .opacity(ref_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .when(panel_geom.interactive, |d| d.cursor_pointer()),
            RightPanelControl::Refresh,
            cx,
        )
        .tooltip(|window, cx| Tooltip::new("Replay loading state").build(window, cx))
        .when(panel_geom.interactive, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    this.motion_lab.right_panel.set_control_press(
                        RightPanelControl::Refresh,
                        true,
                        Instant::now(),
                        mode,
                        reduced,
                    );
                    this.motion_lab_refresh_right_panel(cx);
                }),
            )
        })
        .child(
            svg()
                .path("icons/revert.svg")
                .size(px(12.5))
                .text_color(lerp_rgba(p.ink_2, p.ink_1, ref_h))
                .with_transformation(
                    Transformation::default()
                        .with_scaling(size(ref_vis.icon_scale, ref_vis.icon_scale))
                        .with_translation(point(px(0.), px(ref_vis.icon_dy_px))),
                ),
        );

        let (close_h, close_d) = panel.sample_control(RightPanelControl::Close, now, reduced);
        let close_vis =
            compute_shell_control_visuals(header_btn_bg, p.hover, close_h, close_d, mode, reduced);
        let close_btn = Self::attach_right_panel_control_hover_release(
            div()
                .id("motion-shell-right-panel-close")
                .flex_shrink_0()
                .size(px(24.))
                .rounded(px(6.))
                .bg(close_vis.bg_color)
                .opacity(close_vis.button_opacity)
                .flex()
                .items_center()
                .justify_center()
                .when(panel_geom.interactive, |d| d.cursor_pointer()),
            RightPanelControl::Close,
            cx,
        )
        .tooltip(|window, cx| Tooltip::new("Close panel (Esc)").build(window, cx))
        .when(panel_geom.interactive, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.motion_lab_close_right_panel(cx);
                }),
            )
        })
        .child(
            svg()
                .path("icons/close.svg")
                .size(px(12.5))
                .text_color(lerp_rgba(p.ink_2, p.ink_1, close_h))
                .with_transformation(
                    Transformation::default()
                        .with_scaling(size(close_vis.icon_scale, close_vis.icon_scale))
                        .with_translation(point(px(0.), px(close_vis.icon_dy_px))),
                ),
        );

        let header = div()
            .w_full()
            .h(px(if floating { 44. } else { 40. }))
            .flex_shrink_0()
            .px(px(if compact_panel {
                8.
            } else if floating {
                12.
            } else {
                10.
            }))
            .when(!floating, |d| d.bg(p.bg_1))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .gap_1p5()
            .child(tab_bar)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(refresh_btn)
                    .child(close_btn),
            );

        let body_inner = if load_vis.phase == PanelContentPhase::Skeleton {
            self.render_right_panel_skeleton(p, active_tab, load_vis.shimmer_t)
        } else if active_tab == RightPanelTab::Inspector {
            self.render_inspector_tab(p, panel_geom, floating, session, now, reduced, cx)
        } else {
            let content = match active_tab {
                RightPanelTab::Inspector => unreachable!(),
                RightPanelTab::Browser => self.render_browser_tab(p, session, cx),
                RightPanelTab::Terminal => self.render_terminal_tab(p, session, cx),
            };
            div()
                .w_full()
                .flex()
                .flex_col()
                .when(load_vis.content_opacity < 0.999, |d| {
                    d.opacity(load_vis.content_opacity)
                })
                .when(load_vis.content_offset_y_px.abs() > 0.01, |d| {
                    d.relative().top(px(load_vis.content_offset_y_px))
                })
                .child(content)
        };

        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(("motion-shell-right-panel-scroll", active_tab.index()))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(scroll_handle)
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .p(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(body_inner),
                    ),
            )
            .vertical_scrollbar(scroll_handle);

        let placement_label = if floating {
            "Floating"
        } else if panel_geom.is_overlay {
            "Overlay"
        } else {
            "Docked"
        };
        let footer = div()
            .w_full()
            .h(px(if floating { 32. } else { 28. }))
            .flex_shrink_0()
            .px(px(if compact_panel {
                8.
            } else if floating {
                12.
            } else {
                10.
            }))
            .when(!floating, |d| d.bg(p.bg_1))
            .border_t_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .text_size(px(10.))
                    .text_color(p.ink_3)
                    .truncate()
                    .child(active_tab.subtitle()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(status_badge(p, placement_label, BadgeTone::Neutral))
                    .child(kbd_chip(p, "Esc")),
            );

        div()
            .w(px(panel_geom.content_w_px))
            .min_w(px(panel_geom.content_w_px))
            .h_full()
            .flex_shrink_0()
            .when(!floating, |d| d.bg(chrome_bg))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .child(footer)
    }

    fn render_right_panel_skeleton(
        &self,
        p: &OledPalette,
        tab: RightPanelTab,
        shimmer_t: f32,
    ) -> Div {
        let mut col = div().w_full().flex().flex_col().gap(px(10.));
        match tab {
            RightPanelTab::Inspector => {
                col = col
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .gap_2()
                            .child(
                                half_card(p)
                                    .p(px(10.))
                                    .gap(px(6.))
                                    .child(skeleton_bar(p, shimmer_t, 0, 56.0, 9.0))
                                    .child(skeleton_bar(p, shimmer_t, 1, 92.0, 14.0)),
                            )
                            .child(
                                half_card(p)
                                    .p(px(10.))
                                    .gap(px(6.))
                                    .child(skeleton_bar(p, shimmer_t, 1, 64.0, 9.0))
                                    .child(skeleton_bar(p, shimmer_t, 2, 78.0, 14.0)),
                            ),
                    )
                    .child(
                        surface_card(p, false, px(8.))
                            .p(px(10.))
                            .gap(px(8.))
                            .child(skeleton_bar(p, shimmer_t, 2, 110.0, 10.0))
                            .children([152.0_f32, 134.0, 146.0, 118.0].into_iter().enumerate().map(
                                |(idx, w)| {
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(skeleton_bar(p, shimmer_t, idx + 3, w, 12.0)),
                                        )
                                        .child(skeleton_bar(p, shimmer_t, idx + 4, 34.0, 12.0))
                                },
                            )),
                    )
                    .child(
                        surface_card(p, false, px(8.))
                            .p(px(10.))
                            .gap(px(6.))
                            .child(skeleton_bar(p, shimmer_t, 6, 130.0, 10.0))
                            .child(skeleton_bar(p, shimmer_t, 7, 196.0, 10.0))
                            .child(skeleton_bar(p, shimmer_t, 8, 158.0, 10.0)),
                    );
            }
            RightPanelTab::Browser => {
                col = col
                    .child(
                        surface_card(p, false, px(8.))
                            .p(px(8.))
                            .gap(px(6.))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(14.))
                                    .rounded(px(4.))
                                    .bg(skeleton_bar_color(p, shimmer_t, 0)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(skeleton_bar(p, shimmer_t, 1, 60.0, 18.0))
                                    .child(skeleton_bar(p, shimmer_t, 2, 52.0, 18.0))
                                    .child(skeleton_bar(p, shimmer_t, 3, 72.0, 18.0)),
                            ),
                    )
                    .child(
                        surface_card(p, false, px(8.))
                            .p(px(12.))
                            .gap(px(8.))
                            .child(skeleton_bar(p, shimmer_t, 3, 146.0, 14.0))
                            .child(skeleton_bar(p, shimmer_t, 4, 192.0, 10.0))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(72.))
                                    .rounded(px(6.))
                                    .bg(skeleton_bar_color(p, shimmer_t, 5)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(36.))
                                            .rounded(px(6.))
                                            .bg(skeleton_bar_color(p, shimmer_t, 6)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(36.))
                                            .rounded(px(6.))
                                            .bg(skeleton_bar_color(p, shimmer_t, 7)),
                                    ),
                            ),
                    );
            }
            RightPanelTab::Terminal => {
                col = col
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .child(skeleton_bar(p, shimmer_t, 0, 64.0, 22.0))
                            .child(skeleton_bar(p, shimmer_t, 1, 74.0, 22.0))
                            .child(skeleton_bar(p, shimmer_t, 2, 72.0, 22.0))
                            .child(skeleton_bar(p, shimmer_t, 3, 42.0, 22.0)),
                    )
                    .child(
                        surface_card(p, false, px(8.))
                            .p(px(10.))
                            .gap(px(7.))
                            .children(
                                [148.0_f32, 192.0, 174.0, 122.0, 184.0, 156.0]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(idx, w)| skeleton_bar(p, shimmer_t, idx + 2, w, 11.0)),
                            ),
                    );
            }
        }
        col
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inspector_tab(
        &self,
        p: &OledPalette,
        panel_geom: RightPanelGeometry,
        floating: bool,
        session: SampleSession,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lab = &self.motion_lab;
        let panel = &lab.right_panel;
        let mode = lab.shell_mode;
        let active_model = lab.active_demo_model();
        let active_session_idx = lab.active_session_idx();
        let turn_count = lab
            .shell_turns
            .iter()
            .filter(|t| t.session_idx == active_session_idx)
            .count();
        let selected_idx = panel
            .selected_inspector_file
            .min(DEMO_INSPECTOR_FILES.len() - 1);
        let selected_file = DEMO_INSPECTOR_FILES[selected_idx];
        let selected_ink = accent_label_ink(p);
        let settle_metrics = panel.sample_inspector_card_settle(p, 0, now, mode, reduced);
        let settle_context = panel.sample_inspector_card_settle(p, 1, now, mode, reduced);
        let settle_files = panel.sample_inspector_card_settle(p, 2, now, mode, reduced);
        let settle_preview = panel.sample_inspector_card_settle(p, 3, now, mode, reduced);

        let metrics_row = div()
            .w_full()
            .flex()
            .gap_2()
            .child(
                apply_inspector_card_settle(half_card(p), p, settle_metrics)
                    .p(px(10.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.ink_3)
                            .child("Motion Feel"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .truncate()
                            .child(format!(
                                "{} · {}",
                                lab.shell_mode.label(),
                                if floating {
                                    "Floating"
                                } else if panel_geom.is_overlay {
                                    "Overlay"
                                } else {
                                    "Docked"
                                }
                            )),
                    ),
            )
            .child(
                apply_inspector_card_settle(half_card(p), p, settle_metrics)
                    .p(px(10.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.ink_3)
                            .child("Local Sync"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .truncate()
                            .child(format!("#{} · {} runs", panel.load_generation, turn_count)),
                    ),
            );

        let context_card = apply_inspector_card_settle(
            surface_card(p, false, px(8.)),
            p,
            settle_context,
        )
            .p(px(10.))
            .gap(px(6.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("Active Session Context"),
                    )
                    .child(status_badge(p, session.repo_branch, BadgeTone::Neutral)),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(p.ink_1)
                    .truncate()
                    .child(session.title),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .truncate()
                            .child(format!(
                                "Model: {} ({})",
                                active_model.name, active_model.effort
                            )),
                    )
                    .child(status_badge(
                        p,
                        format!("{} agents", lab.agent_setup.chain.len()),
                        BadgeTone::Accent,
                    )),
            );

        let highlight_rect = panel.sample_inspector_file_highlight(now, mode, reduced);
        let file_rows = DEMO_INSPECTOR_FILES
            .iter()
            .enumerate()
            .map(|(idx, file)| {
                let is_selected = idx == selected_idx;
                let (select_t, hover_t) = panel.sample_inspector_file_state(idx, now, reduced);
                let row_vis =
                    compute_inspector_file_row_visuals(p, selected_ink, select_t, hover_t);
                let pre_measure_selected = highlight_rect.is_none() && is_selected;
                let row_bg = if pre_measure_selected {
                    p.signal_soft
                } else {
                    row_vis.bg_color
                };
                let row_border = if pre_measure_selected {
                    p.signal
                } else {
                    row_vis.border_color
                };
                let short_name = file.path.rsplit('/').next().unwrap_or(file.path);

                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "motion-shell-inspector-file-{idx}"
                    ))))
                    .relative()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(row_bg)
                    .border_1()
                    .border_color(row_border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        let reduced = this.state.motion_spec().is_reduced();
                        let mode = this.motion_lab.shell_mode;
                        if this.motion_lab.right_panel.set_inspector_file_hover(
                            idx,
                            *over,
                            Instant::now(),
                            mode,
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
                            let reduced = this.state.motion_spec().is_reduced();
                            let mode = this.motion_lab.shell_mode;
                            if this.motion_lab.right_panel.select_inspector_file(
                                idx,
                                Instant::now(),
                                mode,
                                reduced,
                            ) {
                                cx.notify();
                            }
                        }),
                    )
                    .child(bounds_capture_canvas(
                        panel.inspector_file_bounds.row_cell(idx),
                    ))
                    .when(pre_measure_selected, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .top(px(5.))
                                .bottom(px(5.))
                                .w(px(2.5))
                                .rounded_r(px(2.))
                                .bg(p.signal),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/files.svg")
                                    .size(px(12.))
                                    .text_color(row_vis.icon_color)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(11.5))
                                    .when(is_selected, |d| d.font_medium())
                                    .text_color(row_vis.label_color)
                                    .truncate()
                                    .child(short_name),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(file.added > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .font_medium()
                                        .text_color(p.diff_add_fg)
                                        .child(format!("+{}", file.added)),
                                )
                            })
                            .when(file.removed > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .font_medium()
                                        .text_color(p.diff_del_fg)
                                        .child(format!("-{}", file.removed)),
                                )
                            })
                            .when(file.added == 0 && file.removed == 0, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(p.ink_3)
                                        .child(file.status),
                                )
                            }),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        let files_card = apply_inspector_card_settle(
            surface_card(p, false, px(8.)),
            p,
            settle_files,
        )
            .p(px(8.))
            .gap(px(4.))
            .child(
                div()
                    .w_full()
                    .px(px(2.))
                    .pb(px(2.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("Workspace Files"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.ink_3)
                            .child(format!("{} items", DEMO_INSPECTOR_FILES.len())),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(bounds_capture_canvas(
                        panel.inspector_file_bounds.container_cell(),
                    ))
                    .when_some(highlight_rect, |d, rect| {
                        d.child(render_sliding_highlight(
                            rect,
                            p.signal_soft,
                            Some(p.signal),
                            p.signal,
                            6.0,
                        ))
                    })
                    .children(file_rows),
            );

        let preview_lines: &[&str] = if selected_idx == 1 {
            session.code_lines
        } else {
            selected_file.preview_lines
        };
        let preview_accent = panel.sample_inspector_preview_accent(now, mode, reduced);
        let preview_header_vis =
            compute_inspector_preview_header_visuals(p, selected_ink, preview_accent);
        let preview_card = apply_inspector_card_settle(
            surface_card(p, false, px(8.)),
            p,
            settle_preview,
        )
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .bg(preview_header_vis.bg_color)
                    .border_b_1()
                    .border_color(preview_header_vis.border_color)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(10.5))
                            .font_medium()
                            .text_color(preview_header_vis.title_color)
                            .truncate()
                            .child(selected_file.path),
                    )
                    .child(status_badge(p, selected_file.status, BadgeTone::Success)),
            )
            .child(
                div()
                    .w_full()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .children(preview_lines.iter().map(|line| {
                        let color = if line.starts_with('+') {
                            p.diff_add_fg
                        } else if line.starts_with('-') {
                            p.diff_del_fg
                        } else {
                            p.syn_type
                        };
                        div()
                            .w_full()
                            .text_size(px(11.))
                            .text_color(color)
                            .truncate()
                            .child(*line)
                    })),
            );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(metrics_row)
            .child(context_card)
            .child(files_card)
            .child(preview_card)
    }

    fn render_browser_tab(
        &self,
        p: &OledPalette,
        session: SampleSession,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = &self.motion_lab.right_panel;
        let route_idx = panel
            .active_browser_route
            .min(DEMO_BROWSER_ROUTES.len() - 1);
        let route = DEMO_BROWSER_ROUTES[route_idx];
        let compact = panel.browser_compact_preview;
        let selected_ink = accent_label_ink(p);
        let hover_bg = p.hover;

        let address_bar = surface_card(p, false, px(8.))
            .p(px(8.))
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/browser.svg")
                                    .size(px(12.))
                                    .text_color(p.ink_3)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(11.))
                                    .text_color(p.ink_1)
                                    .truncate()
                                    .child(route.url),
                            ),
                    )
                    .child(status_badge(p, "Offline", BadgeTone::Neutral)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .children(DEMO_BROWSER_ROUTES.iter().enumerate().map(|(idx, r)| {
                                let active = idx == route_idx;
                                div()
                                    .id(("motion-shell-browser-route", idx))
                                    .px(px(7.))
                                    .py(px(3.))
                                    .rounded(px(5.))
                                    .bg(if active { p.signal_soft } else { p.bg_2 })
                                    .text_size(px(10.5))
                                    .font_medium()
                                    .text_color(if active { selected_ink } else { p.ink_2 })
                                    .cursor_pointer()
                                    .when(!active, |d| d.hover(move |s| s.bg(hover_bg)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            let reduced = this.state.motion_spec().is_reduced();
                                            let mode = this.motion_lab.shell_mode;
                                            if this
                                                .motion_lab
                                                .right_panel
                                                .select_browser_route(
                                                    idx,
                                                    Instant::now(),
                                                    mode,
                                                    reduced,
                                                )
                                            {
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(r.short_label)
                            })),
                    )
                    .child(
                        div()
                            .id("motion-shell-browser-viewport-toggle")
                            .px(px(7.))
                            .py(px(3.))
                            .rounded(px(5.))
                            .bg(if compact { p.signal_soft } else { p.bg_2 })
                            .border_1()
                            .border_color(if compact { p.signal } else { p.line })
                            .text_size(px(10.))
                            .font_medium()
                            .text_color(if compact { selected_ink } else { p.ink_2 })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.motion_lab
                                        .right_panel
                                        .toggle_browser_compact_preview();
                                    cx.notify();
                                }),
                            )
                            .child(if compact { "Compact" } else { "Desktop" }),
                    ),
            );

        let preview_body = match route_idx {
            0 => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .w_full()
                        .p(px(10.))
                        .rounded(px(7.))
                        .bg(p.bg_2)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(p.ink_1)
                                .truncate()
                                .child(session.title),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .child(format!(
                                    "{} · {}",
                                    session.repo_branch,
                                    self.motion_lab.active_demo_model().name
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .when(compact, |d| d.flex_col())
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .p(px(8.))
                                .rounded(px(6.))
                                .bg(p.bg_2)
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(p.ink_3)
                                        .child("Layout Check"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_medium()
                                        .text_color(p.diff_add_fg)
                                        .child("Composer intact"),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .p(px(8.))
                                .rounded(px(6.))
                                .bg(p.bg_2)
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(p.ink_3)
                                        .child("Network"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_medium()
                                        .text_color(p.ink_1)
                                        .child("0 requests"),
                                ),
                        ),
                ),
            1 => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children([
                    ("bg_0", p.bg_0, "Workspace chrome"),
                    ("bg_1", p.bg_1, "Elevated cards & composer"),
                    ("bg_2", p.bg_2, "Pills & controls"),
                    ("signal", p.signal, "Active accent"),
                ].into_iter().map(|(name, color, desc)| {
                    div()
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(p.bg_2)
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
                                    div()
                                        .size(px(14.))
                                        .rounded(px(4.))
                                        .bg(color)
                                        .border_1()
                                        .border_color(p.line_strong),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(p.ink_1)
                                        .child(name),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .child(desc),
                        )
                })),
            _ => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children([
                    ("Panel slide open", "500ms · cubic-bezier(0.30, 0.18, 0.32, 1)"),
                    ("Panel slide close", "500ms · mirrored & reversible"),
                    ("Loading skeleton", "360ms shimmer -> 180ms reveal"),
                    ("Crisp / Reduced", "200ms Crisp · instant reduced"),
                ].into_iter().map(|(label, spec)| {
                    div()
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(p.bg_2)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_medium()
                                .text_color(p.ink_1)
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .child(spec),
                        )
                })),
        };

        let preview_card = surface_card(p, false, px(8.))
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .bg(p.bg_2)
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(p.ink_1)
                            .truncate()
                            .child(route.title),
                    )
                    .child(status_badge(p, route.status, BadgeTone::Success)),
            )
            .child(
                div()
                    .w_full()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.ink_3)
                            .child(route.subtitle),
                    )
                    .child(preview_body),
            );

        let console_card = surface_card(p, false, px(8.))
            .p(px(8.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(10.5))
                    .font_medium()
                    .text_color(p.ink_2)
                    .child("Local Preview Console"),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.diff_add_fg)
                    .child(format!(
                        "[local] Rendered {} (sync #{})",
                        route.short_label, panel.load_generation
                    )),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.ink_3)
                    .child("[local] Sandboxed static view · no external requests"),
            );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(address_bar)
            .child(preview_card)
            .child(console_card)
    }

    fn render_terminal_tab(
        &self,
        p: &OledPalette,
        session: SampleSession,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = &self.motion_lab.right_panel;
        let hover_bg = p.hover;
        let branch = session.repo_branch;
        let model_name = self.motion_lab.active_demo_model().name;

        let quick_commands = ["git status", "motion stats", "check tokens", "clear"];
        let cmd_bar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.))
            .children(quick_commands.into_iter().enumerate().map(|(idx, cmd)| {
                div()
                    .id(("motion-shell-terminal-cmd", idx))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line)
                    .text_size(px(10.5))
                    .font_medium()
                    .text_color(p.ink_1)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| s.opacity(0.8))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let mode = this.motion_lab.shell_mode;
                            this.motion_lab.right_panel.run_demo_terminal_command(
                                cmd, branch, model_name, mode,
                            );
                            cx.notify();
                        }),
                    )
                    .child(cmd)
            }));

        let log_card = surface_card(p, false, px(8.))
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .bg(p.bg_2)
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
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/terminal.svg")
                                    .size(px(12.))
                                    .text_color(p.signal),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(p.ink_1)
                                    .child("mu-demo-shell"),
                            ),
                    )
                    .child(status_badge(p, "Simulated", BadgeTone::Warning)),
            )
            .child(
                div()
                    .w_full()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .children(panel.terminal_entries.iter().map(|entry| {
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_medium()
                                            .text_color(p.signal)
                                            .child("$"),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(px(11.))
                                            .font_medium()
                                            .text_color(p.ink_1)
                                            .truncate()
                                            .child(entry.command.clone()),
                                    ),
                            )
                            .children(entry.lines.iter().map(|line| {
                                let line_color = if !entry.ok {
                                    p.diff_del_fg
                                } else if line.contains("PASS") || line.contains("OK") {
                                    p.diff_add_fg
                                } else if line.starts_with(" M ") || line.starts_with("?? ") {
                                    p.syn_type
                                } else {
                                    p.ink_2
                                };
                                div()
                                    .w_full()
                                    .pl(px(12.))
                                    .text_size(px(10.5))
                                    .text_color(line_color)
                                    .truncate()
                                    .child(line.clone())
                            }))
                    })),
            );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(cmd_bar)
            .child(log_card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_lab::{
        MotionLab, compute_composer_toolbar_layout, compute_shell_geometry,
    };
    use crate::state::PlaygroundState;
    use std::time::Duration;

    #[test]
    fn right_panel_fluid_open_close_and_midflight_reversals_preserve_continuity_without_idle_loops()
    {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        let base_geom = compute_shell_geometry(1280.0, lab.shell_mode, 1.0, false);

        // Idle initially: closed, hidden, zero display frames requested.
        let g0 = lab
            .right_panel
            .compute_geometry(1280.0, base_geom, true, t0, lab.shell_mode, false);
        assert!(!g0.visible);
        assert_eq!(g0.progress, 0.0);
        assert_eq!(g0.docked_w_px, 0.0);
        assert!(!lab.should_request_display_frame(t0, false));

        // Open Inspector -> slides smoothly with monotonic progress.
        lab.right_panel
            .open_tab(RightPanelTab::Inspector, t0, lab.shell_mode, false);
        assert!(lab.should_request_display_frame(t0, false));
        let t_mid_open = t0 + Duration::from_millis(100);
        let g_mid_open = lab.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t_mid_open,
            lab.shell_mode,
            false,
        );
        assert!(g_mid_open.visible && g_mid_open.interactive && !g_mid_open.is_overlay);
        assert!(g_mid_open.progress > 0.0 && g_mid_open.progress < 1.0);
        assert!(g_mid_open.docked_w_px > 0.0 && g_mid_open.docked_w_px < g_mid_open.content_w_px);

        // Mid-flight close reverses seamlessly from current progress without snapping to 1.0.
        assert!(lab.right_panel.close(t_mid_open, lab.shell_mode, false));
        let g_turn_close = lab.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t_mid_open,
            lab.shell_mode,
            false,
        );
        assert!(g_turn_close.visible && !g_turn_close.interactive);
        assert!((g_turn_close.progress - g_mid_open.progress).abs() < 1e-4);

        let t_mid_close = t_mid_open + Duration::from_millis(75);
        let g_mid_close = lab.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t_mid_close,
            lab.shell_mode,
            false,
        );
        assert!(g_mid_close.progress < g_turn_close.progress);
        assert!(g_mid_close.progress > 0.0);

        // Mid-close reopen reverses smoothly without snapping to 0.0.
        lab.right_panel
            .open_tab(RightPanelTab::Browser, t_mid_close, lab.shell_mode, false);
        let g_turn_open = lab.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t_mid_close,
            lab.shell_mode,
            false,
        );
        assert!(g_turn_open.visible && g_turn_open.interactive);
        assert!((g_turn_open.progress - g_mid_close.progress).abs() < 1e-4);

        // Settles fully open after slide + loading window with zero idle frames.
        let t_settled_open = t_mid_close + Duration::from_millis(700);
        let g_settled = lab.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t_settled_open,
            lab.shell_mode,
            false,
        );
        assert!(g_settled.visible && g_settled.interactive);
        assert_eq!(g_settled.progress, 1.0);
        assert_eq!(g_settled.docked_w_px, g_settled.content_w_px);
        assert!(!lab.should_request_display_frame(t_settled_open, false));

        // Toggle active tab closes smoothly over Fluid 500ms and settles unmounted with zero idle frames.
        lab.right_panel
            .toggle_tab(RightPanelTab::Browser, t_settled_open, lab.shell_mode, false);
        assert!(lab.should_request_display_frame(t_settled_open, false));
        let g_still_closing = lab.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t_settled_open + Duration::from_millis(250),
            lab.shell_mode,
            false,
        );
        assert!(
            g_still_closing.visible && (g_still_closing.progress - 0.2251).abs() < 1e-3,
            "expected Fluid pane curve at 250ms close, got {}",
            g_still_closing.progress
        );
        let t_settled_closed = t_settled_open + Duration::from_millis(550);
        let g_closed = lab.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t_settled_closed,
            lab.shell_mode,
            false,
        );
        assert!(!g_closed.visible && !g_closed.interactive);
        assert_eq!(g_closed.progress, 0.0);
        assert!(!lab.should_request_display_frame(t_settled_closed, false));
    }

    #[test]
    fn content_loading_skeleton_transitions_to_content_on_open_tab_switch_and_refresh() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Panel open starts in Skeleton phase with shimmer advancing and content hidden.
        lab.right_panel
            .open_tab(RightPanelTab::Inspector, t0, lab.shell_mode, false);
        let gen1 = lab.right_panel.load_generation;
        let v_skel = lab
            .right_panel
            .sample_loading_visuals(t0 + Duration::from_millis(120), lab.shell_mode, false);
        assert_eq!(v_skel.phase, PanelContentPhase::Skeleton);
        assert!(v_skel.animating);
        assert!(v_skel.shimmer_t > 0.0 && v_skel.shimmer_t < 1.0);
        assert_eq!(v_skel.content_opacity, 0.0);

        // After skeleton window, content fades and settles upward during Revealing phase.
        let v_rev = lab
            .right_panel
            .sample_loading_visuals(t0 + Duration::from_millis(420), lab.shell_mode, false);
        assert_eq!(v_rev.phase, PanelContentPhase::Revealing);
        assert!(v_rev.animating);
        assert!(v_rev.content_opacity > 0.0 && v_rev.content_opacity < 1.0);
        assert!(v_rev.content_offset_y_px > 0.0 && v_rev.content_offset_y_px < RIGHT_PANEL_REVEAL_SLIDE_Y_PX);

        // After full load duration, content is Ready and idle.
        let t_ready = t0 + Duration::from_millis(600);
        let v_ready = lab
            .right_panel
            .sample_loading_visuals(t_ready, lab.shell_mode, false);
        assert_eq!(v_ready, PanelLoadingVisuals::ready());
        assert!(!lab.should_request_display_frame(t_ready, false));

        // Selecting the same tab is a no-op; switching to Terminal replays skeleton -> content.
        assert!(!lab.right_panel.select_tab(
            RightPanelTab::Inspector,
            t_ready,
            lab.shell_mode,
            false
        ));
        assert_eq!(lab.right_panel.load_generation, gen1);

        assert!(lab.right_panel.select_tab(
            RightPanelTab::Terminal,
            t_ready,
            lab.shell_mode,
            false
        ));
        let gen2 = lab.right_panel.load_generation;
        assert!(gen2 > gen1);
        assert_eq!(
            lab.right_panel
                .sample_loading_visuals(t_ready + Duration::from_millis(60), lab.shell_mode, false)
                .phase,
            PanelContentPhase::Skeleton
        );
        let t_tab_done = t_ready + Duration::from_millis(600);
        assert_eq!(
            lab.right_panel
                .sample_loading_visuals(t_tab_done, lab.shell_mode, false),
            PanelLoadingVisuals::ready()
        );
        assert!(!lab.should_request_display_frame(t_tab_done, false));

        // Refresh replays skeleton -> content on demand and settles cleanly.
        assert!(lab.right_panel.refresh(t_tab_done, lab.shell_mode, false));
        assert!(lab.right_panel.load_generation > gen2);
        assert!(lab.should_request_display_frame(t_tab_done, false));
        assert_eq!(
            lab.right_panel
                .sample_loading_visuals(
                    t_tab_done + Duration::from_millis(80),
                    lab.shell_mode,
                    false
                )
                .phase,
            PanelContentPhase::Skeleton
        );
        let t_refresh_done = t_tab_done + Duration::from_millis(600);
        assert_eq!(
            lab.right_panel
                .sample_loading_visuals(t_refresh_done, lab.shell_mode, false),
            PanelLoadingVisuals::ready()
        );
        assert!(!lab.should_request_display_frame(t_refresh_done, false));
    }

    #[test]
    fn crisp_matches_sidebar_200ms_timing_and_reduced_motion_is_instant() {
        let t0 = Instant::now();
        let base_geom = compute_shell_geometry(1280.0, ShellMotionMode::Crisp, 1.0, false);

        // Crisp mode: right panel uses SidebarTrack (200ms slide) while loading visuals stay instant Ready.
        let mut crisp = MotionLab::new(true);
        crisp.set_shell_mode(ShellMotionMode::Crisp, t0, false);
        crisp
            .right_panel
            .open_tab(RightPanelTab::Inspector, t0, crisp.shell_mode, false);
        assert!(crisp.should_request_display_frame(t0, false));
        assert_eq!(
            crisp
                .right_panel
                .sample_loading_visuals(t0, crisp.shell_mode, false),
            PanelLoadingVisuals::ready()
        );
        let g_mid = crisp.right_panel.compute_geometry(
            1280.0,
            base_geom,
            true,
            t0 + Duration::from_millis(100),
            crisp.shell_mode,
            false,
        );
        assert!(g_mid.visible && g_mid.interactive);
        assert!(g_mid.progress > 0.0 && g_mid.progress < 1.0);

        let t_crisp_open = t0 + Duration::from_millis(220);
        let g = crisp
            .right_panel
            .compute_geometry(1280.0, base_geom, true, t_crisp_open, crisp.shell_mode, false);
        assert!(g.visible && g.interactive && g.progress == 1.0);
        assert!(!crisp.should_request_display_frame(t_crisp_open, false));

        // Refresh in Crisp stays instant Ready with zero animation frames.
        assert!(crisp.right_panel.refresh(t_crisp_open, crisp.shell_mode, false));
        assert_eq!(
            crisp
                .right_panel
                .sample_loading_visuals(t_crisp_open, crisp.shell_mode, false),
            PanelLoadingVisuals::ready()
        );
        assert!(!crisp.should_request_display_frame(t_crisp_open, false));

        // Close in Crisp slides smoothly over 200ms and settles idle.
        assert!(crisp.right_panel.close(t_crisp_open, crisp.shell_mode, false));
        assert!(crisp.should_request_display_frame(t_crisp_open, false));
        let t_crisp_closed = t_crisp_open + Duration::from_millis(220);
        let g_closed = crisp
            .right_panel
            .compute_geometry(1280.0, base_geom, true, t_crisp_closed, crisp.shell_mode, false);
        assert!(!g_closed.visible && g_closed.progress == 0.0);
        assert!(!crisp.should_request_display_frame(t_crisp_closed, false));

        // Reduced motion in Fluid and Crisp: instant and zero frames.
        let mut reduced = MotionLab::new(true);
        reduced
            .right_panel
            .open_tab(RightPanelTab::Browser, t0, reduced.shell_mode, true);
        let g_red = reduced
            .right_panel
            .compute_geometry(1280.0, base_geom, true, t0, reduced.shell_mode, true);
        assert!(g_red.visible && g_red.progress == 1.0);
        assert_eq!(
            reduced
                .right_panel
                .sample_loading_visuals(t0, reduced.shell_mode, true),
            PanelLoadingVisuals::ready()
        );
        assert!(!reduced.should_request_display_frame(t0, true));

        // Switching Fluid -> Crisp mid-slide snaps loading to Ready and settles within Crisp 200ms.
        let mut mid = MotionLab::new(true);
        mid.right_panel
            .open_tab(RightPanelTab::Terminal, t0, mid.shell_mode, false);
        let t_mid = t0 + Duration::from_millis(80);
        assert!(mid.should_request_display_frame(t_mid, false));
        mid.set_shell_mode(ShellMotionMode::Crisp, t_mid, false);
        assert_eq!(
            mid.right_panel
                .sample_loading_visuals(t_mid, mid.shell_mode, false),
            PanelLoadingVisuals::ready()
        );
        assert!(!mid.should_request_display_frame(t_mid + Duration::from_millis(220), false));
    }

    #[test]
    fn responsive_docked_vs_overlay_preserves_composer_width_without_overflow_across_viewports() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        lab.set_shell_mode(ShellMotionMode::Crisp, t0, false);

        // Closed panel leaves ShellFrameGeometry untouched.
        let base_1280 = compute_shell_geometry(1280.0, lab.shell_mode, 1.0, false);
        let g_closed = lab
            .right_panel
            .compute_geometry(1280.0, base_1280, true, t0, lab.shell_mode, false);
        assert_eq!(
            adjust_workspace_geometry_for_right_panel(base_1280, g_closed),
            base_1280
        );

        lab.right_panel
            .open_tab(RightPanelTab::Inspector, t0, lab.shell_mode, false);
        let t_settled = t0 + Duration::from_millis(250);

        // Desktop viewports including 960px dock both panes cleanly and keep composer + transcript within center bounds.
        for vw in [1440.0_f32, 1280.0, 1120.0, 960.0] {
            let base = compute_shell_geometry(vw, lab.shell_mode, 1.0, false);
            let pg = lab
                .right_panel
                .compute_geometry(vw, base, true, t_settled, lab.shell_mode, false);
            assert!(!pg.is_overlay, "expected docked panel at vw={vw}");
            assert_eq!(pg.backdrop_opacity, 0.0);
            assert_eq!(pg.docked_w_px, pg.content_w_px);

            let ws = adjust_workspace_geometry_for_right_panel(base, pg);
            assert!(
                ws.composer_w + 2.0 * ws.content_pad_x <= ws.remaining_panel_w + 0.5,
                "composer overflowed docked center at vw={vw}"
            );
            assert!(
                ws.chat_column_w + 2.0 * ws.content_pad_x <= ws.remaining_panel_w + 0.5,
                "transcript overflowed docked center at vw={vw}"
            );
            let toolbar = compute_composer_toolbar_layout(ws.composer_w, 3);
            assert!(
                toolbar.add_btn_reachable,
                "composer toolbar add button must stay reachable at vw={vw}"
            );
        }

        // Symmetric Current desktop left + right slide resizes smoothly across [0, 1] without jumps.
        let mut prev_ws = compute_shell_geometry(1160.0, ShellMotionMode::Fluid, 0.0, false);
        for step in 1..=25 {
            let p = step as f32 / 25.0;
            let base = compute_shell_geometry(1160.0, ShellMotionMode::Fluid, p, false);
            let rp = RightPanelGeometry {
                progress: p,
                visible: true,
                interactive: true,
                is_overlay: false,
                content_w_px: 348.0,
                clip_w_px: 348.0 * p,
                docked_w_px: 348.0 * p,
                backdrop_opacity: 0.0,
            };
            let ws = adjust_workspace_geometry_for_right_panel(base, rp);
            let d_rem = prev_ws.remaining_panel_w - ws.remaining_panel_w;
            assert!(d_rem > 0.0);
            assert!(ws.chat_column_w <= prev_ws.chat_column_w + 1e-4);
            assert!(ws.composer_w <= prev_ws.composer_w + 1e-4);
            assert!((prev_ws.chat_column_w - ws.chat_column_w).abs() <= d_rem + 1e-3);
            assert!((prev_ws.composer_w - ws.composer_w).abs() <= d_rem + 1e-3);
            prev_ws = ws;
        }

        // Constrained 800px viewport switches to overlay when sidebar is open, docks cleanly when single.
        let base_800_open = compute_shell_geometry(800.0, lab.shell_mode, 1.0, false);
        let pg_800_open = lab.right_panel.compute_geometry(
            800.0,
            base_800_open,
            true,
            t_settled,
            lab.shell_mode,
            false,
        );
        assert!(pg_800_open.is_overlay);
        assert_eq!(pg_800_open.docked_w_px, 0.0);
        assert!(pg_800_open.backdrop_opacity > 0.0);
        assert_eq!(
            adjust_workspace_geometry_for_right_panel(base_800_open, pg_800_open),
            base_800_open
        );

        let base_800_closed = compute_shell_geometry(800.0, lab.shell_mode, 0.0, false);
        let pg_800_closed = lab.right_panel.compute_geometry(
            800.0,
            base_800_closed,
            false,
            t_settled,
            lab.shell_mode,
            false,
        );
        assert!(!pg_800_closed.is_overlay);

        // At the 680px single-panel docking floor (300px min panel + 380px min center, above the
        // 630px narrow breakpoint), a single right panel docks cleanly without overflowing chat or composer.
        let base_680_closed = compute_shell_geometry(680.0, lab.shell_mode, 0.0, false);
        let pg_680_closed = lab.right_panel.compute_geometry(
            680.0,
            base_680_closed,
            false,
            t_settled,
            lab.shell_mode,
            false,
        );
        assert!(!pg_680_closed.is_overlay);
        assert_eq!(pg_680_closed.docked_w_px, RIGHT_PANEL_MIN_DOCKED_W_PX);
        assert_eq!(pg_680_closed.backdrop_opacity, 0.0);
        let ws_680 = adjust_workspace_geometry_for_right_panel(base_680_closed, pg_680_closed);
        assert!(
            ws_680.composer_w + 2.0 * ws_680.content_pad_x <= ws_680.remaining_panel_w + 0.5,
            "composer overflowed docked center at vw=680"
        );
        assert!(
            ws_680.chat_column_w + 2.0 * ws_680.content_pad_x <= ws_680.remaining_panel_w + 0.5,
            "transcript overflowed docked center at vw=680"
        );
        assert!(
            compute_composer_toolbar_layout(ws_680.composer_w, 3).add_btn_reachable,
            "composer toolbar add button must stay reachable at vw=680"
        );

        // Narrow viewports (< 630px breakpoint) always use overlay bounded strictly within viewport width.
        for vw in [620.0_f32, 480.0, 360.0] {
            let base = compute_shell_geometry(vw, lab.shell_mode, 0.0, false);
            let pg = lab
                .right_panel
                .compute_geometry(vw, base, false, t_settled, lab.shell_mode, false);
            assert!(pg.is_overlay, "expected overlay panel at narrow vw={vw}");
            assert_eq!(pg.docked_w_px, 0.0);
            assert!(pg.content_w_px <= vw);
            assert!(pg.backdrop_opacity > 0.0);
        }
    }

    #[test]
    fn escape_precedence_closes_right_panel_after_agent_and_model_before_narrow_sidebar() {
        assert_eq!(
            resolve_shell_escape_with_right_panel(true, true, true, true, true, true),
            ShellEscapeWithPanelOutcome::DismissCommandPalette
        );
        assert_eq!(
            resolve_shell_escape_with_right_panel(false, true, true, true, true, true),
            ShellEscapeWithPanelOutcome::DismissAgentSetup
        );
        assert_eq!(
            resolve_shell_escape_with_right_panel(false, false, true, true, true, true),
            ShellEscapeWithPanelOutcome::DismissModelPopover
        );
        assert_eq!(
            resolve_shell_escape_with_right_panel(false, false, false, true, true, true),
            ShellEscapeWithPanelOutcome::CloseRightPanel
        );
        assert_eq!(
            resolve_shell_escape_with_right_panel(false, false, false, true, false, true),
            ShellEscapeWithPanelOutcome::CloseRightPanel
        );
        assert_eq!(
            resolve_shell_escape_with_right_panel(false, false, false, false, true, true),
            ShellEscapeWithPanelOutcome::CloseNarrowSidebar
        );
        assert_eq!(
            resolve_shell_escape_with_right_panel(false, false, false, false, false, true),
            ShellEscapeWithPanelOutcome::ExitLab
        );
    }

    #[test]
    fn local_demo_content_interactions_stay_in_memory_and_bounded() {
        let pg_state = PlaygroundState::new(false);
        let initial_tab = pg_state.tab;
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        lab.right_panel
            .open_tab(RightPanelTab::Inspector, t0, lab.shell_mode, false);
        assert!(
            lab.right_panel
                .select_inspector_file(2, t0, lab.shell_mode, false)
        );
        assert!(
            !lab.right_panel
                .select_inspector_file(2, t0, lab.shell_mode, false)
        );
        assert_eq!(lab.right_panel.selected_inspector_file, 2);

        assert!(lab.right_panel.select_tab(
            RightPanelTab::Browser,
            t0,
            lab.shell_mode,
            false
        ));
        let prev_gen = lab.right_panel.load_generation;
        assert!(lab.right_panel.select_browser_route(
            1,
            t0 + Duration::from_millis(10),
            lab.shell_mode,
            false
        ));
        assert!(lab.right_panel.load_generation > prev_gen);
        assert!(!lab.right_panel.browser_compact_preview);
        lab.right_panel.toggle_browser_compact_preview();
        assert!(lab.right_panel.browser_compact_preview);

        // Simulated terminal commands run strictly in memory and remain bounded.
        for _ in 0..30 {
            lab.right_panel.run_demo_terminal_command(
                "motion stats",
                "mu · main",
                "GPT-6.3 Astra",
                lab.shell_mode,
            );
        }
        assert!(lab.right_panel.terminal_entries.len() <= MAX_DEMO_TERMINAL_ENTRIES);
        lab.right_panel.run_demo_terminal_command(
            "clear",
            "mu · main",
            "GPT-6.3 Astra",
            lab.shell_mode,
        );
        assert_eq!(lab.right_panel.terminal_entries.len(), 1);
        assert_eq!(pg_state.tab, initial_tab);
    }

    #[test]
    fn inspector_reveal_uses_coordinated_card_depth_contrast_settle_and_instant_crisp_reduced() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        lab.right_panel
            .open_tab(RightPanelTab::Inspector, t0, lab.shell_mode, false);

        // Existing skeleton phase remains intact before data reveal begins.
        let skel = lab.right_panel.sample_loading_visuals(
            t0 + Duration::from_millis(180),
            lab.shell_mode,
            false,
        );
        assert_eq!(skel.phase, PanelContentPhase::Skeleton);

        // Mid-reveal: cards settle in a coordinated wave with subtle depth/contrast easing.
        // Sample at 430ms (raw_t ≈ 0.389) where all 4 staggered slots are in flight before
        // slot 0's expo-out curve reaches the 0.005 settle snap (~439ms).
        let t_rev = t0 + Duration::from_millis(430);
        let c0 = lab
            .right_panel
            .sample_inspector_card_settle(&p, 0, t_rev, lab.shell_mode, false);
        let c1 = lab
            .right_panel
            .sample_inspector_card_settle(&p, 1, t_rev, lab.shell_mode, false);
        let c2 = lab
            .right_panel
            .sample_inspector_card_settle(&p, 2, t_rev, lab.shell_mode, false);
        let c3 = lab
            .right_panel
            .sample_inspector_card_settle(&p, 3, t_rev, lab.shell_mode, false);
        assert!(c0.progress > c1.progress && c1.progress > c2.progress && c2.progress > c3.progress);
        assert!(c0.progress > 0.0 && c0.progress < 1.0);
        assert!(c0.shadow_alpha > 0.0 && c3.shadow_alpha > c0.shadow_alpha);
        assert_ne!(c1.border_color, p.line);

        // Once the reveal window finishes, all cards settle cleanly with zero idle redraws.
        let t_done = t0 + Duration::from_millis(600);
        for slot in 0..INSPECTOR_REVEAL_CARD_SLOTS {
            assert_eq!(
                lab.right_panel
                    .sample_inspector_card_settle(&p, slot, t_done, lab.shell_mode, false),
                InspectorCardSettle::settled(&p)
            );
        }
        assert!(!lab.should_request_display_frame(t_done, false));

        // Crisp mode and reduced motion settle every inspector card immediately.
        let mut crisp = MotionLab::new(true);
        crisp.set_shell_mode(ShellMotionMode::Crisp, t0, false);
        crisp
            .right_panel
            .open_tab(RightPanelTab::Inspector, t0, crisp.shell_mode, false);
        for slot in 0..INSPECTOR_REVEAL_CARD_SLOTS {
            assert_eq!(
                crisp
                    .right_panel
                    .sample_inspector_card_settle(&p, slot, t0, crisp.shell_mode, false),
                InspectorCardSettle::settled(&p)
            );
        }

        let mut reduced = MotionLab::new(true);
        reduced
            .right_panel
            .open_tab(RightPanelTab::Inspector, t0, reduced.shell_mode, true);
        for slot in 0..INSPECTOR_REVEAL_CARD_SLOTS {
            assert_eq!(
                reduced
                    .right_panel
                    .sample_inspector_card_settle(&p, slot, t0, reduced.shell_mode, true),
                InspectorCardSettle::settled(&p)
            );
        }
        assert!(!reduced.should_request_display_frame(t0, true));
    }

    #[test]
    fn inspector_file_selection_transfers_in_place_syncs_preview_header_and_is_interruptible() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let selected_ink = accent_label_ink(&p);
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        lab.right_panel
            .open_tab(RightPanelTab::Inspector, t0, lab.shell_mode, false);
        let t_ready = t0 + Duration::from_millis(650);
        assert!(!lab.should_request_display_frame(t_ready, false));
        assert_eq!(
            lab.right_panel.sample_inspector_file_state(0, t_ready, false),
            (1.0, 0.0)
        );
        assert_eq!(
            lab.right_panel.sample_inspector_file_state(2, t_ready, false),
            (0.0, 0.0)
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_preview_accent(t_ready, lab.shell_mode, false),
            0.0
        );

        let rects = std::array::from_fn(|i| {
            HighlightRect::new(0.0, i as f32 * 34.0, 260.0, 30.0)
        });
        lab.right_panel.inspector_file_bounds.set_test_rects(rects);
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_highlight(t_ready, lab.shell_mode, false),
            Some(rects[0])
        );

        // Selecting file 2 updates selected index immediately and starts sliding highlight + preview tint.
        assert!(
            lab.right_panel
                .select_inspector_file(2, t_ready, lab.shell_mode, false)
        );
        assert_eq!(lab.right_panel.selected_inspector_file, 2);
        assert!(lab.should_request_display_frame(t_ready, false));
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_highlight(t_ready, lab.shell_mode, false),
            Some(rects[0])
        );

        let t_mid = t_ready + Duration::from_millis(95);
        let (s0_mid, _) = lab.right_panel.sample_inspector_file_state(0, t_mid, false);
        let (s2_mid, _) = lab.right_panel.sample_inspector_file_state(2, t_mid, false);
        assert!(s0_mid > 0.0 && s0_mid < 1.0);
        assert!(s2_mid > 0.0 && s2_mid < 1.0);
        let mid_hl = lab
            .right_panel
            .sample_inspector_file_highlight(t_mid, lab.shell_mode, false)
            .unwrap();
        assert!(mid_hl.y_px > rects[0].y_px && mid_hl.y_px < rects[2].y_px);

        let vis_mid = compute_inspector_file_row_visuals(&p, selected_ink, s2_mid, 0.0);
        assert_eq!(vis_mid.bg_color, rgba(0x00000000));
        assert_eq!(vis_mid.border_color, rgba(0x00000000));
        assert_ne!(vis_mid.icon_color, p.ink_3);

        let accent_mid = lab
            .right_panel
            .sample_inspector_preview_accent(t_mid, lab.shell_mode, false);
        assert!(accent_mid > 0.0 && accent_mid < 1.0);
        let header_mid = compute_inspector_preview_header_visuals(&p, selected_ink, accent_mid);
        assert_ne!(header_mid.bg_color, p.bg_2);

        // Repeated selection of the already-active file is a no-op and does not replay preview accent.
        assert!(
            !lab.right_panel
                .select_inspector_file(2, t_mid, lab.shell_mode, false)
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_preview_accent(t_mid, lab.shell_mode, false),
            accent_mid
        );

        // Mid-flight interruption to file 1 reverses file 2 smoothly from its current progress.
        assert!(
            lab.right_panel
                .select_inspector_file(1, t_mid, lab.shell_mode, false)
        );
        let (s2_turn, _) = lab.right_panel.sample_inspector_file_state(2, t_mid, false);
        assert!((s2_turn - s2_mid).abs() < 1e-4);
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_highlight(t_mid, lab.shell_mode, false)
                .unwrap()
                .y_px,
            mid_hl.y_px
        );

        let t_after = t_mid + Duration::from_millis(60);
        let (s1_after, _) = lab.right_panel.sample_inspector_file_state(1, t_after, false);
        let (s2_after, _) = lab.right_panel.sample_inspector_file_state(2, t_after, false);
        assert!(s1_after > 0.0 && s1_after < 1.0);
        assert!(s2_after < s2_turn);

        // After settling (~210ms), file 1 is fully selected, preview header returns to normal, and idle is 0.
        let t_settled = t_mid + Duration::from_millis(250);
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(0, t_settled, false)
                .0,
            0.0
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(1, t_settled, false)
                .0,
            1.0
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(2, t_settled, false)
                .0,
            0.0
        );
        let accent_done = lab
            .right_panel
            .sample_inspector_preview_accent(t_settled, lab.shell_mode, false);
        assert_eq!(accent_done, 0.0);
        assert_eq!(
            compute_inspector_preview_header_visuals(&p, selected_ink, accent_done).bg_color,
            p.bg_2
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_highlight(t_settled, lab.shell_mode, false),
            Some(rects[1])
        );
        assert!(!lab.should_request_display_frame(t_settled, false));

        // Crisp and reduced motion snap immediately without animating frames.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_settled, false);
        assert!(
            lab.right_panel
                .select_inspector_file(3, t_settled, lab.shell_mode, false)
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_highlight(t_settled, lab.shell_mode, false),
            Some(rects[3])
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(3, t_settled, false)
                .0,
            1.0
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(1, t_settled, false)
                .0,
            0.0
        );
        assert_eq!(
            lab.right_panel
                .sample_inspector_preview_accent(t_settled, lab.shell_mode, false),
            0.0
        );
        assert!(!lab.should_request_display_frame(t_settled, false));

        let mut reduced = MotionLab::new(true);
        reduced
            .right_panel
            .open_tab(RightPanelTab::Inspector, t0, reduced.shell_mode, true);
        assert!(
            reduced
                .right_panel
                .select_inspector_file(2, t0, reduced.shell_mode, true)
        );
        assert_eq!(
            reduced
                .right_panel
                .sample_inspector_file_state(2, t0, true)
                .0,
            1.0
        );
        assert_eq!(
            reduced
                .right_panel
                .sample_inspector_preview_accent(t0, reduced.shell_mode, true),
            0.0
        );
        assert!(!reduced.should_request_display_frame(t0, true));
    }

    #[test]
    fn inspector_file_hover_uses_interruptible_motion_tracks_with_no_idle_redraw() {
        let p = OledPalette::from_appearance(&crate::config::AppearanceSettings::default());
        let selected_ink = accent_label_ink(&p);
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        lab.right_panel
            .open_tab(RightPanelTab::Inspector, t0, lab.shell_mode, false);
        let t_ready = t0 + Duration::from_millis(650);
        assert!(!lab.should_request_display_frame(t_ready, false));

        // Hovering row 2 animates smoothly and stops requesting frames once settled.
        assert!(
            lab.right_panel
                .set_inspector_file_hover(2, true, t_ready, lab.shell_mode, false)
        );
        assert!(
            !lab.right_panel
                .set_inspector_file_hover(2, true, t_ready, lab.shell_mode, false)
        );
        assert!(lab.should_request_display_frame(t_ready, false));

        let t_mid = t_ready + Duration::from_millis(65);
        let (_, h_mid) = lab.right_panel.sample_inspector_file_state(2, t_mid, false);
        assert!(h_mid > 0.0 && h_mid < 1.0);

        // Mid-flight unhover reverses smoothly without snapping.
        assert!(
            lab.right_panel
                .set_inspector_file_hover(2, false, t_mid, lab.shell_mode, false)
        );
        let (_, h_turn) = lab.right_panel.sample_inspector_file_state(2, t_mid, false);
        assert!((h_turn - h_mid).abs() < 1e-4);

        let t_hover_done = t_mid + Duration::from_millis(200);
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(2, t_hover_done, false)
                .1,
            0.0
        );
        assert!(!lab.should_request_display_frame(t_hover_done, false));

        // Selected row keeps its selected tint/border/icon stable even when hovered.
        let sel_rest = compute_inspector_file_row_visuals(&p, selected_ink, 1.0, 0.0);
        let sel_hover = compute_inspector_file_row_visuals(&p, selected_ink, 1.0, 1.0);
        assert_eq!(sel_rest, sel_hover);

        // Crisp and reduced hover snap immediately with zero animation frames.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_hover_done, false);
        assert!(lab.right_panel.set_inspector_file_hover(
            3,
            true,
            t_hover_done,
            lab.shell_mode,
            false
        ));
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(3, t_hover_done, false)
                .1,
            1.0
        );
        assert!(!lab.should_request_display_frame(t_hover_done, false));

        assert!(lab.right_panel.set_inspector_file_hover(
            3,
            false,
            t_hover_done,
            ShellMotionMode::Fluid,
            true
        ));
        assert_eq!(
            lab.right_panel
                .sample_inspector_file_state(3, t_hover_done, true)
                .1,
            0.0
        );
        assert!(!lab.should_request_display_frame(t_hover_done, true));
    }
}
