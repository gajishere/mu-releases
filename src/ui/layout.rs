use std::time::{Duration, Instant};

use crate::config::{LayoutSettings, UiDensity};
use crate::ui::motion::{MotionSpec, SidebarTrack};

/// Outer inset (px) between floating side panes (Sessions rail, Workspace Inspector)
/// and the window/body edges.
pub const PANE_INSET_PX: f32 = 10.0;

/// Corner radius (px) of floating side panes (Sessions rail, Workspace Inspector).
pub const PANE_RADIUS_PX: f32 = 18.0;

/// Extra offscreen gap (px) beyond the viewport edge when a floating sheet is fully closed
/// so its drop shadow clears the edge cleanly.
pub const PANE_OFFSCREEN_GAP_PX: f32 = 16.0;

/// Maximum width (px) of the centered transcript and composer column.
pub const MAIN_COLUMN_MAX_WIDTH_PX: f32 = 740.0;

/// Minimum sessions rail width (px) at which a session row still displays a legible title,
/// age/live indicator, pin star, and delete button without clipping or overlap across all
/// densities (including Relaxed padding).
pub const MIN_SESSIONS_WIDTH_PX: f32 = 220.0;

/// Maximum sessions rail width (px) on wide viewports; further bounded by
/// `MAX_SESSIONS_VIEWPORT_RATIO` and `MIN_TRANSCRIPT_WIDTH_PX`.
pub const MAX_SESSIONS_WIDTH_PX: f32 = 440.0;

/// Sessions rail may never exceed 40% of the window width.
pub const MAX_SESSIONS_VIEWPORT_RATIO: f32 = 0.40;

/// Minimum width (px) guaranteed to the center transcript column alongside docked floating panes.
pub const MIN_TRANSCRIPT_WIDTH_PX: f32 = 400.0;

/// Default width (px) of the floating right-hand Workspace Inspector column.
pub const DEFAULT_INSPECTOR_WIDTH_PX: f32 = 244.0;

/// Minimum width (px) of the Workspace Inspector column when resized.
pub const MIN_INSPECTOR_WIDTH_PX: f32 = 220.0;

/// Maximum width (px) of the Workspace Inspector column when resized.
pub const MAX_INSPECTOR_WIDTH_PX: f32 = 360.0;

/// Legacy horizontal gutter (px) retained for fallback callers; floating inspector geometry uses
/// `PANE_INSET_PX` plus dynamic `DockedPaneSlides::content_pad_x`.
pub const INSPECTOR_GUTTER_PX: f32 = 32.0;

/// Default widths (px) of the right-hand contextual drawers on normal/wide desktop viewports.
pub const DEFAULT_DIFF_DRAWER_WIDTH_PX: f32 = 420.0;
pub const DEFAULT_FILES_DRAWER_WIDTH_PX: f32 = 440.0;
pub const DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX: f32 = 450.0;

/// Minimum comfortable width (px) for contextual right-hand drawers before proportional fallback.
pub const MIN_SIDE_DRAWER_WIDTH_PX: f32 = 280.0;

/// Maximum share of post-rail width used for the fallback drawer floor on very narrow viewports.
pub const MAX_SIDE_DRAWER_REMAINING_RATIO: f32 = 0.45;

/// Hard ceiling share of post-rail width for contextual drawers so transcript never collapses.
pub const MAX_SIDE_DRAWER_HARD_RATIO: f32 = 0.55;

/// Default desktop dimensions (px) of the Settings modal when viewport space permits.
pub const DEFAULT_SETTINGS_MODAL_WIDTH_PX: f32 = 760.0;
pub const DEFAULT_SETTINGS_MODAL_HEIGHT_PX: f32 = 540.0;
pub const DEFAULT_SETTINGS_NAV_WIDTH_PX: f32 = 176.0;
pub const COMPACT_SETTINGS_NAV_WIDTH_PX: f32 = 148.0;
pub const SETTINGS_STACKED_NAV_THRESHOLD_PX: f32 = 540.0;

/// Minimum logical viewport width (px) at which the floating Sessions rail can stay docked
/// alongside a `MIN_TRANSCRIPT_WIDTH_PX` center column (`220 + 10 + 400 = 630`, usable at 650px).
pub const COMPACT_SESSIONS_DOCK_MIN_WIDTH_PX: f32 =
    MIN_SESSIONS_WIDTH_PX + PANE_INSET_PX + MIN_TRANSCRIPT_WIDTH_PX;

/// Minimum logical viewport width (px) at which the floating Inspector can stay docked alone
/// alongside a `MIN_TRANSCRIPT_WIDTH_PX` center column (`220 + 10 + 400 = 630`, usable at 650px).
pub const COMPACT_INSPECTOR_DOCK_MIN_WIDTH_PX: f32 =
    MIN_INSPECTOR_WIDTH_PX + PANE_INSET_PX + MIN_TRANSCRIPT_WIDTH_PX;

/// Minimum logical viewport width (px) at which BOTH the floating Sessions rail and Workspace
/// Inspector can stay docked simultaneously at default widths without squeezing center below
/// `MIN_TRANSCRIPT_WIDTH_PX` (`268 + 10 + 400 + 244 + 10 = 932`, usable at 960px).
pub const WIDE_BOTH_PANES_MIN_WIDTH_PX: f32 = 268.0
    + PANE_INSET_PX
    + MIN_TRANSCRIPT_WIDTH_PX
    + DEFAULT_INSPECTOR_WIDTH_PX
    + PANE_INSET_PX;

/// Reserved width (px) for platform window controls (Minimize/Maximize/Close) and titlebar
/// edge inset so narrow desktop titlebars never push window buttons off-screen.
pub const TITLEBAR_WINDOW_CONTROLS_RESERVE_PX: f32 = 120.0;

/// Transient overlay pane manually opened while the viewport is too narrow to dock it inline.
/// Never persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactOverlayPane {
    Sessions,
    Inspector,
}

/// Effective render placement for a workspace side pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanePlacement {
    Hidden,
    Docked,
    Overlay,
}

impl PanePlacement {
    pub fn is_visible(self) -> bool {
        !matches!(self, Self::Hidden)
    }

    pub fn is_docked(self) -> bool {
        matches!(self, Self::Docked)
    }

    pub fn is_overlay(self) -> bool {
        matches!(self, Self::Overlay)
    }
}

/// Render-time responsive pane plan computed purely from viewport width and user preferences.
/// Never mutates or persists `sessions_open` or `inspector_open`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResponsivePanePlan {
    pub sessions: PanePlacement,
    pub inspector: PanePlacement,
    pub sessions_overlay_width_px: f32,
    pub inspector_overlay_width_px: f32,
    /// True when the viewport is narrower than `COMPACT_SESSIONS_DOCK_MIN_WIDTH_PX` (630px),
    /// signaling compact chrome padding, stacked composer footer, and very-narrow overlay fallback.
    pub compact_viewport: bool,
}

impl ResponsivePanePlan {
    pub fn can_dock_sessions(viewport_width: f32) -> bool {
        let vw = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        vw >= COMPACT_SESSIONS_DOCK_MIN_WIDTH_PX
    }

    pub fn can_dock_inspector(viewport_width: f32, sessions_docked: bool) -> bool {
        let vw = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        if sessions_docked {
            vw >= WIDE_BOTH_PANES_MIN_WIDTH_PX
        } else {
            vw >= COMPACT_INSPECTOR_DOCK_MIN_WIDTH_PX
        }
    }

    pub fn resolve(
        viewport_width: f32,
        sessions_open: bool,
        inspector_open: bool,
        other_right_panel_open: bool,
        compact_overlay: Option<CompactOverlayPane>,
        preferred_sessions_width: f32,
        preferred_inspector_width: f32,
    ) -> Self {
        let vw = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        let compact_viewport = !Self::can_dock_sessions(vw);
        let sessions_can_dock = !compact_viewport;
        let sessions = if sessions_can_dock {
            if sessions_open {
                PanePlacement::Docked
            } else {
                PanePlacement::Hidden
            }
        } else if compact_overlay == Some(CompactOverlayPane::Sessions) {
            PanePlacement::Overlay
        } else {
            PanePlacement::Hidden
        };

        let sessions_docked = sessions.is_docked();
        let inspector_can_dock = Self::can_dock_inspector(vw, sessions_docked);
        let inspector_can_dock_alone = Self::can_dock_inspector(vw, false);
        let inspector = if other_right_panel_open {
            PanePlacement::Hidden
        } else if inspector_can_dock {
            if inspector_open {
                PanePlacement::Docked
            } else {
                PanePlacement::Hidden
            }
        } else if !inspector_can_dock_alone
            && compact_overlay == Some(CompactOverlayPane::Inspector)
        {
            PanePlacement::Overlay
        } else {
            PanePlacement::Hidden
        };

        let max_overlay_w = (vw - 48.0).max(200.0).min(vw);
        let pref_s = if preferred_sessions_width.is_finite() {
            preferred_sessions_width.max(MIN_SESSIONS_WIDTH_PX)
        } else {
            MIN_SESSIONS_WIDTH_PX
        };
        let pref_i = if preferred_inspector_width.is_finite() {
            preferred_inspector_width.max(MIN_INSPECTOR_WIDTH_PX)
        } else {
            DEFAULT_INSPECTOR_WIDTH_PX
        };
        let sessions_overlay_width_px = pref_s.min(max_overlay_w).round();
        let inspector_overlay_width_px = pref_i.min(max_overlay_w).round();

        Self {
            sessions,
            inspector,
            sessions_overlay_width_px,
            inspector_overlay_width_px,
            compact_viewport,
        }
    }
}

/// Responsive sizing for top titlebar content so narrow windows shrink/elide the workspace path
/// and title while keeping platform window controls (min/max/close) always visible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TopBarLayout {
    pub content_max_width_px: f32,
    pub title_max_width_px: f32,
    pub workdir_label_max_width_px: f32,
    pub notice_max_width_px: f32,
    pub show_live_label: bool,
    pub show_compact_label: bool,
    pub show_status_notice: bool,
    pub compact_gap: bool,
}

impl TopBarLayout {
    pub fn for_viewport(viewport_width: f32) -> Self {
        let vw = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        let content_max_width_px = (vw - TITLEBAR_WINDOW_CONTROLS_RESERVE_PX).max(160.0).floor();
        if vw >= 960.0 {
            Self {
                content_max_width_px,
                title_max_width_px: 360.0,
                workdir_label_max_width_px: 220.0,
                notice_max_width_px: 480.0,
                show_live_label: true,
                show_compact_label: true,
                show_status_notice: true,
                compact_gap: false,
            }
        } else if vw >= 700.0 {
            Self {
                content_max_width_px,
                title_max_width_px: 200.0,
                workdir_label_max_width_px: 140.0,
                notice_max_width_px: 180.0,
                show_live_label: true,
                show_compact_label: true,
                show_status_notice: true,
                compact_gap: false,
            }
        } else {
            Self {
                content_max_width_px,
                title_max_width_px: (vw - 380.0).clamp(72.0, 140.0).floor(),
                workdir_label_max_width_px: (vw - 410.0).clamp(48.0, 110.0).floor(),
                notice_max_width_px: 100.0,
                show_live_label: vw >= 560.0,
                show_compact_label: false,
                show_status_notice: false,
                compact_gap: true,
            }
        }
    }
}

/// Responsive dimensions for the Settings modal clamped to the current desktop viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingsModalLayout {
    pub backdrop_pad_px: f32,
    pub modal_width_px: f32,
    pub modal_height_px: f32,
    pub nav_width_px: f32,
    pub stacked_nav: bool,
    pub content_pad_px: f32,
}

impl SettingsModalLayout {
    pub fn for_viewport(viewport_width: f32, viewport_height: f32) -> Self {
        let vw = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        let vh = if viewport_height.is_finite() {
            viewport_height.max(0.0)
        } else {
            0.0
        };

        let backdrop_pad_px = if vw >= 840.0 && vh >= 620.0 {
            24.0
        } else if vw >= 560.0 && vh >= 440.0 {
            12.0
        } else {
            8.0
        };

        let avail_w = (vw - backdrop_pad_px * 2.0).max(0.0);
        let avail_h = (vh - backdrop_pad_px * 2.0).max(0.0);
        let modal_width_px = avail_w.min(DEFAULT_SETTINGS_MODAL_WIDTH_PX).floor();
        let modal_height_px = avail_h.min(DEFAULT_SETTINGS_MODAL_HEIGHT_PX).floor();

        let stacked_nav = modal_width_px < SETTINGS_STACKED_NAV_THRESHOLD_PX;
        let nav_width_px = if stacked_nav {
            0.0
        } else if modal_width_px >= 640.0 {
            DEFAULT_SETTINGS_NAV_WIDTH_PX
        } else {
            COMPACT_SETTINGS_NAV_WIDTH_PX
        };
        let content_pad_px = if modal_width_px >= 640.0 { 20.0 } else { 14.0 };

        Self {
            backdrop_pad_px,
            modal_width_px,
            modal_height_px,
            nav_width_px,
            stacked_nav,
            content_pad_px,
        }
    }
}

/// Computes an adaptive width for contextual right-hand drawers (Diff, Files, Live View)
/// so wide viewports keep their full preferred width while narrow/snapped viewports yield
/// width to protect the center transcript without collapsing drawer usability.
pub fn side_drawer_width_for_viewport(
    preferred_width: f32,
    viewport_width: f32,
    sessions_px: f32,
) -> f32 {
    let preferred = if preferred_width.is_finite() {
        preferred_width.max(0.0)
    } else {
        0.0
    };
    let viewport = if viewport_width.is_finite() {
        viewport_width.max(0.0)
    } else {
        0.0
    };
    let sessions = if sessions_px.is_finite() {
        sessions_px.max(0.0)
    } else {
        0.0
    };
    let remaining = (viewport - sessions).max(0.0);
    if remaining <= 0.0 || preferred <= 0.0 {
        return 0.0;
    }
    let by_transcript = (remaining - MIN_TRANSCRIPT_WIDTH_PX).max(0.0);
    let min_usable = MIN_SIDE_DRAWER_WIDTH_PX.min(remaining * MAX_SIDE_DRAWER_REMAINING_RATIO);
    let max_allowed = by_transcript
        .max(min_usable)
        .min(remaining * MAX_SIDE_DRAWER_HARD_RATIO);
    preferred.min(max_allowed).round()
}

/// Width (px) of the drag handle hit area centred over a resizable pane edge.
/// Positioned absolutely so it takes no layout space.
pub const DIVIDER_WIDTH_PX: f32 = 6.0;

/// Minimum pointer movement (px) from the press point before a drag creates a custom width.
pub const DRAG_THRESHOLD_PX: f32 = 3.0;

/// Step increment (px) for keyboard/button pane width adjustments.
#[allow(dead_code)]
pub const WIDTH_STEP_PX: f32 = 20.0;

/// Baseline flex gap (px) between transcript entries in `render_flight_log` (`gap_6()` = 24px).
pub const BASE_TRANSCRIPT_TURN_GAP_PX: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneSide {
    Sessions,
    Inspector,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveDividerDrag {
    pub side: PaneSide,
    pub start_x: f32,
    pub start_width: f32,
    pub density: UiDensity,
    pub initial_custom_width: Option<f32>,
    pub moved_past_threshold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveLayoutWidths {
    pub sessions_px: f32,
    pub transcript_px: f32,
    pub clamped: bool,
}

/// Spacing metrics driven by `UiDensity`.
/// Font sizes are intentionally untouched; `UiDensity::Default` matches the app's
/// pre-existing hard-coded pixel spacing values exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutDensityMetrics {
    pub rail_header_px: f32,
    pub rail_header_pt: f32,
    pub rail_header_pb: f32,
    pub session_list_px: f32,
    pub session_list_pb: f32,
    pub session_group_gap: f32,
    pub session_item_gap: f32,
    pub session_row_pl: f32,
    pub session_row_pr: f32,
    pub session_row_py: f32,
    pub session_row_inner_gap: f32,
    pub session_indicator_inset_y: f32,
    pub transcript_turn_gap: f32,
    pub transcript_prompt_extra_top: f32,
    pub transcript_prompt_px: f32,
    pub transcript_prompt_py: f32,
    pub transcript_prompt_gap: f32,
    pub transcript_agent_gap: f32,
}

impl LayoutDensityMetrics {
    pub fn for_density(density: UiDensity) -> Self {
        match density {
            UiDensity::Compact => Self {
                rail_header_px: 8.0,
                rail_header_pt: 8.0,
                rail_header_pb: 6.0,
                session_list_px: 6.0,
                session_list_pb: 6.0,
                session_group_gap: 5.0,
                session_item_gap: 2.0,
                session_row_pl: 10.0,
                session_row_pr: 6.0,
                session_row_py: 6.0,
                session_row_inner_gap: 2.0,
                session_indicator_inset_y: 7.0,
                transcript_turn_gap: 16.0,
                transcript_prompt_extra_top: 4.0,
                transcript_prompt_px: 12.0,
                transcript_prompt_py: 8.0,
                transcript_prompt_gap: 6.0,
                transcript_agent_gap: 7.0,
            },
            UiDensity::Default => Self {
                rail_header_px: 10.0,
                rail_header_pt: 10.0,
                rail_header_pb: 8.0,
                session_list_px: 8.0,
                session_list_pb: 8.0,
                session_group_gap: 8.0,
                session_item_gap: 4.0,
                session_row_pl: 12.0,
                session_row_pr: 8.0,
                session_row_py: 9.0,
                session_row_inner_gap: 4.0,
                session_indicator_inset_y: 10.0,
                transcript_turn_gap: 24.0,
                transcript_prompt_extra_top: 8.0,
                transcript_prompt_px: 16.0,
                transcript_prompt_py: 12.0,
                transcript_prompt_gap: 8.0,
                transcript_agent_gap: 10.0,
            },
            UiDensity::Relaxed => Self {
                rail_header_px: 12.0,
                rail_header_pt: 12.0,
                rail_header_pb: 10.0,
                session_list_px: 10.0,
                session_list_pb: 10.0,
                session_group_gap: 12.0,
                session_item_gap: 6.0,
                session_row_pl: 14.0,
                session_row_pr: 10.0,
                session_row_py: 12.0,
                session_row_inner_gap: 6.0,
                session_indicator_inset_y: 13.0,
                transcript_turn_gap: 34.0,
                transcript_prompt_extra_top: 12.0,
                transcript_prompt_px: 20.0,
                transcript_prompt_py: 16.0,
                transcript_prompt_gap: 10.0,
                transcript_agent_gap: 14.0,
            },
            UiDensity::Ultra => Self {
                rail_header_px: 5.0,
                rail_header_pt: 5.0,
                rail_header_pb: 4.0,
                session_list_px: 4.0,
                session_list_pb: 4.0,
                session_group_gap: 5.0,
                session_item_gap: 2.0,
                session_row_pl: 5.0,
                session_row_pr: 4.0,
                session_row_py: 5.0,
                session_row_inner_gap: 2.0,
                session_indicator_inset_y: 5.0,
                transcript_turn_gap: 13.0,
                transcript_prompt_extra_top: 5.0,
                transcript_prompt_px: 8.0,
                transcript_prompt_py: 6.0,
                transcript_prompt_gap: 4.0,
                transcript_agent_gap: 5.0,
            },
            UiDensity::Spacious => Self {
                rail_header_px: 16.0,
                rail_header_pt: 16.0,
                rail_header_pb: 13.0,
                session_list_px: 13.0,
                session_list_pb: 13.0,
                session_group_gap: 16.0,
                session_item_gap: 8.0,
                session_row_pl: 18.0,
                session_row_pr: 13.0,
                session_row_py: 16.0,
                session_row_inner_gap: 8.0,
                session_indicator_inset_y: 17.0,
                transcript_turn_gap: 44.0,
                transcript_prompt_extra_top: 16.0,
                transcript_prompt_px: 26.0,
                transcript_prompt_py: 21.0,
                transcript_prompt_gap: 13.0,
                transcript_agent_gap: 18.0,
            },
        }
    }

    /// Top margin delta (px) applied to non-first transcript entries so the effective
    /// vertical gap between turns matches `self.transcript_turn_gap` on top of the
    /// container's baseline `BASE_TRANSCRIPT_TURN_GAP_PX`.
    pub fn transcript_turn_top_margin_delta(&self) -> f32 {
        self.transcript_turn_gap - BASE_TRANSCRIPT_TURN_GAP_PX
    }

    /// Top margin (px) applied to non-first prompt entries (combines the extra prompt
    /// separation with the density turn-gap delta).
    pub fn transcript_prompt_top_margin(&self) -> f32 {
        self.transcript_prompt_extra_top + self.transcript_turn_top_margin_delta()
    }
}

/// Sanitizes and clamps a persisted or input preferred sessions width.
/// - `NaN` returns `None` (falls back to the density default).
/// - `+inf` / `-inf` clamp to `MAX_SESSIONS_WIDTH_PX` / `MIN_SESSIONS_WIDTH_PX`.
/// - Finite values clamp to `[MIN_SESSIONS_WIDTH_PX, MAX_SESSIONS_WIDTH_PX]` and round to whole px.
pub fn clamp_preferred_width(raw: f32) -> Option<f32> {
    if raw.is_nan() {
        return None;
    }
    if raw.is_infinite() {
        return Some(if raw.is_sign_positive() {
            MAX_SESSIONS_WIDTH_PX
        } else {
            MIN_SESSIONS_WIDTH_PX
        });
    }
    Some(raw.clamp(MIN_SESSIONS_WIDTH_PX, MAX_SESSIONS_WIDTH_PX).round())
}

/// Sanitizes and clamps a persisted or input preferred inspector width.
/// - `NaN` returns `None` (falls back to `DEFAULT_INSPECTOR_WIDTH_PX`).
/// - `+inf` / `-inf` clamp to `MAX_INSPECTOR_WIDTH_PX` / `MIN_INSPECTOR_WIDTH_PX`.
/// - Finite values clamp to `[MIN_INSPECTOR_WIDTH_PX, MAX_INSPECTOR_WIDTH_PX]` and round to whole px.
pub fn clamp_inspector_width(raw: f32) -> Option<f32> {
    if raw.is_nan() {
        return None;
    }
    if raw.is_infinite() {
        return Some(if raw.is_sign_positive() {
            MAX_INSPECTOR_WIDTH_PX
        } else {
            MIN_INSPECTOR_WIDTH_PX
        });
    }
    Some(
        raw.clamp(MIN_INSPECTOR_WIDTH_PX, MAX_INSPECTOR_WIDTH_PX)
            .round(),
    )
}

/// Computes `(sessions_open, inspector_open)` to restore when exiting Focus mode.
/// The inspector only comes back if the pre-focus snapshot had it open AND no
/// mutually exclusive side panel (Diff, Files, Live View) is currently open.
pub fn restore_after_focus(snapshot: (bool, bool), other_panel_open: bool) -> (bool, bool) {
    (snapshot.0, snapshot.1 && !other_panel_open)
}

/// Per-frame geometry for the docked floating sessions rail slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockedRailSlideGeometry {
    /// Actual width (px) of the floating rail sheet (excluding outer `PANE_INSET_PX`).
    pub rail_content_w: f32,
    /// Live horizontal space reserved by the rail (`(rail_content_w + PANE_INSET_PX) * progress`).
    pub clip_w: f32,
    /// Actual floating sheet left offset relative to body (px), interpolated from
    /// `-(rail_content_w + PANE_OFFSCREEN_GAP_PX)` at `progress == 0.0` to `+PANE_INSET_PX`
    /// at `progress == 1.0`.
    pub content_shift_x: f32,
    /// True while the docked rail slide is actively animating this frame.
    pub animating: bool,
    /// Live transcript/composer column width (px) capped at `MAIN_COLUMN_MAX_WIDTH_PX` while
    /// animating (`None` when settled so normal responsive `.w_full().max_w(740.)` layout applies).
    pub locked_column_w: Option<f32>,
}

/// Computes the per-frame floating sessions rail geometry and smooth live column width.
///
/// While `animating` is `true`, `locked_column_w` tracks the live usable width (capped at
/// `MAIN_COLUMN_MAX_WIDTH_PX`) without target-width snapping; when settled, it is `None`.
#[allow(dead_code)]
pub fn compute_docked_rail_slide_geometry(
    viewport_w: f32,
    rail_content_w: f32,
    progress: f32,
    animating: bool,
    left_pad: f32,
    right_pad: f32,
    right_drawer_w: f32,
) -> DockedRailSlideGeometry {
    let vw = sanitize_non_neg(viewport_w);
    let rail_w = sanitize_non_neg(rail_content_w);
    let u = sanitize_unit(progress);
    let rail_footprint = if rail_w > 0.0 {
        rail_w + PANE_INSET_PX
    } else {
        0.0
    };
    let clip_w = (rail_footprint * u).clamp(0.0, rail_footprint);
    let closed_offset = -(rail_w + PANE_OFFSCREEN_GAP_PX);
    let content_shift_x = closed_offset + (PANE_INSET_PX - closed_offset) * u;
    let locked_column_w = if animating {
        let lp = sanitize_non_neg(left_pad);
        let rp = sanitize_non_neg(right_pad);
        let rd = sanitize_non_neg(right_drawer_w);
        let live_usable_w = (vw - clip_w - rd - lp - rp).max(0.0);
        Some(live_usable_w.min(crate::ui::theme::column_width()))
    } else {
        None
    };

    DockedRailSlideGeometry {
        rail_content_w: rail_w,
        clip_w,
        content_shift_x,
        animating,
        locked_column_w,
    }
}

/// Per-frame geometry for the docked floating right inspector slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockedInspectorSlideGeometry {
    /// True if the docked inspector must stay in the element tree this frame (open or closing).
    pub visible: bool,
    /// True while the docked inspector slide is actively animating this frame.
    pub animating: bool,
    /// True while the docked inspector is playing its closing slide.
    pub closing: bool,
    /// Eased progress in `0.0..=1.0` (`0.0` = hidden, `1.0` = fully open).
    pub progress: f32,
    /// Actual width (px) of the floating inspector sheet (excluding outer `PANE_INSET_PX`).
    pub sheet_w: f32,
    /// Horizontal offset from the right edge (px), interpolated from
    /// `-(sheet_w + PANE_OFFSCREEN_GAP_PX)` at `progress == 0.0` to `+edge` (`PANE_INSET_PX`)
    /// at `progress == 1.0`.
    pub right_offset_px: f32,
    /// Animated right padding (px) reserved by the transcript and composer for the inspector:
    /// `(sheet_w + edge) * progress + content_pad_x`.
    pub right_pad_px: f32,
}

/// Per-frame geometry for a docked right-side flex drawer (Diff, Files, Live View).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockedDrawerSlideGeometry {
    /// True if the drawer must stay rendered this frame (open or still playing its closing slide).
    pub visible: bool,
    /// True while the drawer slide is actively animating this frame.
    pub animating: bool,
    /// Full open width (px) of the drawer's inner content container.
    pub open_w: f32,
    /// Animated outer clip width (px) in `0.0..=open_w`.
    pub clip_w: f32,
    /// Eased progress in `0.0..=1.0`.
    pub progress: f32,
}

/// Inputs for computing the combined per-frame geometry of all docked side panes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockedPaneSlideInput {
    pub viewport_w: f32,
    pub inspector_edge_px: f32,
    // Left sessions rail
    pub rail_open_w: f32,
    pub rail_progress: f32,
    pub rail_animating: bool,
    // Docked right inspector
    pub inspector_open_w: f32,
    pub inspector_target_open: bool,
    pub inspector_progress: f32,
    pub inspector_animating: bool,
    // Right drawers (Diff, Files, Live View)
    pub diff_open_w: f32,
    pub diff_target_open: bool,
    pub diff_progress: f32,
    pub diff_animating: bool,
    pub files_open_w: f32,
    pub files_target_open: bool,
    pub files_progress: f32,
    pub files_animating: bool,
    pub live_view_open_w: f32,
    pub live_view_target_open: bool,
    pub live_view_progress: f32,
    pub live_view_animating: bool,
}

/// Combined per-frame slide geometry for all docked panes (floating left sessions rail,
/// floating right inspector, and right contextual drawers) plus smooth center padding and sizing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockedPaneSlides {
    pub rail: DockedRailSlideGeometry,
    pub inspector: DockedInspectorSlideGeometry,
    pub diff: DockedDrawerSlideGeometry,
    pub files: DockedDrawerSlideGeometry,
    pub live_view: DockedDrawerSlideGeometry,
    /// True when any docked pane track is actively animating this frame.
    pub any_animating: bool,
    /// Smooth horizontal center padding (px) interpolated continuously across `14.0..=24.0`
    /// as available center width (after live pane footprints and contextual drawers) varies
    /// across `440.0..=560.0`.
    pub content_pad_x: f32,
    /// True usable center column width (px) capped at `MAIN_COLUMN_MAX_WIDTH_PX`, available
    /// at all times (both animating and settled) for responsive layout such as the composer footer.
    pub column_w: f32,
    /// Live transcript/composer column width (px) capped at `MAIN_COLUMN_MAX_WIDTH_PX` while
    /// any docked pane is animating (`None` when all tracks are settled so standard responsive
    /// `.w_full().max_w(740).mx_auto()` applies identically).
    pub locked_column_w: Option<f32>,
    /// Continuous centered left margin (px) inside the padded center region while
    /// `locked_column_w` is `Some` (`None` when all tracks are settled so `.mx_auto()` applies).
    pub locked_column_margin_left: Option<f32>,
}

fn sanitize_non_neg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn drawer_slide_geometry(
    open_w: f32,
    target_open: bool,
    progress: f32,
    animating: bool,
) -> DockedDrawerSlideGeometry {
    let w = sanitize_non_neg(open_w);
    let u = sanitize_unit(progress);
    DockedDrawerSlideGeometry {
        visible: target_open || animating,
        animating,
        open_w: w,
        clip_w: (w * u).clamp(0.0, w),
        progress: u,
    }
}

/// Computes the combined per-frame geometry for the docked floating left rail, floating right
/// inspector, and right contextual drawers, together with smooth `content_pad_x` and continuous
/// live column width/margin without target-width snapping.
///
/// While any track is animating, `locked_column_w` and `locked_column_margin_left` track the live
/// usable center width (capped at `MAIN_COLUMN_MAX_WIDTH_PX`) and its centered margin so width
/// and position evolve continuously with zero jump on frame 0, on mid-flight reversal, with
/// contextual drawers, or on settle. Once all tracks settle, both are `None` so standard
/// responsive `.w_full().max_w(740).mx_auto()` sizing matches identically.
pub fn compute_docked_pane_slides(input: DockedPaneSlideInput) -> DockedPaneSlides {
    let vw = sanitize_non_neg(input.viewport_w);
    let edge = sanitize_non_neg(input.inspector_edge_px);

    let rail_pref_w = sanitize_non_neg(input.rail_open_w);
    let rail_u = sanitize_unit(input.rail_progress);
    let insp_pref_w = sanitize_non_neg(input.inspector_open_w);
    let insp_u = sanitize_unit(input.inspector_progress);

    // Cap rail against live inspector minimum footprint so wide custom widths cannot squeeze
    // the center below MIN_TRANSCRIPT_WIDTH_PX or jump when opening/closing the inspector.
    let insp_min_footprint = if insp_pref_w > 0.0 {
        (insp_pref_w.min(MIN_INSPECTOR_WIDTH_PX) + edge) * insp_u
    } else {
        0.0
    };
    let rail_w = if rail_pref_w > 0.0 {
        let rail_min = rail_pref_w.min(MIN_SESSIONS_WIDTH_PX);
        let rail_cap =
            (vw - PANE_INSET_PX - MIN_TRANSCRIPT_WIDTH_PX - insp_min_footprint).max(rail_min);
        rail_pref_w.min(rail_cap)
    } else {
        0.0
    };
    let rail_footprint = if rail_w > 0.0 {
        rail_w + PANE_INSET_PX
    } else {
        0.0
    };
    // Round the animating rail footprint width to whole logical pixels so the renderer's
    // independent rounding of `rail_clip_w` (+Δ) and `locked_column_margin_left` (-0.5*Δ)
    // cannot alternate backward by 1 device pixel in the slow spring tail (for all scale >= 1,
    // floor(s) >= ceil(0.5*s)).
    let rail_clip_w = if input.rail_animating {
        (rail_footprint * rail_u).round().clamp(0.0, rail_footprint)
    } else {
        (rail_footprint * rail_u).clamp(0.0, rail_footprint)
    };
    let rail_closed_offset = -(rail_w + PANE_OFFSCREEN_GAP_PX);
    let rail_shift_x = rail_closed_offset + (PANE_INSET_PX - rail_closed_offset) * rail_u;

    let diff = drawer_slide_geometry(
        input.diff_open_w,
        input.diff_target_open,
        input.diff_progress,
        input.diff_animating,
    );
    let files = drawer_slide_geometry(
        input.files_open_w,
        input.files_target_open,
        input.files_progress,
        input.files_animating,
    );
    let live_view = drawer_slide_geometry(
        input.live_view_open_w,
        input.live_view_target_open,
        input.live_view_progress,
        input.live_view_animating,
    );

    // Cap inspector against live rail footprint + MIN_TRANSCRIPT_WIDTH_PX when feasible
    // (never below inspector min) so wide custom widths evolve smoothly without snapping.
    let insp_w = if insp_pref_w > 0.0 {
        let insp_min = insp_pref_w.min(MIN_INSPECTOR_WIDTH_PX);
        let insp_cap = (vw - rail_clip_w - edge - MIN_TRANSCRIPT_WIDTH_PX).max(insp_min);
        insp_pref_w.min(insp_cap)
    } else {
        0.0
    };
    let insp_footprint = if insp_w > 0.0 {
        (insp_w + edge) * insp_u
    } else {
        0.0
    };
    let insp_closed_offset = -(insp_w + PANE_OFFSCREEN_GAP_PX);
    let right_offset_px = insp_closed_offset + (edge - insp_closed_offset) * insp_u;

    let live_right_drawers = diff.clip_w + files.clip_w + live_view.clip_w;
    let remaining_center_w = (vw - rail_clip_w - insp_footprint - live_right_drawers).max(0.0);
    let pad_t = ((remaining_center_w - 440.0) / 120.0).clamp(0.0, 1.0);
    let content_pad_x = 14.0 + 10.0 * pad_t;
    let right_pad_px = insp_footprint + content_pad_x;

    let inspector = DockedInspectorSlideGeometry {
        visible: input.inspector_target_open || input.inspector_animating,
        animating: input.inspector_animating,
        closing: input.inspector_animating && !input.inspector_target_open,
        progress: insp_u,
        sheet_w: insp_w,
        right_offset_px,
        right_pad_px,
    };

    let any_animating = input.rail_animating
        || input.inspector_animating
        || input.diff_animating
        || input.files_animating
        || input.live_view_animating;

    let live_usable = (remaining_center_w - 2.0 * content_pad_x).max(0.0);
    let column_w = live_usable.min(crate::ui::theme::column_width());
    let (locked_column_w, locked_column_margin_left) = if any_animating {
        let margin_left = ((live_usable - column_w) * crate::ui::theme::column_share()).max(0.0);
        (Some(column_w), Some(margin_left))
    } else {
        (None, None)
    };

    let rail = DockedRailSlideGeometry {
        rail_content_w: rail_w,
        clip_w: rail_clip_w,
        content_shift_x: rail_shift_x,
        animating: input.rail_animating,
        locked_column_w,
    };

    DockedPaneSlides {
        rail,
        inspector,
        diff,
        files,
        live_view,
        any_animating,
        content_pad_x,
        column_w,
        locked_column_w,
        locked_column_margin_left,
    }
}

#[derive(Debug, Clone)]
pub struct LayoutState {
    pub sessions_open: bool,
    /// User's preferred custom sessions rail width (`None` uses `UiDensity::rail_width_px`).
    /// Never overwritten by temporary narrow-window clamping.
    pub custom_sessions_width: Option<f32>,
    /// User's preferred custom inspector width (`None` uses `DEFAULT_INSPECTOR_WIDTH_PX`).
    /// Never overwritten by temporary narrow-window clamping.
    pub custom_inspector_width: Option<f32>,
    /// When `Some((sessions_open, inspector_open))`, Focus mode is active and holds the
    /// pre-focus pane visibility snapshot. Never persisted.
    pub pre_focus: Option<(bool, bool)>,
    pub active_drag: Option<ActiveDividerDrag>,
    /// Tracks whether the active drag actually modified the persisted custom width.
    pub drag_dirty: bool,
    /// Last `sessions_anim_gen` observed during render; used to play open/close animations
    /// only when the generation actually changes.
    pub last_rendered_anim_gen: usize,
    /// Frame-driven eased progress track for the docked sessions rail slide.
    pub rail_track: SidebarTrack,
    /// Frame-driven eased progress track for the docked right inspector slide.
    pub inspector_track: SidebarTrack,
    /// Last docked-inspector visibility observed during render (`None` before the first frame so
    /// startup never animates).
    pub inspector_last_docked: Option<bool>,
    /// Frame-driven eased progress tracks for the docked right drawers.
    pub diff_track: SidebarTrack,
    pub files_track: SidebarTrack,
    pub live_view_track: SidebarTrack,
    /// Latest per-frame combined docked pane slide geometry computed during render.
    pub last_pane_slides: Option<DockedPaneSlides>,
    /// Transient overlay pane manually opened while the viewport is too narrow to dock it.
    /// Never persisted.
    pub compact_overlay: Option<CompactOverlayPane>,
    /// Last logical viewport width observed during render; used by toggle actions to decide
    /// whether a pane docks inline or opens as a transient compact overlay. Never persisted.
    pub last_viewport_width: f32,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            sessions_open: true,
            custom_sessions_width: None,
            custom_inspector_width: None,
            pre_focus: None,
            active_drag: None,
            drag_dirty: false,
            last_rendered_anim_gen: 0,
            rail_track: SidebarTrack::settled(true),
            inspector_track: SidebarTrack::settled(false),
            inspector_last_docked: None,
            diff_track: SidebarTrack::settled(false),
            files_track: SidebarTrack::settled(false),
            live_view_track: SidebarTrack::settled(false),
            last_pane_slides: None,
            compact_overlay: None,
            last_viewport_width: 1280.0,
        }
    }
}

impl LayoutState {
    pub fn from_settings(settings: &LayoutSettings) -> Self {
        Self {
            sessions_open: settings.sessions_open,
            custom_sessions_width: settings.sessions_width.and_then(clamp_preferred_width),
            custom_inspector_width: settings.inspector_width.and_then(clamp_inspector_width),
            pre_focus: None,
            active_drag: None,
            drag_dirty: false,
            last_rendered_anim_gen: 0,
            rail_track: SidebarTrack::settled(settings.sessions_open),
            inspector_track: SidebarTrack::settled(false),
            inspector_last_docked: None,
            diff_track: SidebarTrack::settled(false),
            files_track: SidebarTrack::settled(false),
            live_view_track: SidebarTrack::settled(false),
            last_pane_slides: None,
            compact_overlay: None,
            last_viewport_width: 1280.0,
        }
    }

    pub fn to_settings(&self) -> LayoutSettings {
        LayoutSettings {
            sessions_width: self.custom_sessions_width.and_then(clamp_preferred_width),
            inspector_width: self.custom_inspector_width.and_then(clamp_inspector_width),
            sessions_open: self.pre_focus.map_or(self.sessions_open, |(s, _)| s),
        }
    }

    pub fn is_focus_mode(&self) -> bool {
        self.pre_focus.is_some()
    }

    /// Enters Focus mode by recording the `(sessions_open, inspector_open)` snapshot.
    /// Idempotent: a second call while Focus is already active does not overwrite the snapshot.
    pub fn enter_focus(&mut self, sessions_open: bool, inspector_open: bool) -> bool {
        if self.pre_focus.is_some() {
            return false;
        }
        self.pre_focus = Some((sessions_open, inspector_open));
        true
    }

    /// Leaves Focus mode and returns the saved `(sessions_open, inspector_open)` snapshot.
    pub fn take_focus_snapshot(&mut self) -> Option<(bool, bool)> {
        self.pre_focus.take()
    }

    /// Clears Focus mode without restoring the snapshot (e.g. when the user explicitly opens a pane).
    pub fn clear_focus(&mut self) -> bool {
        self.pre_focus.take().is_some()
    }

    pub fn preferred_sessions_width(&self, density: UiDensity) -> f32 {
        self.custom_sessions_width
            .and_then(clamp_preferred_width)
            .unwrap_or_else(|| density.rail_width_px())
    }

    /// Synchronizes open/close rail animation state for the current render frame.
    /// Returns `(progress, animating)` where `progress` is in `0.0..=1.0` and `animating` is
    /// `true` only while a non-zero-duration slide is actively playing.
    pub fn sync_rail_animation(
        &mut self,
        anim_gen: usize,
        target_open: bool,
        motion: MotionSpec,
        now: Instant,
    ) -> (f32, bool) {
        if anim_gen != self.last_rendered_anim_gen {
            self.last_rendered_anim_gen = anim_gen;
            self.rail_track.set_open(target_open, now, motion);
        }
        self.rail_track.advance(now, motion)
    }

    pub fn is_rail_animating(&self) -> bool {
        self.rail_track.is_active()
    }

    pub fn cancel_rail_animation(&mut self) {
        self.rail_track.snap(self.sessions_open);
    }

    /// Records `anim_gen` as already handled without animating and snaps the track to `open`.
    /// Used while the rail cannot dock (compact viewport) so a generation bumped meanwhile does
    /// not replay on a later resize.
    pub fn settle_rail_animation(&mut self, anim_gen: usize, open: bool) {
        self.last_rendered_anim_gen = anim_gen;
        self.rail_track.snap(open);
    }

    /// Synchronizes the docked right inspector slide track for the current frame.
    /// The first observation always snaps without animating (startup state). Visibility changes
    /// with `animate == false` (e.g. a window resize flipping docked/overlay) also snap.
    /// Returns `(progress, animating)`.
    pub fn sync_inspector_animation(
        &mut self,
        target_docked: bool,
        animate: bool,
        motion: MotionSpec,
        now: Instant,
    ) -> (f32, bool) {
        match self.inspector_last_docked {
            None => {
                self.inspector_last_docked = Some(target_docked);
                self.inspector_track.snap(target_docked);
            }
            Some(prev) if prev != target_docked => {
                self.inspector_last_docked = Some(target_docked);
                if animate {
                    self.inspector_track.set_open(target_docked, now, motion);
                } else {
                    self.inspector_track.snap(target_docked);
                }
            }
            Some(_) => {}
        }
        self.inspector_track.advance(now, motion)
    }

    /// Snaps the docked inspector track immediately without animating (e.g. compact viewport).
    pub fn settle_inspector_animation(&mut self, docked: bool) {
        self.inspector_last_docked = Some(docked);
        self.inspector_track.snap(docked);
    }

    pub fn is_inspector_animating(&self) -> bool {
        self.inspector_track.is_active()
    }

    pub fn cancel_inspector_animation(&mut self) {
        let open = self.inspector_last_docked.unwrap_or(false);
        self.inspector_track.snap(open);
    }

    /// Maximum allowed effective width for the floating sessions rail at `viewport_width`,
    /// enforcing: `<= MAX_SESSIONS_WIDTH_PX`, `<= 40%` of viewport, and leaving at least
    /// `MIN_TRANSCRIPT_WIDTH_PX` for the center after accounting for `PANE_INSET_PX`.
    pub fn max_sessions_width_for_viewport(viewport_width: f32) -> f32 {
        let viewport = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        let by_ratio = viewport * MAX_SESSIONS_VIEWPORT_RATIO;
        let by_transcript = (viewport - PANE_INSET_PX - MIN_TRANSCRIPT_WIDTH_PX).max(0.0);
        MAX_SESSIONS_WIDTH_PX
            .min(by_ratio)
            .min(by_transcript)
            .max(0.0)
    }

    /// Effective sessions rail width when open.
    /// Clamps both default (`UiDensity::rail_width_px`) and custom widths to the viewport's
    /// transcript-safe budget while holding `MIN_SESSIONS_WIDTH_PX`, without mutating the
    /// user's persisted `custom_sessions_width` preference.
    pub fn open_sessions_width(&self, viewport_width: f32, density: UiDensity) -> f32 {
        let preferred = self.preferred_sessions_width(density);
        let max_allowed = Self::max_sessions_width_for_viewport(viewport_width);
        preferred.min(max_allowed).max(MIN_SESSIONS_WIDTH_PX).round()
    }

    pub fn effective_widths(
        &self,
        viewport_width: f32,
        density: UiDensity,
    ) -> EffectiveLayoutWidths {
        let viewport = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        if !self.sessions_open {
            return EffectiveLayoutWidths {
                sessions_px: 0.0,
                transcript_px: viewport,
                clamped: false,
            };
        }

        let eff = self.open_sessions_width(viewport, density);
        let pref = self.preferred_sessions_width(density);
        let clamped = (eff - pref.round()).abs() >= 1.0;
        let transcript = (viewport - eff - PANE_INSET_PX).max(0.0);

        EffectiveLayoutWidths {
            sessions_px: eff,
            transcript_px: transcript,
            clamped,
        }
    }

    /// Maximum allowed effective width for the floating inspector column at `viewport_width`,
    /// yielding to the sessions pane (`sessions_px` + `PANE_INSET_PX` when open), the inspector's
    /// own `PANE_INSET_PX`, and `MIN_TRANSCRIPT_WIDTH_PX`.
    pub fn max_inspector_width_for_viewport(viewport_width: f32, sessions_px: f32) -> f32 {
        let viewport = if viewport_width.is_finite() {
            viewport_width.max(0.0)
        } else {
            0.0
        };
        let sessions = if sessions_px.is_finite() {
            sessions_px.max(0.0)
        } else {
            0.0
        };
        let sessions_footprint = if sessions > 0.0 {
            sessions + PANE_INSET_PX
        } else {
            0.0
        };
        let by_transcript =
            (viewport - sessions_footprint - PANE_INSET_PX - MIN_TRANSCRIPT_WIDTH_PX).max(0.0);
        MAX_INSPECTOR_WIDTH_PX.min(by_transcript).max(0.0)
    }

    /// Effective inspector width when open.
    /// Clamps both default (`DEFAULT_INSPECTOR_WIDTH_PX`) and custom widths to the viewport's
    /// transcript-safe budget while holding `MIN_INSPECTOR_WIDTH_PX`, without mutating the
    /// user's persisted `custom_inspector_width` preference.
    pub fn open_inspector_width(&self, viewport_width: f32, sessions_px: f32) -> f32 {
        let preferred = self
            .custom_inspector_width
            .and_then(clamp_inspector_width)
            .unwrap_or(DEFAULT_INSPECTOR_WIDTH_PX);
        let max_allowed = Self::max_inspector_width_for_viewport(viewport_width, sessions_px);
        preferred.min(max_allowed).max(MIN_INSPECTOR_WIDTH_PX).round()
    }

    #[allow(dead_code)]
    pub fn begin_drag(&mut self, start_x: f32, viewport_width: f32, density: UiDensity) -> bool {
        self.begin_drag_pane(PaneSide::Sessions, start_x, viewport_width, density, false)
    }

    pub fn begin_drag_pane(
        &mut self,
        side: PaneSide,
        start_x: f32,
        viewport_width: f32,
        density: UiDensity,
        inspector_open: bool,
    ) -> bool {
        if !start_x.is_finite() {
            return false;
        }
        let (start_width, initial_custom_width) = match side {
            PaneSide::Sessions => {
                if !self.sessions_open {
                    return false;
                }
                let max_allowed = Self::max_sessions_width_for_viewport(viewport_width);
                if max_allowed < MIN_SESSIONS_WIDTH_PX {
                    return false;
                }
                self.cancel_rail_animation();
                (
                    self.open_sessions_width(viewport_width, density),
                    self.custom_sessions_width,
                )
            }
            PaneSide::Inspector => {
                if !inspector_open {
                    return false;
                }
                let sessions_px = if self.sessions_open {
                    self.open_sessions_width(viewport_width, density)
                } else {
                    0.0
                };
                let max_allowed =
                    Self::max_inspector_width_for_viewport(viewport_width, sessions_px);
                if max_allowed < MIN_INSPECTOR_WIDTH_PX {
                    return false;
                }
                self.cancel_inspector_animation();
                (
                    self.open_inspector_width(viewport_width, sessions_px),
                    self.custom_inspector_width,
                )
            }
        };
        self.active_drag = Some(ActiveDividerDrag {
            side,
            start_x,
            start_width,
            density,
            initial_custom_width,
            moved_past_threshold: false,
        });
        self.drag_dirty = false;
        true
    }

    pub fn update_drag(&mut self, current_x: f32, viewport_width: f32) -> bool {
        let Some(mut drag) = self.active_drag else {
            return false;
        };
        if !current_x.is_finite() {
            return false;
        }
        let delta_x = current_x - drag.start_x;
        match drag.side {
            PaneSide::Sessions => {
                let max_allowed = Self::max_sessions_width_for_viewport(viewport_width);
                if max_allowed < MIN_SESSIONS_WIDTH_PX {
                    return false;
                }
                if !drag.moved_past_threshold {
                    if delta_x.abs() < DRAG_THRESHOLD_PX {
                        return false;
                    }
                    drag.moved_past_threshold = true;
                    self.active_drag = Some(drag);
                }
                let upper = max_allowed.clamp(MIN_SESSIONS_WIDTH_PX, MAX_SESSIONS_WIDTH_PX);
                let next = (drag.start_width + delta_x)
                    .clamp(MIN_SESSIONS_WIDTH_PX, upper)
                    .round();
                let default_w = drag.density.rail_width_px();
                let target_custom = if (next - default_w).abs() < 0.5 {
                    None
                } else {
                    Some(next)
                };
                let unchanged = match (self.custom_sessions_width, target_custom) {
                    (None, None) => true,
                    (Some(a), Some(b)) => (a - b).abs() < 0.5,
                    _ => false,
                };
                if unchanged {
                    return false;
                }
                self.custom_sessions_width = target_custom;
                self.drag_dirty = match (drag.initial_custom_width, self.custom_sessions_width) {
                    (None, None) => false,
                    (Some(a), Some(b)) => (a - b).abs() >= 0.5,
                    _ => true,
                };
                true
            }
            PaneSide::Inspector => {
                let sessions_px = if self.sessions_open {
                    self.open_sessions_width(viewport_width, drag.density)
                } else {
                    0.0
                };
                let max_allowed =
                    Self::max_inspector_width_for_viewport(viewport_width, sessions_px);
                if max_allowed < MIN_INSPECTOR_WIDTH_PX {
                    return false;
                }
                if !drag.moved_past_threshold {
                    if delta_x.abs() < DRAG_THRESHOLD_PX {
                        return false;
                    }
                    drag.moved_past_threshold = true;
                    self.active_drag = Some(drag);
                }
                let upper = max_allowed.clamp(MIN_INSPECTOR_WIDTH_PX, MAX_INSPECTOR_WIDTH_PX);
                let next = (drag.start_width - delta_x)
                    .clamp(MIN_INSPECTOR_WIDTH_PX, upper)
                    .round();
                let target_custom = if (next - DEFAULT_INSPECTOR_WIDTH_PX).abs() < 0.5 {
                    None
                } else {
                    Some(next)
                };
                let unchanged = match (self.custom_inspector_width, target_custom) {
                    (None, None) => true,
                    (Some(a), Some(b)) => (a - b).abs() < 0.5,
                    _ => false,
                };
                if unchanged {
                    return false;
                }
                self.custom_inspector_width = target_custom;
                self.drag_dirty = match (drag.initial_custom_width, self.custom_inspector_width) {
                    (None, None) => false,
                    (Some(a), Some(b)) => (a - b).abs() >= 0.5,
                    _ => true,
                };
                true
            }
        }
    }

    /// Ends the active drag. Returns `(was_dragging, width_changed)`.
    pub fn end_drag(&mut self) -> (bool, bool) {
        let was_dragging = self.active_drag.take().is_some();
        let changed = self.drag_dirty;
        self.drag_dirty = false;
        (was_dragging, changed)
    }

    #[allow(dead_code)]
    pub fn step_width(&mut self, delta_px: f32, viewport_width: f32, density: UiDensity) -> bool {
        self.end_drag();
        if !self.sessions_open || !delta_px.is_finite() {
            return false;
        }
        let max_allowed = Self::max_sessions_width_for_viewport(viewport_width);
        if max_allowed < MIN_SESSIONS_WIDTH_PX {
            return false;
        }
        let eff = self.effective_widths(viewport_width, density);
        let upper = max_allowed.clamp(MIN_SESSIONS_WIDTH_PX, MAX_SESSIONS_WIDTH_PX);
        let next = (eff.sessions_px + delta_px)
            .clamp(MIN_SESSIONS_WIDTH_PX, upper)
            .round();
        if (next - self.preferred_sessions_width(density)).abs() < 0.5 {
            return false;
        }
        self.custom_sessions_width = if (next - density.rail_width_px()).abs() < 0.5 {
            None
        } else {
            Some(next)
        };
        true
    }

    /// Clears any custom sessions width so the rail follows `UiDensity::rail_width_px`.
    /// Returns `true` if a custom width was present.
    pub fn reset_sessions_width(&mut self) -> bool {
        self.end_drag();
        self.cancel_rail_animation();
        self.custom_sessions_width.take().is_some()
    }

    /// Clears any custom inspector width so the inspector follows `DEFAULT_INSPECTOR_WIDTH_PX`.
    /// Returns `true` if a custom width was present.
    pub fn reset_inspector_width(&mut self) -> bool {
        self.end_drag();
        self.cancel_inspector_animation();
        self.custom_inspector_width.take().is_some()
    }
}

/// What to render for one panel on the current frame (see [`PanelMotion::observe`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PanelFrame {
    /// The panel must be in the element tree (open, or still playing its closing transition).
    pub render: bool,
    /// The panel is playing its closing transition.
    pub closing: bool,
    /// Bumps on every open/close toggle; used as the animation element key.
    pub serial: usize,
    /// A closing transition began on this very frame; the caller schedules a repaint at its end.
    pub exit_started: bool,
    /// Time spent in the closing transition so far (zero unless `closing`).
    pub exit_elapsed: Duration,
    /// No transition is (or should be) playing: never toggled, or the last toggle's transition
    /// has already run its course. Elements rebuilt later (e.g. the Inspector reappearing after
    /// Review closes) must render their final state statically instead of replaying.
    pub settled: bool,
}

/// Open/close presence tracker for panels that are removed from the tree when hidden
/// (inspector, compact overlays, Files and Live View drawers). Keeps a panel rendered for
/// `duration` after it hides so its closing transition can play. With a zero duration the panel
/// appears and disappears instantly. The first observation never animates (startup state).
#[derive(Debug, Clone, Copy, Default)]
pub struct PanelMotion {
    shown: Option<bool>,
    serial: usize,
    exiting_since: Option<Instant>,
    changed_at: Option<Instant>,
}

impl PanelMotion {
    pub fn observe(&mut self, visible: bool, now: Instant, duration: Duration) -> PanelFrame {
        self.observe_with(visible, now, duration, true)
    }

    /// Like [`observe`](Self::observe), but a visibility change with `animate == false` (e.g. a
    /// window resize flipping a pane between docked and overlay) applies instantly: no entrance,
    /// no closing transition.
    pub fn observe_with(
        &mut self,
        visible: bool,
        now: Instant,
        duration: Duration,
        animate: bool,
    ) -> PanelFrame {
        let mut exit_started = false;
        match self.shown {
            None => self.shown = Some(visible),
            Some(prev) if prev != visible => {
                self.shown = Some(visible);
                self.serial += 1;
                self.changed_at = if animate { Some(now) } else { None };
                if visible || !animate {
                    self.exiting_since = None;
                } else if !duration.is_zero() {
                    self.exiting_since = Some(now);
                    exit_started = true;
                }
            }
            Some(_) => {}
        }
        let mut closing = false;
        let mut exit_elapsed = Duration::ZERO;
        if visible {
            self.exiting_since = None;
        } else if let Some(since) = self.exiting_since {
            exit_elapsed = now.saturating_duration_since(since);
            if exit_elapsed >= duration {
                self.exiting_since = None;
                exit_elapsed = Duration::ZERO;
            } else {
                closing = true;
            }
        }
        PanelFrame {
            render: visible || closing,
            closing,
            serial: self.serial,
            exit_started,
            exit_elapsed,
            settled: self.changed_at.is_none_or(|t| {
                duration.is_zero() || now.saturating_duration_since(t) >= duration
            }),
        }
    }
}

/// Eased progress of a panel's visibility: 0.0 = fully hidden, 1.0 = fully shown.
/// `delta` is the raw animation delta in `0..=1`.
pub fn panel_progress(closing: bool, delta: f32) -> f32 {
    let d = delta.clamp(0.0, 1.0);
    if closing { 1.0 - d } else { d }
}

/// Per-panel motion trackers owned by the app.
#[derive(Debug, Clone, Copy, Default)]
pub struct PanelMotions {
    pub inspector: PanelMotion,
    pub sessions_overlay: PanelMotion,
    pub inspector_overlay: PanelMotion,
    pub files: PanelMotion,
    pub live_view: PanelMotion,
}

/// Latest [`PanelFrame`] of every tracked panel.
#[derive(Debug, Clone, Copy, Default)]
pub struct PanelFrames {
    pub inspector: PanelFrame,
    pub sessions_overlay: PanelFrame,
    pub inspector_overlay: PanelFrame,
    #[allow(dead_code)]
    pub files: PanelFrame,
    #[allow(dead_code)]
    pub live_view: PanelFrame,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_motion_first_observation_does_not_animate() {
        let mut m = PanelMotion::default();
        let t0 = Instant::now();
        let dur = Duration::from_millis(200);
        let f = m.observe(true, t0, dur);
        assert!(f.render && !f.closing && !f.exit_started);
        assert_eq!(f.serial, 0);
        let f = PanelMotion::default().observe(false, t0, dur);
        assert!(!f.render && !f.closing);
    }

    #[test]
    fn panel_motion_keeps_panel_rendered_through_closing_transition() {
        let mut m = PanelMotion::default();
        let t0 = Instant::now();
        let dur = Duration::from_millis(200);
        m.observe(true, t0, dur);

        let f = m.observe(false, t0, dur);
        assert!(f.render && f.closing && f.exit_started);
        assert_eq!(f.serial, 1);

        // Mid-transition re-renders keep the same key and do not restart or re-arm.
        let f = m.observe(false, t0 + Duration::from_millis(100), dur);
        assert!(f.render && f.closing && !f.exit_started);
        assert_eq!(f.serial, 1);

        let f = m.observe(false, t0 + Duration::from_millis(200), dur);
        assert!(!f.render && !f.closing);
        assert_eq!(f.serial, 1);
        assert!(!m.observe(false, t0 + Duration::from_secs(5), dur).render);
    }

    #[test]
    fn panel_motion_open_bumps_generation_once_and_reopen_cancels_exit() {
        let mut m = PanelMotion::default();
        let t0 = Instant::now();
        let dur = Duration::from_millis(200);
        m.observe(false, t0, dur);

        let f = m.observe(true, t0, dur);
        assert!(f.render && !f.closing && !f.exit_started);
        assert_eq!(f.serial, 1);
        assert_eq!(m.observe(true, t0 + Duration::from_millis(50), dur).serial, 1);

        assert!(m.observe(false, t0 + Duration::from_millis(300), dur).closing);
        let f = m.observe(true, t0 + Duration::from_millis(350), dur);
        assert!(f.render && !f.closing);
        assert_eq!(f.serial, 3);
    }

    #[test]
    fn panel_motion_is_instant_with_zero_duration() {
        let mut m = PanelMotion::default();
        let t0 = Instant::now();
        m.observe(true, t0, Duration::ZERO);
        let f = m.observe(false, t0, Duration::ZERO);
        assert!(!f.render && !f.closing && !f.exit_started);
        assert!(m.observe(true, t0, Duration::ZERO).render);
    }

    #[test]
    fn panel_motion_settles_after_duration_and_never_animates_unflagged_changes() {
        let mut m = PanelMotion::default();
        let t0 = Instant::now();
        let dur = Duration::from_millis(200);
        assert!(m.observe(true, t0, dur).settled);

        let f = m.observe(false, t0, dur);
        assert!(!f.settled && f.closing);
        assert_eq!(f.exit_elapsed, Duration::ZERO);
        let f = m.observe(false, t0 + Duration::from_millis(50), dur);
        assert_eq!(f.exit_elapsed, Duration::from_millis(50));
        assert!(m.observe(false, t0 + Duration::from_millis(250), dur).settled);

        // Reopen: entrance plays once, then a rebuilt element sees `settled`.
        assert!(!m.observe(true, t0 + Duration::from_millis(300), dur).settled);
        assert!(m.observe(true, t0 + Duration::from_millis(500), dur).settled);

        // A change flagged as not user-driven (viewport resize) is instant and already settled.
        let f = m.observe_with(false, t0 + Duration::from_millis(600), dur, false);
        assert!(!f.render && !f.closing && !f.exit_started && f.settled);
        let f = m.observe_with(true, t0 + Duration::from_millis(610), dur, false);
        assert!(f.render && f.settled);
    }

    /// Drives the real plan + tracker through a user toggle at each viewport class and checks the
    /// toggled panel is rendered on the toggle frame, keeps rendering through its closing
    /// transition, and is gone (and settled) afterwards.
    #[test]
    fn toggled_panels_render_on_the_toggle_frame_in_every_viewport_class() {
        let dur = Duration::from_millis(200);
        let t0 = Instant::now();
        // (viewport, sessions_open, overlay shown after toggle)
        for (vw, sessions_open, overlay) in [
            (600.0, true, Some(CompactOverlayPane::Inspector)),
            (800.0, false, None),
            (1280.0, true, None),
        ] {
            let resolve = |inspector_open: bool, overlay: Option<CompactOverlayPane>| {
                ResponsivePanePlan::resolve(
                    vw,
                    sessions_open,
                    inspector_open,
                    false,
                    overlay,
                    268.0,
                    340.0,
                )
            };
            let inspector_visible = |plan: &ResponsivePanePlan| plan.inspector.is_visible();
            let mut docked = PanelMotion::default();
            let mut over = PanelMotion::default();
            let observe = |docked: &mut PanelMotion,
                           over: &mut PanelMotion,
                           plan: &ResponsivePanePlan,
                           now: Instant| {
                (
                    docked.observe_with(plan.inspector.is_docked(), now, dur, true),
                    over.observe_with(plan.inspector.is_overlay(), now, dur, true),
                )
            };

            // Startup: inspector open by default (docked when wide, hidden when narrow).
            let plan = resolve(true, None);
            observe(&mut docked, &mut over, &plan, t0);

            // Toggle the inspector: wide closes the docked pane; narrow opens the overlay.
            let (inspector_open, ov) = if overlay.is_some() { (true, overlay) } else { (false, None) };
            let plan = resolve(inspector_open, ov);
            let t1 = t0 + Duration::from_millis(10);
            let (d, o) = observe(&mut docked, &mut over, &plan, t1);
            if overlay.is_some() {
                assert!(inspector_visible(&plan) && o.render && !o.closing && !o.settled, "vw {vw}");
            } else {
                assert!(!inspector_visible(&plan) && d.render && d.closing && !d.settled, "vw {vw}");
            }

            // Mid-transition and after it ends.
            let (d, o) = observe(&mut docked, &mut over, &plan, t1 + Duration::from_millis(100));
            assert!(d.render || o.render, "vw {vw}");
            let (d, o) = observe(&mut docked, &mut over, &plan, t1 + Duration::from_millis(250));
            assert_eq!(d.render && d.closing, false, "vw {vw}");
            assert!(o.settled && d.settled, "vw {vw}");
            assert_eq!(o.render, overlay.is_some(), "vw {vw}");
            assert!(!d.render, "vw {vw}");
        }
    }

    #[test]
    fn rail_generation_bumped_while_compact_does_not_replay_after_widening() {
        let mut layout = LayoutState::default();
        let motion = MotionSpec::new(crate::config::AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        layout.settle_rail_animation(3, true);
        assert!(!layout.is_rail_animating());
        let (pos, anim) = layout.sync_rail_animation(3, true, motion, t0);
        assert_eq!(pos, 1.0);
        assert!(!anim);
        let (_, anim2) = layout.sync_rail_animation(4, false, motion, t0);
        assert!(anim2);
    }

    #[test]
    fn panel_progress_runs_forward_when_opening_and_backward_when_closing() {
        assert_eq!(panel_progress(false, 0.0), 0.0);
        assert_eq!(panel_progress(false, 1.0), 1.0);
        assert_eq!(panel_progress(true, 0.0), 1.0);
        assert_eq!(panel_progress(true, 1.0), 0.0);
        assert_eq!(panel_progress(true, 2.0), 0.0);
    }

    #[test]
    fn default_density_metrics_match_previous_hardcoded_values() {
        let m = LayoutDensityMetrics::for_density(UiDensity::Default);
        assert_eq!(m.rail_header_px, 10.0); // px_2p5()
        assert_eq!(m.rail_header_pt, 10.0); // pt_2p5()
        assert_eq!(m.rail_header_pb, 8.0); // pb_2()
        assert_eq!(m.session_list_px, 8.0); // px_2()
        assert_eq!(m.session_list_pb, 8.0); // pb_2()
        assert_eq!(m.session_group_gap, 8.0); // gap_2()
        assert_eq!(m.session_item_gap, 4.0); // gap_1()
        assert_eq!(m.session_row_pl, 12.0); // pl(px(12.))
        assert_eq!(m.session_row_pr, 8.0); // pr(px(8.))
        assert_eq!(m.session_row_py, 9.0); // py(px(9.))
        assert_eq!(m.session_row_inner_gap, 4.0); // gap_1()
        assert_eq!(m.session_indicator_inset_y, 10.0); // top(px(10.)) / bottom(px(10.))
        assert_eq!(m.transcript_turn_gap, 24.0); // gap_6()
        assert_eq!(m.transcript_turn_top_margin_delta(), 0.0);
        assert_eq!(m.transcript_prompt_extra_top, 8.0); // mt_2()
        assert_eq!(m.transcript_prompt_top_margin(), 8.0);
        assert_eq!(m.transcript_prompt_px, 16.0); // px_4()
        assert_eq!(m.transcript_prompt_py, 12.0); // py_3()
        assert_eq!(m.transcript_prompt_gap, 8.0); // gap_2()
        assert_eq!(m.transcript_agent_gap, 10.0); // gap_2p5()
    }

    #[test]
    fn density_metrics_scale_monotonically_from_compact_to_relaxed() {
        let c = LayoutDensityMetrics::for_density(UiDensity::Compact);
        let d = LayoutDensityMetrics::for_density(UiDensity::Default);
        let r = LayoutDensityMetrics::for_density(UiDensity::Relaxed);

        assert!(c.session_row_py < d.session_row_py && d.session_row_py < r.session_row_py);
        assert!(c.session_row_pl < d.session_row_pl && d.session_row_pl < r.session_row_pl);
        assert!(c.session_group_gap < d.session_group_gap && d.session_group_gap < r.session_group_gap);
        assert!(c.session_item_gap < d.session_item_gap && d.session_item_gap < r.session_item_gap);
        assert!(c.transcript_turn_gap < d.transcript_turn_gap && d.transcript_turn_gap < r.transcript_turn_gap);
        assert!(c.transcript_prompt_py < d.transcript_prompt_py && d.transcript_prompt_py < r.transcript_prompt_py);
        assert!(c.transcript_agent_gap < d.transcript_agent_gap && d.transcript_agent_gap < r.transcript_agent_gap);
    }

    #[test]
    fn width_clamping_respects_min_max_40pct_and_400px_transcript_rules() {
        // Wide viewport (1600px): 40% = 640, transcript rule = 1600 - 10 - 400 = 1190 -> capped at MAX_SESSIONS_WIDTH_PX (440)
        assert_eq!(
            LayoutState::max_sessions_width_for_viewport(1600.0),
            MAX_SESSIONS_WIDTH_PX
        );

        // Medium viewport (900px): 40% = 360, transcript rule = 900 - 10 - 400 = 490 -> 40% rule wins (360)
        assert_eq!(LayoutState::max_sessions_width_for_viewport(900.0), 360.0);

        // Single-pane compact desktop (650px): 40% = 260, transcript rule = 650 - 10 - 400 = 240 -> transcript rule wins (240)
        assert_eq!(LayoutState::max_sessions_width_for_viewport(650.0), 240.0);

        // Dock minimum (630px): 40% = 252, transcript rule = 630 - 10 - 400 = 220 -> MIN_SESSIONS_WIDTH_PX (220)
        assert_eq!(LayoutState::max_sessions_width_for_viewport(630.0), 220.0);

        // Out-of-range and non-finite inputs clamp cleanly without panicking
        assert_eq!(clamp_preferred_width(50.0), Some(MIN_SESSIONS_WIDTH_PX));
        assert_eq!(clamp_preferred_width(9999.0), Some(MAX_SESSIONS_WIDTH_PX));
        assert_eq!(clamp_preferred_width(f32::INFINITY), Some(MAX_SESSIONS_WIDTH_PX));
        assert_eq!(
            clamp_preferred_width(f32::NEG_INFINITY),
            Some(MIN_SESSIONS_WIDTH_PX)
        );
        assert_eq!(clamp_preferred_width(f32::NAN), None);
    }

    #[test]
    fn narrow_window_clamps_default_and_custom_widths_while_preserving_preferences() {
        // Without a custom width, wide viewports keep the exact density default, while
        // narrow/snapped viewports clamp down toward MIN_SESSIONS_WIDTH_PX to protect transcript.
        let default_layout = LayoutState::default();
        let wide_default = default_layout.effective_widths(1200.0, UiDensity::Default);
        assert_eq!(wide_default.sessions_px, UiDensity::Default.rail_width_px());
        assert!(!wide_default.clamped);

        let snapped_default = default_layout.effective_widths(650.0, UiDensity::Default);
        assert_eq!(snapped_default.sessions_px, 240.0);
        assert_eq!(snapped_default.transcript_px, MIN_TRANSCRIPT_WIDTH_PX);
        assert!(snapped_default.clamped);
        assert_eq!(default_layout.custom_sessions_width, None);

        let narrow_default = default_layout.effective_widths(560.0, UiDensity::Default);
        assert_eq!(narrow_default.sessions_px, MIN_SESSIONS_WIDTH_PX);
        assert!(narrow_default.clamped);

        let relaxed_narrow = default_layout.effective_widths(650.0, UiDensity::Relaxed);
        assert_eq!(relaxed_narrow.sessions_px, 240.0);
        assert_eq!(relaxed_narrow.transcript_px, MIN_TRANSCRIPT_WIDTH_PX);
        assert!(relaxed_narrow.clamped);

        let mut layout = LayoutState::from_settings(&LayoutSettings {
            sessions_width: Some(360.0),
            inspector_width: None,
            sessions_open: true,
        });

        // Wide window: uses full preferred 360px (+ 10px floating inset -> 830px center)
        let wide = layout.effective_widths(1200.0, UiDensity::Default);
        assert_eq!(wide.sessions_px, 360.0);
        assert_eq!(wide.transcript_px, 830.0);
        assert!(!wide.clamped);
        assert!(wide.transcript_px >= MIN_TRANSCRIPT_WIDTH_PX);

        // Shrink window to 650px: 650 - 10 - 400 = 240 -> custom width clamps to 240px
        let medium_narrow = layout.effective_widths(650.0, UiDensity::Default);
        assert_eq!(medium_narrow.sessions_px, 240.0);
        assert_eq!(medium_narrow.transcript_px, MIN_TRANSCRIPT_WIDTH_PX);
        assert!(medium_narrow.clamped);

        // Shrink window to 560px (max_allowed = 150 < MIN): floor holds at MIN_SESSIONS_WIDTH_PX (220)
        let very_narrow = layout.effective_widths(560.0, UiDensity::Default);
        assert_eq!(very_narrow.sessions_px, MIN_SESSIONS_WIDTH_PX);
        assert!(very_narrow.clamped);
        // Preferred width is preserved, NOT overwritten by clamping
        assert_eq!(layout.custom_sessions_width, Some(360.0));

        // Dragging is ignored when max_allowed < MIN_SESSIONS_WIDTH_PX
        assert!(!layout.begin_drag(220.0, 560.0, UiDensity::Default));
        assert_eq!(layout.custom_sessions_width, Some(360.0));
        assert_eq!(layout.end_drag(), (false, false));

        // Grow window back to 1200px: preferred width 360px is restored
        let restored = layout.effective_widths(1200.0, UiDensity::Default);
        assert_eq!(restored.sessions_px, 360.0);
        assert!(!restored.clamped);

        // Non-finite viewport does not panic and respects MIN floor for custom width
        let bad = layout.effective_widths(f32::NAN, UiDensity::Default);
        assert_eq!(bad.sessions_px, MIN_SESSIONS_WIDTH_PX);
        assert_eq!(bad.transcript_px, 0.0);

        // Closed rail takes 0px
        layout.sessions_open = false;
        let closed = layout.effective_widths(1200.0, UiDensity::Default);
        assert_eq!(closed.sessions_px, 0.0);
        assert_eq!(closed.transcript_px, 1200.0);
        assert!(!closed.clamped);
    }

    #[test]
    fn click_without_drag_or_returning_to_default_leaves_custom_none() {
        let mut layout = LayoutState::default();

        // Press and release without moving saves nothing and leaves custom == None
        assert!(layout.begin_drag(268.0, 1200.0, UiDensity::Default));
        assert_eq!(layout.end_drag(), (true, false));
        assert_eq!(layout.custom_sessions_width, None);

        // Tiny pointer jitter (< 3px) does not create a custom width or mark dirty
        assert!(layout.begin_drag(268.0, 1200.0, UiDensity::Default));
        assert!(!layout.update_drag(268.0, 1200.0));
        assert!(!layout.update_drag(270.0, 1200.0));
        assert!(!layout.update_drag(266.0, 1200.0));
        assert_eq!(layout.end_drag(), (true, false));
        assert_eq!(layout.custom_sessions_width, None);

        // Dragging away (>= 3px) and then back to the density default leaves custom == None
        assert!(layout.begin_drag(268.0, 1200.0, UiDensity::Default));
        assert!(layout.update_drag(320.0, 1200.0));
        assert_eq!(layout.custom_sessions_width, Some(320.0));
        assert!(layout.update_drag(268.0, 1200.0));
        assert_eq!(layout.custom_sessions_width, None);
        assert_eq!(layout.end_drag(), (true, false));
    }

    #[test]
    fn rail_animation_only_plays_when_generation_changes() {
        let mut layout = LayoutState::default();
        let motion = MotionSpec::new(crate::config::AnimationFeel::Fluid, false);
        let t0 = Instant::now();

        // Initial render at gen 0 does not animate
        let (pos0, anim0) = layout.sync_rail_animation(0, true, motion, t0);
        assert_eq!(pos0, 1.0);
        assert!(!anim0);
        assert!(!layout.is_rail_animating());

        // Generation bump starts closing animation (Fluid 500ms)
        let (_, anim1) = layout.sync_rail_animation(1, false, motion, t0);
        assert!(anim1);
        assert!(layout.is_rail_animating());

        // Mid-animation frames stay active
        let (mid_pos, anim_mid) =
            layout.sync_rail_animation(1, false, motion, t0 + Duration::from_millis(100));
        assert!(anim_mid);
        assert!(mid_pos > 0.0 && mid_pos < 1.0);
        assert!(layout.is_rail_animating());

        // After duration elapses, animation finishes and does not restart on same gen
        let (end_pos, anim_end) =
            layout.sync_rail_animation(1, false, motion, t0 + Duration::from_millis(500));
        assert_eq!(end_pos, 0.0);
        assert!(!anim_end);
        assert!(!layout.is_rail_animating());
        let (_, anim_after) =
            layout.sync_rail_animation(1, false, motion, t0 + Duration::from_millis(600));
        assert!(!anim_after);

        // Starting a drag never starts or restarts an animation
        assert!(layout.begin_drag(268.0, 1200.0, UiDensity::Default));
        assert!(layout.update_drag(310.0, 1200.0));
        assert_eq!(layout.end_drag(), (true, true));
        let (_, anim_drag) =
            layout.sync_rail_animation(1, true, motion, t0 + Duration::from_millis(700));
        assert!(!anim_drag);
        assert!(!layout.is_rail_animating());
    }

    #[test]
    fn drag_and_reset_update_preferred_width_and_follow_density_when_unset() {
        let mut layout = LayoutState::default();
        assert_eq!(
            layout.preferred_sessions_width(UiDensity::Compact),
            UiDensity::Compact.rail_width_px()
        );
        assert_eq!(
            layout.preferred_sessions_width(UiDensity::Default),
            UiDensity::Default.rail_width_px()
        );
        assert_eq!(
            layout.preferred_sessions_width(UiDensity::Relaxed),
            UiDensity::Relaxed.rail_width_px()
        );

        assert!(layout.begin_drag(268.0, 1200.0, UiDensity::Default));
        assert!(layout.update_drag(320.0, 1200.0));
        assert_eq!(layout.custom_sessions_width, Some(320.0));
        // Custom width wins over density default
        assert_eq!(layout.preferred_sessions_width(UiDensity::Compact), 320.0);
        assert_eq!(layout.preferred_sessions_width(UiDensity::Relaxed), 320.0);

        // Dragging past max clamps to max_sessions_width_for_viewport (440 at 1200px)
        assert!(layout.update_drag(900.0, 1200.0));
        assert_eq!(layout.custom_sessions_width, Some(MAX_SESSIONS_WIDTH_PX));

        // Dragging below min clamps to MIN_SESSIONS_WIDTH_PX
        assert!(layout.update_drag(10.0, 1200.0));
        assert_eq!(layout.custom_sessions_width, Some(MIN_SESSIONS_WIDTH_PX));

        assert_eq!(layout.end_drag(), (true, true));
        assert!(!layout.update_drag(300.0, 1200.0));

        // Reset clears custom width and restores density default
        assert!(layout.reset_sessions_width());
        assert_eq!(layout.custom_sessions_width, None);
        assert!(!layout.reset_sessions_width());
        assert_eq!(
            layout.preferred_sessions_width(UiDensity::Default),
            UiDensity::Default.rail_width_px()
        );
    }

    #[test]
    fn from_settings_sanitizes_out_of_range_and_non_finite_widths() {
        let nan_layout = LayoutState::from_settings(&LayoutSettings {
            sessions_width: Some(f32::NAN),
            inspector_width: None,
            sessions_open: true,
        });
        assert_eq!(nan_layout.custom_sessions_width, None);

        let tiny_layout = LayoutState::from_settings(&LayoutSettings {
            sessions_width: Some(10.0),
            inspector_width: None,
            sessions_open: false,
        });
        assert_eq!(tiny_layout.custom_sessions_width, Some(MIN_SESSIONS_WIDTH_PX));
        assert!(!tiny_layout.sessions_open);

        let huge_layout = LayoutState::from_settings(&LayoutSettings {
            sessions_width: Some(5000.0),
            inspector_width: None,
            sessions_open: true,
        });
        assert_eq!(huge_layout.custom_sessions_width, Some(MAX_SESSIONS_WIDTH_PX));

        // TOML-loaded inspector_width = nan and 99999.0 sanitize cleanly on load.
        let nan_cfg: crate::config::MuConfig =
            toml::from_str("[layout]\ninspector_width = nan\n").unwrap();
        assert_eq!(
            LayoutState::from_settings(&nan_cfg.layout).custom_inspector_width,
            None
        );

        let huge_cfg: crate::config::MuConfig =
            toml::from_str("[layout]\ninspector_width = 99999.0\n").unwrap();
        assert_eq!(
            LayoutState::from_settings(&huge_cfg.layout).custom_inspector_width,
            Some(MAX_INSPECTOR_WIDTH_PX)
        );
    }

    #[test]
    fn clamp_inspector_width_handles_non_finite_and_bounds() {
        assert_eq!(clamp_inspector_width(f32::NAN), None);
        assert_eq!(
            clamp_inspector_width(f32::INFINITY),
            Some(MAX_INSPECTOR_WIDTH_PX)
        );
        assert_eq!(
            clamp_inspector_width(f32::NEG_INFINITY),
            Some(MIN_INSPECTOR_WIDTH_PX)
        );
        assert_eq!(clamp_inspector_width(120.0), Some(MIN_INSPECTOR_WIDTH_PX));
        assert_eq!(clamp_inspector_width(999.0), Some(MAX_INSPECTOR_WIDTH_PX));
        assert_eq!(clamp_inspector_width(284.6), Some(285.0));
    }

    #[test]
    fn open_inspector_width_respects_default_viewport_cap_and_sessions_yield() {
        // Default (None) keeps 244 on wide/960px viewports and yields down to MIN_INSPECTOR_WIDTH_PX
        // on tighter viewports without overwriting custom_inspector_width.
        let default_layout = LayoutState::default();
        assert_eq!(
            default_layout.open_inspector_width(1280.0, 268.0),
            DEFAULT_INSPECTOR_WIDTH_PX
        );
        // 960 - (268 + 10) - 10 - 400 = 272 -> keeps full default 244px with 428px center.
        assert_eq!(
            default_layout.open_inspector_width(960.0, 268.0),
            DEFAULT_INSPECTOR_WIDTH_PX
        );
        // 918 - (268 + 10) - 10 - 400 = 230 -> clamps default 244 to 230 so center stays 400px.
        assert_eq!(default_layout.open_inspector_width(918.0, 268.0), 230.0);
        // Single inspector at 650px: 650 - 0 - 10 - 400 = 240 -> clamps default 244 to 240.
        assert_eq!(default_layout.open_inspector_width(650.0, 0.0), 240.0);
        // Tiny 500px viewport clamps default to MIN_INSPECTOR_WIDTH_PX floor (220).
        assert_eq!(
            default_layout.open_inspector_width(500.0, 268.0),
            MIN_INSPECTOR_WIDTH_PX
        );
        assert_eq!(default_layout.custom_inspector_width, None);

        let layout = LayoutState::from_settings(&LayoutSettings {
            sessions_width: None,
            inspector_width: Some(360.0),
            sessions_open: true,
        });

        // Wide viewport (1600px) with sessions 268px: 1600 - 278 - 10 - 400 = 912 -> full 360px.
        assert_eq!(layout.open_inspector_width(1600.0, 268.0), 360.0);

        // 960px with sessions 268px: 960 - 278 - 10 - 400 = 272 -> clamped to 272px.
        assert_eq!(layout.open_inspector_width(960.0, 268.0), 272.0);

        // Closing sessions raises the cap: 960 - 0 - 10 - 400 = 550 -> full 360px restored.
        assert_eq!(layout.open_inspector_width(960.0, 0.0), 360.0);

        // NaN viewport falls back to MIN_INSPECTOR_WIDTH_PX floor.
        assert_eq!(
            layout.open_inspector_width(f32::NAN, 268.0),
            MIN_INSPECTOR_WIDTH_PX
        );
    }

    #[test]
    fn inspector_drag_widens_left_narrows_right_clamps_and_snaps_to_default() {
        let mut layout = LayoutState::default();

        // Cannot drag when inspector is closed.
        assert!(!layout.begin_drag_pane(
            PaneSide::Inspector,
            1000.0,
            1400.0,
            UiDensity::Default,
            false,
        ));

        // Tiny jitter (< DRAG_THRESHOLD_PX) does not create custom width or mark dirty.
        assert!(layout.begin_drag_pane(
            PaneSide::Inspector,
            1000.0,
            1400.0,
            UiDensity::Default,
            true,
        ));
        assert!(!layout.update_drag(998.0, 1400.0));
        assert!(!layout.update_drag(1002.0, 1400.0));
        assert_eq!(layout.custom_inspector_width, None);
        assert_eq!(layout.end_drag(), (true, false));

        // Dragging left widens, dragging right narrows, clamps at bounds, and back to 244 stores None.
        assert!(layout.begin_drag_pane(
            PaneSide::Inspector,
            1000.0,
            1400.0,
            UiDensity::Default,
            true,
        ));
        // Left by 56px -> 244 + 56 = 300.
        assert!(layout.update_drag(944.0, 1400.0));
        assert_eq!(layout.custom_inspector_width, Some(300.0));

        // Far left clamps to MAX_INSPECTOR_WIDTH_PX (360).
        assert!(layout.update_drag(600.0, 1400.0));
        assert_eq!(layout.custom_inspector_width, Some(MAX_INSPECTOR_WIDTH_PX));

        // Right by 50px from start -> 244 - 50 = 194 -> clamps to MIN_INSPECTOR_WIDTH_PX (220).
        assert!(layout.update_drag(1050.0, 1400.0));
        assert_eq!(layout.custom_inspector_width, Some(MIN_INSPECTOR_WIDTH_PX));

        // Returning to 244 stores None and clears dirty since initial was None.
        assert!(layout.update_drag(1000.0, 1400.0));
        assert_eq!(layout.custom_inspector_width, None);
        assert_eq!(layout.end_drag(), (true, false));

        // A completed drag that actually changed the width reports (true, true).
        assert!(layout.begin_drag_pane(
            PaneSide::Inspector,
            1000.0,
            1400.0,
            UiDensity::Default,
            true,
        ));
        assert!(layout.update_drag(960.0, 1400.0));
        assert_eq!(layout.custom_inspector_width, Some(284.0));
        assert_eq!(layout.end_drag(), (true, true));
        assert!(!layout.update_drag(900.0, 1400.0));
    }

    #[test]
    fn reset_inspector_width_clears_custom_width_and_ends_drag() {
        let mut layout = LayoutState::default();
        assert!(!layout.reset_inspector_width());

        assert!(layout.begin_drag_pane(
            PaneSide::Inspector,
            1000.0,
            1400.0,
            UiDensity::Default,
            true,
        ));
        assert!(layout.update_drag(940.0, 1400.0));
        assert_eq!(layout.custom_inspector_width, Some(304.0));

        assert!(layout.reset_inspector_width());
        assert_eq!(layout.custom_inspector_width, None);
        assert!(layout.active_drag.is_none());
        assert!(!layout.reset_inspector_width());
    }

    #[test]
    fn focus_mode_snapshot_is_idempotent_preserves_settings_and_restores_truth_table() {
        let mut layout = LayoutState::default();
        layout.sessions_open = true;

        // First enter records snapshot; second enter is a no-op and keeps the first snapshot.
        assert!(layout.enter_focus(true, true));
        assert!(layout.is_focus_mode());
        layout.sessions_open = false;
        assert!(!layout.enter_focus(false, false));
        assert_eq!(layout.pre_focus, Some((true, true)));

        // Persisting while in Focus writes the pre-focus sessions_open (true), not false.
        let settings_in_focus = layout.to_settings();
        assert!(settings_in_focus.sessions_open);

        // Taking snapshot exits Focus.
        assert_eq!(layout.take_focus_snapshot(), Some((true, true)));
        assert!(!layout.is_focus_mode());

        // Truth table for restore_after_focus(snapshot, other_panel_open).
        assert_eq!(restore_after_focus((true, true), false), (true, true));
        assert_eq!(restore_after_focus((true, true), true), (true, false));
        assert_eq!(restore_after_focus((true, false), false), (true, false));
        assert_eq!(restore_after_focus((true, false), true), (true, false));
        assert_eq!(restore_after_focus((false, true), false), (false, true));
        assert_eq!(restore_after_focus((false, true), true), (false, false));
        assert_eq!(restore_after_focus((false, false), false), (false, false));
        assert_eq!(restore_after_focus((false, false), true), (false, false));
    }

    #[test]
    fn side_drawers_keep_full_width_on_wide_viewports_and_protect_transcript_when_snapped() {
        // Normal/wide desktop (1280px with 268px rail): all three drawers keep their preferred widths.
        assert_eq!(
            side_drawer_width_for_viewport(DEFAULT_DIFF_DRAWER_WIDTH_PX, 1280.0, 268.0),
            DEFAULT_DIFF_DRAWER_WIDTH_PX
        );
        assert_eq!(
            side_drawer_width_for_viewport(DEFAULT_FILES_DRAWER_WIDTH_PX, 1280.0, 268.0),
            DEFAULT_FILES_DRAWER_WIDTH_PX
        );
        assert_eq!(
            side_drawer_width_for_viewport(DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX, 1280.0, 268.0),
            DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX
        );

        // Medium desktop (1080px with 268px rail -> 812px remaining): yields to 412px so transcript keeps 400px.
        let med_w = side_drawer_width_for_viewport(DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX, 1080.0, 268.0);
        assert_eq!(med_w, 412.0);
        assert_eq!(1080.0 - 268.0 - med_w, MIN_TRANSCRIPT_WIDTH_PX);

        // Half-1080p snapped (960px with 268px rail -> 692px remaining): yields to 292px,
        // keeping transcript at MIN_TRANSCRIPT_WIDTH_PX (400px).
        let snapped_w =
            side_drawer_width_for_viewport(DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX, 960.0, 268.0);
        assert_eq!(snapped_w, 292.0);
        assert_eq!(960.0 - 268.0 - snapped_w, MIN_TRANSCRIPT_WIDTH_PX);

        // Narrow snapped (720px with 240px rail -> 480px remaining): proportional fallback keeps
        // drawer usable (216px) and leaves transcript > half of remaining (264px).
        let narrow_w = side_drawer_width_for_viewport(DEFAULT_DIFF_DRAWER_WIDTH_PX, 720.0, 240.0);
        assert_eq!(narrow_w, 216.0);
        assert!(720.0 - 240.0 - narrow_w >= 264.0);

        // Closing the sessions rail on 800px restores transcript-safe 400px drawer width.
        let rail_closed_w =
            side_drawer_width_for_viewport(DEFAULT_FILES_DRAWER_WIDTH_PX, 800.0, 0.0);
        assert_eq!(rail_closed_w, 400.0);
        assert_eq!(800.0 - rail_closed_w, MIN_TRANSCRIPT_WIDTH_PX);

        // Non-finite or zero inputs never panic.
        assert_eq!(
            side_drawer_width_for_viewport(DEFAULT_DIFF_DRAWER_WIDTH_PX, f32::NAN, 0.0),
            0.0
        );
    }

    #[test]
    fn settings_modal_layout_clamps_to_viewport_and_stacks_nav_when_narrow() {
        // Wide desktop keeps original 760x540 modal and 176px side nav.
        let wide = SettingsModalLayout::for_viewport(1440.0, 900.0);
        assert_eq!(wide.modal_width_px, DEFAULT_SETTINGS_MODAL_WIDTH_PX);
        assert_eq!(wide.modal_height_px, DEFAULT_SETTINGS_MODAL_HEIGHT_PX);
        assert_eq!(wide.nav_width_px, DEFAULT_SETTINGS_NAV_WIDTH_PX);
        assert!(!wide.stacked_nav);
        assert_eq!(wide.backdrop_pad_px, 24.0);

        // Medium snapped (700x500 -> 676px modal): clamps cleanly inside viewport, keeps 176px side nav.
        let medium = SettingsModalLayout::for_viewport(700.0, 500.0);
        assert!(medium.modal_width_px + medium.backdrop_pad_px * 2.0 <= 700.0);
        assert!(medium.modal_height_px + medium.backdrop_pad_px * 2.0 <= 500.0);
        assert!(!medium.stacked_nav);
        assert_eq!(medium.nav_width_px, DEFAULT_SETTINGS_NAV_WIDTH_PX);
        assert!(medium.modal_width_px - medium.nav_width_px >= 480.0);

        // Compact snapped (620x500 -> 596px modal): compacts side nav to 148px to protect content.
        let compact = SettingsModalLayout::for_viewport(620.0, 500.0);
        assert!(compact.modal_width_px + compact.backdrop_pad_px * 2.0 <= 620.0);
        assert!(compact.modal_height_px + compact.backdrop_pad_px * 2.0 <= 500.0);
        assert!(!compact.stacked_nav);
        assert_eq!(compact.nav_width_px, COMPACT_SETTINGS_NAV_WIDTH_PX);
        assert!(compact.modal_width_px - compact.nav_width_px >= 440.0);

        // Narrow/short snapped (500x400): stacks nav horizontally so content keeps full modal width.
        let narrow = SettingsModalLayout::for_viewport(500.0, 400.0);
        assert!(narrow.modal_width_px + narrow.backdrop_pad_px * 2.0 <= 500.0);
        assert!(narrow.modal_height_px + narrow.backdrop_pad_px * 2.0 <= 400.0);
        assert!(narrow.stacked_nav);
        assert_eq!(narrow.nav_width_px, 0.0);

        // Non-finite inputs never panic.
        let bad = SettingsModalLayout::for_viewport(f32::NAN, f32::INFINITY);
        assert_eq!(bad.modal_width_px, 0.0);
        assert_eq!(bad.modal_height_px, 0.0);
    }

    #[test]
    fn responsive_pane_plan_auto_collapses_narrow_desktop_and_restores_wide_preferences() {
        // 680x510 physical @125% (~530x390 logical): BOTH rail and inspector default-open
        // preferences auto-collapse so center gets the full 530px without mutating prefs.
        let narrow = ResponsivePanePlan::resolve(530.0, true, true, false, None, 268.0, 244.0);
        assert_eq!(narrow.sessions, PanePlacement::Hidden);
        assert_eq!(narrow.inspector, PanePlacement::Hidden);
        assert!(narrow.compact_viewport);

        // Manual toggle in narrow mode opens the requested pane as an overlay drawer
        // without docking it or squeezing the center.
        let narrow_sessions_overlay = ResponsivePanePlan::resolve(
            530.0,
            true,
            true,
            false,
            Some(CompactOverlayPane::Sessions),
            268.0,
            244.0,
        );
        assert_eq!(narrow_sessions_overlay.sessions, PanePlacement::Overlay);
        assert_eq!(narrow_sessions_overlay.inspector, PanePlacement::Hidden);
        assert!(narrow_sessions_overlay.sessions_overlay_width_px <= 530.0 - 48.0);

        let narrow_inspector_overlay = ResponsivePanePlan::resolve(
            530.0,
            true,
            true,
            false,
            Some(CompactOverlayPane::Inspector),
            268.0,
            244.0,
        );
        assert_eq!(narrow_inspector_overlay.sessions, PanePlacement::Hidden);
        assert_eq!(narrow_inspector_overlay.inspector, PanePlacement::Overlay);
        assert!(narrow_inspector_overlay.inspector_overlay_width_px <= 530.0 - 48.0);

        // Single-pane desktop (650px): either Sessions or Inspector can dock alone alongside >= 400px center,
        // while both simultaneously are not allowed.
        let single_650_rail =
            ResponsivePanePlan::resolve(650.0, true, true, false, None, 268.0, 244.0);
        assert_eq!(single_650_rail.sessions, PanePlacement::Docked);
        assert_eq!(single_650_rail.inspector, PanePlacement::Hidden);
        assert!(!single_650_rail.compact_viewport);

        let single_650_insp =
            ResponsivePanePlan::resolve(650.0, false, true, false, None, 268.0, 244.0);
        assert_eq!(single_650_insp.sessions, PanePlacement::Hidden);
        assert_eq!(single_650_insp.inspector, PanePlacement::Docked);

        // Medium desktop (800px): rail can dock alongside center, inspector auto-collapses
        // and compact inspector overlay cannot remain active once single-pane docking is available.
        let medium = ResponsivePanePlan::resolve(800.0, true, true, false, None, 268.0, 244.0);
        assert_eq!(medium.sessions, PanePlacement::Docked);
        assert_eq!(medium.inspector, PanePlacement::Hidden);
        assert!(!medium.compact_viewport);

        let medium_stale_insp_overlay = ResponsivePanePlan::resolve(
            800.0,
            true,
            true,
            false,
            Some(CompactOverlayPane::Inspector),
            268.0,
            244.0,
        );
        assert_eq!(medium_stale_insp_overlay.sessions, PanePlacement::Docked);
        assert_eq!(medium_stale_insp_overlay.inspector, PanePlacement::Hidden);

        // Closing sessions on 800px frees enough width (>= 630px) for inspector to dock.
        let medium_rail_closed =
            ResponsivePanePlan::resolve(800.0, false, true, false, None, 268.0, 244.0);
        assert_eq!(medium_rail_closed.sessions, PanePlacement::Hidden);
        assert_eq!(medium_rail_closed.inspector, PanePlacement::Docked);

        // At 960px and wide desktop (>= 932px): both user preferences restore docked.
        for vw in [960.0_f32, 1280.0] {
            let wide = ResponsivePanePlan::resolve(vw, true, true, false, None, 268.0, 244.0);
            assert_eq!(wide.sessions, PanePlacement::Docked, "vw={vw}");
            assert_eq!(wide.inspector, PanePlacement::Docked, "vw={vw}");
            assert!(!wide.compact_viewport, "vw={vw}");
        }

        // User who explicitly closed sessions stays closed on wide desktop too.
        let wide_closed =
            ResponsivePanePlan::resolve(1280.0, false, false, false, None, 268.0, 244.0);
        assert_eq!(wide_closed.sessions, PanePlacement::Hidden);
        assert_eq!(wide_closed.inspector, PanePlacement::Hidden);

        // Other right panel (Diff/Files/Live) suppresses inspector even if overlay was requested.
        let with_other = ResponsivePanePlan::resolve(
            530.0,
            true,
            true,
            true,
            Some(CompactOverlayPane::Inspector),
            268.0,
            244.0,
        );
        assert_eq!(with_other.inspector, PanePlacement::Hidden);

        // Non-finite viewport collapses safely without panicking.
        let bad = ResponsivePanePlan::resolve(f32::NAN, true, true, false, None, 268.0, 244.0);
        assert_eq!(bad.sessions, PanePlacement::Hidden);
        assert_eq!(bad.inspector, PanePlacement::Hidden);
        assert!(bad.compact_viewport);
    }

    #[test]
    fn top_bar_layout_reserves_window_buttons_and_elides_path_on_narrow_viewports() {
        // Wide desktop keeps original 220px path cap and full labels.
        let wide = TopBarLayout::for_viewport(1280.0);
        assert_eq!(wide.workdir_label_max_width_px, 220.0);
        assert!(wide.show_live_label);
        assert!(wide.show_compact_label);
        assert!(wide.show_status_notice);
        assert!(!wide.compact_gap);

        // Tiny desktop (530px logical, 680x510 @ 125%): reserves full window control strip
        // and shrinks/elides path so minimize/maximize/close buttons remain visible.
        let narrow = TopBarLayout::for_viewport(530.0);
        assert!(narrow.content_max_width_px <= 530.0 - TITLEBAR_WINDOW_CONTROLS_RESERVE_PX);
        assert!(narrow.workdir_label_max_width_px <= 110.0);
        assert!(narrow.title_max_width_px <= 140.0);
        assert!(!narrow.show_live_label);
        assert!(!narrow.show_compact_label);
        assert!(!narrow.show_status_notice);
        assert!(narrow.compact_gap);

        // Non-finite viewport never panics.
        let bad = TopBarLayout::for_viewport(f32::NAN);
        assert_eq!(bad.content_max_width_px, 160.0);
        assert!(bad.compact_gap);
    }

    #[test]
    fn docked_rail_slide_geometry_locks_column_width_and_slides_without_squishing() {
        let rail_w = 268.0;
        let footprint = rail_w + PANE_INSET_PX; // 278.0
        let closed_shift = -(rail_w + PANE_OFFSCREEN_GAP_PX); // -284.0

        // 1. Wide window (1440px, inspector closed): live usable width exceeds 740px cap.
        let wide_mid = compute_docked_rail_slide_geometry(1440.0, rail_w, 0.5, true, 24.0, 24.0, 0.0);
        assert_eq!(wide_mid.rail_content_w, rail_w);
        assert!((wide_mid.clip_w - footprint * 0.5).abs() < 1e-4);
        assert!((wide_mid.content_shift_x - (closed_shift + (PANE_INSET_PX - closed_shift) * 0.5)).abs() < 1e-4);
        assert_eq!(wide_mid.locked_column_w, Some(MAIN_COLUMN_MAX_WIDTH_PX));

        // 2. Narrower desktop window (960px, inspector closed): live usable width tracks clip_w smoothly
        //    without snapping to target width on frame 0.
        let narrow_start = compute_docked_rail_slide_geometry(960.0, rail_w, 0.0, true, 24.0, 24.0, 0.0);
        let narrow_mid = compute_docked_rail_slide_geometry(960.0, rail_w, 0.4, true, 24.0, 24.0, 0.0);
        let narrow_end = compute_docked_rail_slide_geometry(960.0, rail_w, 1.0, true, 24.0, 24.0, 0.0);
        assert_eq!(narrow_start.locked_column_w, Some(MAIN_COLUMN_MAX_WIDTH_PX));
        assert_eq!(narrow_mid.locked_column_w, Some(MAIN_COLUMN_MAX_WIDTH_PX));
        assert!((narrow_end.locked_column_w.unwrap() - (960.0 - footprint - 48.0)).abs() < 1e-4);
        assert_eq!(narrow_start.clip_w, 0.0);
        assert_eq!(narrow_start.content_shift_x, closed_shift);
        assert_eq!(narrow_end.clip_w, footprint);
        assert_eq!(narrow_end.content_shift_x, PANE_INSET_PX);

        // 3. With right pad (1280px, right_pad 276px, u=0.75):
        //    live_usable = 1280 - 278*0.75 - 24 - 276 = 771.5 -> capped at 740px.
        let insp = compute_docked_rail_slide_geometry(1280.0, rail_w, 0.75, true, 24.0, 276.0, 0.0);
        assert_eq!(insp.locked_column_w, Some(MAIN_COLUMN_MAX_WIDTH_PX));
        assert!((insp.clip_w - footprint * 0.75).abs() < 1e-4);

        // 4. Settled open and closed states unlock column width so standard responsive layout applies.
        let settled_open = compute_docked_rail_slide_geometry(960.0, rail_w, 1.0, false, 24.0, 24.0, 0.0);
        assert_eq!(settled_open.locked_column_w, None);
        assert_eq!(settled_open.clip_w, footprint);
        assert_eq!(settled_open.content_shift_x, PANE_INSET_PX);

        let settled_closed = compute_docked_rail_slide_geometry(960.0, rail_w, 0.0, false, 24.0, 24.0, 0.0);
        assert_eq!(settled_closed.locked_column_w, None);
        assert_eq!(settled_closed.clip_w, 0.0);
        assert_eq!(settled_closed.content_shift_x, closed_shift);
    }

    fn base_pane_slide_input(viewport_w: f32) -> DockedPaneSlideInput {
        DockedPaneSlideInput {
            viewport_w,
            inspector_edge_px: PANE_INSET_PX,
            rail_open_w: 268.0,
            rail_progress: 0.0,
            rail_animating: false,
            inspector_open_w: 252.0,
            inspector_target_open: false,
            inspector_progress: 0.0,
            inspector_animating: false,
            diff_open_w: DEFAULT_DIFF_DRAWER_WIDTH_PX,
            diff_target_open: false,
            diff_progress: 0.0,
            diff_animating: false,
            files_open_w: DEFAULT_FILES_DRAWER_WIDTH_PX,
            files_target_open: false,
            files_progress: 0.0,
            files_animating: false,
            live_view_open_w: DEFAULT_LIVE_VIEW_DRAWER_WIDTH_PX,
            live_view_target_open: false,
            live_view_progress: 0.0,
            live_view_animating: false,
        }
    }

    #[test]
    fn combined_pane_slides_inspector_open_and_close_lockstep_and_settle() {
        use crate::config::AnimationFeel;

        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let dur = motion.drawer_duration();
        let t0 = Instant::now();
        let mut layout = LayoutState::default();

        // First observation at startup never animates, even when docked open.
        let (p_init, a_init) = layout.sync_inspector_animation(true, true, motion, t0);
        assert_eq!(p_init, 1.0);
        assert!(!a_init);

        // Start closing docked inspector (1.0 -> 0.0) on a 1200px viewport with rail open (268px).
        let t_close = t0 + Duration::from_millis(50);
        let (p0, a0) = layout.sync_inspector_animation(false, true, motion, t_close);
        assert!(a0);
        assert!((p0 - 1.0).abs() < 1e-5);

        let t_mid = t_close + dur / 2;
        let (p_mid, a_mid) = layout.sync_inspector_animation(false, false, motion, t_mid);
        assert!(a_mid);
        assert!(p_mid > 0.0 && p_mid < 1.0);

        let mut inp = base_pane_slide_input(1200.0);
        inp.rail_progress = 1.0;
        inp.inspector_target_open = false;
        inp.inspector_progress = p_mid;
        inp.inspector_animating = true;
        let mid_slide = compute_docked_pane_slides(inp);

        // Panel stays visible and closing until progress reaches 0; right_pad and right_offset
        // share the exact same floating progress value.
        assert!(mid_slide.inspector.visible);
        assert!(mid_slide.inspector.closing);
        assert_eq!(mid_slide.inspector.sheet_w, 252.0);
        let full_footprint = 252.0 + PANE_INSET_PX;
        let expected_pad = full_footprint * p_mid + mid_slide.content_pad_x;
        let closed_offset = -(252.0 + PANE_OFFSCREEN_GAP_PX);
        let expected_offset = closed_offset + (PANE_INSET_PX - closed_offset) * p_mid;
        assert!((mid_slide.inspector.right_pad_px - expected_pad).abs() < 1e-4);
        assert!((mid_slide.inspector.right_offset_px - expected_offset).abs() < 1e-4);
        // Live usable width = 1200 - (268+10) - full_footprint*p_mid - 2*content_pad_x, capped at 740px.
        let expected_live_w = (1200.0 - (268.0 + PANE_INSET_PX) - full_footprint * p_mid
            - 2.0 * mid_slide.content_pad_x)
            .min(MAIN_COLUMN_MAX_WIDTH_PX);
        assert!((mid_slide.locked_column_w.unwrap() - expected_live_w).abs() < 1e-4);
        assert!((mid_slide.column_w - expected_live_w).abs() < 1e-4);
        assert_eq!(mid_slide.rail.locked_column_w, mid_slide.locked_column_w);

        // After duration elapses, closing finishes: panel hides and column unlocks.
        let (p_done, a_done) = layout.sync_inspector_animation(false, false, motion, t_close + dur);
        assert_eq!(p_done, 0.0);
        assert!(!a_done);
        inp.inspector_progress = p_done;
        inp.inspector_animating = a_done;
        let settled_closed = compute_docked_pane_slides(inp);
        assert!(!settled_closed.inspector.visible);
        assert!(!settled_closed.inspector.closing);
        assert_eq!(settled_closed.inspector.right_pad_px, settled_closed.content_pad_x);
        assert_eq!(settled_closed.inspector.right_offset_px, closed_offset);
        assert_eq!(settled_closed.locked_column_w, None);

        // Open docked inspector (0.0 -> 1.0): visible immediately, not closing, live smooth width.
        let t_open = t_close + dur + Duration::from_millis(50);
        let (po0, ao0) = layout.sync_inspector_animation(true, true, motion, t_open);
        assert!(ao0);
        assert!((po0 - 0.0).abs() < 1e-5);
        let (po_mid, ao_mid) =
            layout.sync_inspector_animation(true, false, motion, t_open + dur / 3);
        assert!(ao_mid);
        inp.inspector_target_open = true;
        inp.inspector_progress = po_mid;
        inp.inspector_animating = ao_mid;
        let open_mid = compute_docked_pane_slides(inp);
        assert!(open_mid.inspector.visible);
        assert!(!open_mid.inspector.closing);
        let expected_open_mid_w = (1200.0 - (268.0 + PANE_INSET_PX) - full_footprint * po_mid
            - 2.0 * open_mid.content_pad_x)
            .min(MAIN_COLUMN_MAX_WIDTH_PX);
        assert!((open_mid.locked_column_w.unwrap() - expected_open_mid_w).abs() < 1e-4);

        let (po_end, ao_end) =
            layout.sync_inspector_animation(true, false, motion, t_open + dur);
        assert_eq!(po_end, 1.0);
        assert!(!ao_end);
        inp.inspector_progress = po_end;
        inp.inspector_animating = ao_end;
        let settled_open = compute_docked_pane_slides(inp);
        assert!(settled_open.inspector.visible);
        assert_eq!(
            settled_open.inspector.right_pad_px,
            full_footprint + settled_open.content_pad_x
        );
        assert_eq!(settled_open.inspector.right_offset_px, PANE_INSET_PX);
        assert_eq!(settled_open.locked_column_w, None);
    }

    #[test]
    fn combined_pane_slides_midflight_reversal_has_no_position_or_padding_jump() {
        use crate::config::AnimationFeel;

        let motion = MotionSpec::new(AnimationFeel::Fluid, false);
        let t0 = Instant::now();
        let mut layout = LayoutState::default();
        layout.sync_inspector_animation(true, true, motion, t0);

        // Begin closing
        let t_start = t0 + Duration::from_millis(10);
        layout.sync_inspector_animation(false, true, motion, t_start);

        let t_rev = t_start + Duration::from_millis(90);
        let (p_before, a_before) = layout.sync_inspector_animation(false, false, motion, t_rev);
        assert!(a_before);
        assert!(p_before > 0.05 && p_before < 0.95);

        let mut inp = base_pane_slide_input(1280.0);
        inp.inspector_target_open = false;
        inp.inspector_progress = p_before;
        inp.inspector_animating = a_before;
        let slide_before = compute_docked_pane_slides(inp);

        // Reverse back to open at the exact same instant
        let (p_after, a_after) = layout.sync_inspector_animation(true, true, motion, t_rev);
        assert!(a_after);
        inp.inspector_target_open = true;
        inp.inspector_progress = p_after;
        inp.inspector_animating = a_after;
        let slide_after = compute_docked_pane_slides(inp);

        assert!((p_after - p_before).abs() < 1e-6);
        assert!(
            (slide_after.inspector.right_pad_px - slide_before.inspector.right_pad_px).abs() < 1e-4
        );
        assert!(
            (slide_after.inspector.right_offset_px - slide_before.inspector.right_offset_px).abs()
                < 1e-4
        );
        assert_eq!(slide_after.locked_column_w, slide_before.locked_column_w);
    }

    #[test]
    fn combined_pane_slides_simultaneous_left_and_right_track_live_width_smoothly() {
        // 1160px viewport: live column width and content_pad_x track live footprints continuously
        // across simultaneous left/right slides (no target-width snap).
        let samples = [
            // Both closing (e.g. entering Focus mode)
            (0.9_f32, true, false, 0.9_f32, true),
            (0.5, true, false, 0.4, true),
            (0.1, true, false, 0.05, true),
            // Left opening while right is still closing (overlap)
            (0.2, true, false, 0.7, true),
            (0.8, true, false, 0.1, true),
            // Both opening (e.g. exiting Focus mode)
            (0.3, true, true, 0.3, true),
            (0.7, true, true, 0.9, true),
        ];

        for (r_p, r_anim, i_open, i_p, i_anim) in samples {
            let mut inp = base_pane_slide_input(1160.0);
            inp.rail_progress = r_p;
            inp.rail_animating = r_anim;
            inp.inspector_target_open = i_open;
            inp.inspector_progress = i_p;
            inp.inspector_animating = i_anim;
            let s = compute_docked_pane_slides(inp);
            assert!(s.any_animating);
            let live_rem = 1160.0 - s.rail.clip_w - (252.0 + PANE_INSET_PX) * i_p;
            let expected_pad = 14.0 + 10.0 * ((live_rem - 440.0) / 120.0).clamp(0.0, 1.0);
            assert!((s.content_pad_x - expected_pad).abs() < 1e-4);
            let expected_w = (live_rem - 2.0 * s.content_pad_x).min(MAIN_COLUMN_MAX_WIDTH_PX);
            assert!((s.locked_column_w.unwrap() - expected_w).abs() < 1e-4);
            assert!((s.column_w - expected_w).abs() < 1e-4);
        }

        // Cross-slide between Inspector (252 + 10 = 262px) and Diff drawer (420px):
        // remaining center shrinks smoothly and content_pad_x interpolates across 440..560.
        let mut prev_w = f32::INFINITY;
        for t in [0.1_f32, 0.5, 0.9] {
            let mut inp = base_pane_slide_input(1160.0);
            inp.rail_progress = 1.0;
            inp.inspector_target_open = false;
            inp.inspector_progress = 1.0 - t;
            inp.inspector_animating = true;
            inp.diff_target_open = true;
            inp.diff_progress = t;
            inp.diff_animating = true;
            let s = compute_docked_pane_slides(inp);
            assert!((s.diff.clip_w - DEFAULT_DIFF_DRAWER_WIDTH_PX * t).abs() < 1e-4);
            let live_rem =
                1160.0 - (268.0 + PANE_INSET_PX) - (252.0 + PANE_INSET_PX) * (1.0 - t) - s.diff.clip_w;
            let expected_pad = 14.0 + 10.0 * ((live_rem - 440.0) / 120.0).clamp(0.0, 1.0);
            assert!((s.content_pad_x - expected_pad).abs() < 1e-4);
            assert!(s.content_pad_x >= 14.0 && s.content_pad_x <= 24.0);
            let w = s.locked_column_w.unwrap();
            assert!(w <= prev_w + 1e-4);
            prev_w = w;
        }
    }

    #[test]
    fn combined_pane_slides_settled_states_and_zero_duration_snap() {
        use crate::config::AnimationFeel;

        let t0 = Instant::now();
        for motion in [
            MotionSpec::new(AnimationFeel::Instant, false),
            MotionSpec::new(AnimationFeel::Fluid, true),
        ] {
            let mut layout = LayoutState::default();
            layout.sync_inspector_animation(true, true, motion, t0);
            let (p_close, a_close) =
                layout.sync_inspector_animation(false, true, motion, t0 + Duration::from_millis(10));
            assert_eq!(p_close, 0.0);
            assert!(!a_close);

            let (p_open, a_open) =
                layout.sync_inspector_animation(true, true, motion, t0 + Duration::from_millis(20));
            assert_eq!(p_open, 1.0);
            assert!(!a_open);

            let (d_open, da_open) =
                layout.diff_track.sync_open(true, t0 + Duration::from_millis(30), motion);
            assert_eq!(d_open, 1.0);
            assert!(!da_open);

            let mut inp = base_pane_slide_input(1280.0);
            inp.rail_progress = 1.0;
            inp.inspector_target_open = true;
            inp.inspector_progress = p_open;
            inp.inspector_animating = a_open;
            let settled = compute_docked_pane_slides(inp);
            assert!(!settled.any_animating);
            assert_eq!(settled.locked_column_w, None);
            assert_eq!(settled.inspector.sheet_w, 252.0);
            assert_eq!(
                settled.column_w,
                (1280.0 - (268.0 + PANE_INSET_PX) - (252.0 + PANE_INSET_PX)
                    - 2.0 * settled.content_pad_x)
                    .min(MAIN_COLUMN_MAX_WIDTH_PX)
            );
            assert_eq!(
                settled.inspector.right_pad_px,
                252.0 + PANE_INSET_PX + settled.content_pad_x
            );
            assert_eq!(settled.inspector.right_offset_px, PANE_INSET_PX);
            assert_eq!(settled.rail.clip_w, 268.0 + PANE_INSET_PX);
            assert_eq!(settled.rail.content_shift_x, PANE_INSET_PX);
        }

        // Non-user resize (animate == false) snaps without starting an animation even on Fluid.
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let mut layout = LayoutState::default();
        layout.sync_inspector_animation(true, true, fluid, t0);
        let (p_resize, a_resize) =
            layout.sync_inspector_animation(false, false, fluid, t0 + Duration::from_millis(10));
        assert_eq!(p_resize, 0.0);
        assert!(!a_resize);
    }

    /// Computes the rendered chat column `(x, width)` produced by `render_flight_log` /
    /// `render_bottom_dock` for a given `DockedPaneSlideInput` and `DockedPaneSlides`.
    fn sample_chat_column_x_and_w(input: &DockedPaneSlideInput, slides: &DockedPaneSlides) -> (f32, f32) {
        let right_drawers = slides.diff.clip_w + slides.files.clip_w + slides.live_view.clip_w;
        let live_usable = (input.viewport_w
            - slides.rail.clip_w
            - right_drawers
            - slides.content_pad_x
            - slides.inspector.right_pad_px)
            .max(0.0);
        let col_w = slides
            .locked_column_w
            .unwrap_or_else(|| live_usable.min(MAIN_COLUMN_MAX_WIDTH_PX));
        let margin_left = slides
            .locked_column_margin_left
            .unwrap_or_else(|| ((live_usable - col_w) * 0.5).max(0.0));
        let col_x = slides.rail.clip_w + slides.content_pad_x + margin_left;
        (col_x, col_w)
    }

    #[test]
    fn chat_column_no_jump_on_left_sidebar_open_and_close_fluid() {
        use crate::config::AnimationFeel;

        // (label, viewport_w, rail_w, inspector_open, inspector_w, diff_open, diff_w)
        let cases = [
            // 1552 physical px @ 125% Windows DPI = 1241.6 logical px (default rail + inspector).
            ("1552px@125%-logical-1241.6", 1241.6_f32, 268.0_f32, true, DEFAULT_INSPECTOR_WIDTH_PX, false, 0.0_f32),
            // 1552 logical px with wide rail + Diff drawer (usable < 740 when both open).
            ("1552px-logical-wide-rail-diff", 1552.0, 400.0, false, 0.0, true, DEFAULT_DIFF_DRAWER_WIDTH_PX),
            // Narrower logical window (960px, rail alone).
            ("960px-logical-rail-only", 960.0, 268.0, false, 0.0, false, 0.0),
        ];

        let feel = AnimationFeel::Fluid;
        let motion = MotionSpec::new(feel, false);
        let last_anim_ms = 490;
        let settle_ms = 800;

        for (label, vw, rail_w, insp_open, insp_w, diff_open, diff_w) in cases {
            for closing in [true, false] {
                let t0 = Instant::now();
                let mut layout = LayoutState::default();
                let start_open = closing;
                let target_open = !closing;
                layout.settle_rail_animation(0, start_open);

                let make_inp = |progress: f32, animating: bool| {
                    let mut inp = base_pane_slide_input(vw);
                    inp.rail_open_w = rail_w;
                    inp.rail_progress = progress;
                    inp.rail_animating = animating;
                    inp.inspector_open_w = insp_w;
                    inp.inspector_target_open = insp_open;
                    inp.inspector_progress = if insp_open { 1.0 } else { 0.0 };
                    inp.diff_open_w = diff_w;
                    inp.diff_target_open = diff_open;
                    inp.diff_progress = if diff_open { 1.0 } else { 0.0 };
                    inp
                };

                // Pre-toggle settled frame
                let (p_pre, a_pre) = layout.sync_rail_animation(0, start_open, motion, t0);
                assert!(!a_pre);
                let inp_pre = make_inp(p_pre, a_pre);
                let s_pre = compute_docked_pane_slides(inp_pre);
                let (x_pre, w_pre) = sample_chat_column_x_and_w(&inp_pre, &s_pre);

                // Sample: first frame, mid-slide, last animating frame, first settled frame
                let t_toggle = t0 + Duration::from_millis(10);
                let offsets_ms = [0_u64, 180, last_anim_ms, settle_ms];
                let mut samples = Vec::new();
                for ms in offsets_ms {
                    let (p, a) = layout.sync_rail_animation(
                        1,
                        target_open,
                        motion,
                        t_toggle + Duration::from_millis(ms),
                    );
                    let inp = make_inp(p, a);
                    let s = compute_docked_pane_slides(inp);
                    let (x, w) = sample_chat_column_x_and_w(&inp, &s);
                    samples.push((ms, p, a, s.rail.clip_w, x, w));
                }

                assert!(samples[0].2, "{feel:?} {label} closing={closing}: first frame should animate");
                assert!(samples[1].2, "{feel:?} {label} closing={closing}: mid frame should animate");
                assert!(samples[2].2, "{feel:?} {label} closing={closing}: last anim frame should animate");
                assert!(!samples[3].2, "{feel:?} {label} closing={closing}: settle frame should be settled");

                // Frame 0 has zero width or x jump relative to the pre-toggle settled frame.
                assert!(
                    (samples[0].5 - w_pre).abs() < 1e-3,
                    "{feel:?} {label} closing={closing}: frame 0 width jumped {} -> {}",
                    w_pre,
                    samples[0].5
                );

                // Both chat x and width steps between consecutive samples stay proportional
                // to the rail track's own step with zero snap on start, mid-slide, or settle.
                let mut prev_clip = s_pre.rail.clip_w;
                let mut prev_x = x_pre;
                let mut prev_w = w_pre;
                for &(ms, _, _, clip_w, x, w) in &samples {
                    let track_step = (clip_w - prev_clip).abs();
                    let x_step = (x - prev_x).abs();
                    let w_step = (w - prev_w).abs();
                    assert!(
                        x_step <= track_step + 1e-3,
                        "{feel:?} {label} closing={closing} at {ms}ms: x jumped by {x_step} > track_step {track_step} (prev_x={prev_x}, x={x})"
                    );
                    assert!(
                        w_step <= track_step + 1e-3,
                        "{feel:?} {label} closing={closing} at {ms}ms: w jumped by {w_step} > track_step {track_step} (prev_w={prev_w}, w={w})"
                    );
                    prev_clip = clip_w;
                    prev_x = x;
                    prev_w = w;
                }
            }
        }
    }

    #[test]
    fn chat_column_no_jump_on_right_pane_open_and_close_fluid() {
        use crate::config::AnimationFeel;

        // Right-hand docked Inspector at 1241.6 logical px (1552 @ 125%) and 1160px, with rail open.
        let feel = AnimationFeel::Fluid;
        let motion = MotionSpec::new(feel, false);
        let last_anim_ms = 490;
        let settle_ms = 800;

        for vw in [1241.6_f32, 1160.0] {
            for closing in [true, false] {
                let t0 = Instant::now();
                let mut layout = LayoutState::default();
                let start_open = closing;
                let target_open = !closing;
                layout.sync_inspector_animation(start_open, true, motion, t0);

                let make_inp = |target: bool, progress: f32, animating: bool| {
                    let mut inp = base_pane_slide_input(vw);
                    inp.rail_open_w = 268.0;
                    inp.rail_progress = 1.0;
                    inp.inspector_open_w = DEFAULT_INSPECTOR_WIDTH_PX;
                    inp.inspector_target_open = target;
                    inp.inspector_progress = progress;
                    inp.inspector_animating = animating;
                    inp
                };

                let (p_pre, a_pre) = layout.sync_inspector_animation(start_open, false, motion, t0);
                let inp_pre = make_inp(start_open, p_pre, a_pre);
                let s_pre = compute_docked_pane_slides(inp_pre);
                let (x_pre, w_pre) = sample_chat_column_x_and_w(&inp_pre, &s_pre);

                let t_toggle = t0 + Duration::from_millis(10);
                let mut samples = Vec::new();
                for (idx, ms) in [0_u64, 180, last_anim_ms, settle_ms].into_iter().enumerate() {
                    let (p, a) = layout.sync_inspector_animation(
                        target_open,
                        idx == 0,
                        motion,
                        t_toggle + Duration::from_millis(ms),
                    );
                    let inp = make_inp(target_open, p, a);
                    let s = compute_docked_pane_slides(inp);
                    let (x, w) = sample_chat_column_x_and_w(&inp, &s);
                    samples.push((ms, a, s.inspector.right_pad_px, x, w));
                }

                assert!(samples[0].1 && samples[1].1 && samples[2].1 && !samples[3].1);
                assert!(
                    (samples[0].4 - w_pre).abs() < 1e-3,
                    "{feel:?} vw={vw} closing={closing}: frame 0 width jumped {} -> {}",
                    w_pre,
                    samples[0].4
                );
                let mut prev_pad = s_pre.inspector.right_pad_px;
                let mut prev_x = x_pre;
                let mut prev_w = w_pre;
                for &(ms, _, pad, x, w) in &samples {
                    let track_step = (pad - prev_pad).abs();
                    let x_step = (x - prev_x).abs();
                    let w_step = (w - prev_w).abs();
                    assert!(
                        x_step <= track_step + 1e-3,
                        "{feel:?} vw={vw} closing={closing} at {ms}ms: x jumped by {x_step} > track_step {track_step}"
                    );
                    assert!(
                        w_step <= track_step + 1e-3,
                        "{feel:?} vw={vw} closing={closing} at {ms}ms: w jumped by {w_step} > track_step {track_step}"
                    );
                    prev_pad = pad;
                    prev_x = x;
                    prev_w = w;
                }
            }
        }
    }

    #[test]
    fn chat_column_no_jump_on_mid_slide_reversal_fluid() {
        use crate::config::AnimationFeel;

        let feel = AnimationFeel::Fluid;
        let motion = MotionSpec::new(feel, false);
        let t0 = Instant::now();
        let mut layout = LayoutState::default();
        layout.settle_rail_animation(0, true);

        let make_inp = |progress: f32, animating: bool| {
            let mut inp = base_pane_slide_input(1241.6);
            inp.rail_open_w = 268.0;
            inp.rail_progress = progress;
            inp.rail_animating = animating;
            inp.inspector_open_w = DEFAULT_INSPECTOR_WIDTH_PX;
            inp.inspector_target_open = true;
            inp.inspector_progress = 1.0;
            inp
        };

        // Start closing (open -> closed)
        let t_close = t0 + Duration::from_millis(10);
        let _ = layout.sync_rail_animation(1, false, motion, t_close);
        let t_rev = t_close + Duration::from_millis(120);
        let (p_before, a_before) = layout.sync_rail_animation(1, false, motion, t_rev);
        assert!(a_before);
        let inp_before = make_inp(p_before, a_before);
        let s_before = compute_docked_pane_slides(inp_before);
        let (x_before, w_before) = sample_chat_column_x_and_w(&inp_before, &s_before);

        // Reverse mid-slide back to open at exact same instant: neither x nor w may jump.
        let (p_after, a_after) = layout.sync_rail_animation(2, true, motion, t_rev);
        assert!(a_after);
        let inp_after = make_inp(p_after, a_after);
        let s_after = compute_docked_pane_slides(inp_after);
        let (x_after, w_after) = sample_chat_column_x_and_w(&inp_after, &s_after);
        assert!(
            (x_after - x_before).abs() < 1e-3,
            "{feel:?} reversal jumped x from {x_before} to {x_after}"
        );
        assert!(
            (w_after - w_before).abs() < 1e-3,
            "{feel:?} reversal jumped w from {w_before} to {w_after}"
        );

        // Settle back to open: reaches settled open width cleanly with no snap.
        let (p_done, a_done) =
            layout.sync_rail_animation(2, true, motion, t_rev + Duration::from_millis(900));
        assert!(!a_done);
        let inp_done = make_inp(p_done, a_done);
        let s_done = compute_docked_pane_slides(inp_done);
        let (_x_done, w_done) = sample_chat_column_x_and_w(&inp_done, &s_done);
        let expected_open_w =
            (1241.6 - (268.0 + PANE_INSET_PX) - (DEFAULT_INSPECTOR_WIDTH_PX + PANE_INSET_PX)
                - 2.0 * s_done.content_pad_x)
                .min(MAIN_COLUMN_MAX_WIDTH_PX);
        assert!(
            (w_done - expected_open_w).abs() < 1e-3,
            "{feel:?} settled open width {w_done} != expected {expected_open_w}"
        );
    }

    #[test]
    fn combined_pane_slides_wide_custom_widths_protect_center_and_avoid_jumps() {
        let layout = LayoutState::from_settings(&LayoutSettings {
            sessions_width: Some(MAX_SESSIONS_WIDTH_PX),
            inspector_width: Some(MAX_INSPECTOR_WIDTH_PX),
            sessions_open: true,
        });

        // 1. Settled both-open at 932px and 960px: wide custom widths cap cleanly so center
        //    never squeezes below MIN_TRANSCRIPT_WIDTH_PX (400px) and neither pane drops below min.
        for vw in [WIDE_BOTH_PANES_MIN_WIDTH_PX, 960.0_f32] {
            let rail_pref = layout.open_sessions_width(vw, UiDensity::Default);
            let insp_pref = layout.open_inspector_width(vw, 0.0);
            let mut inp = base_pane_slide_input(vw);
            inp.rail_open_w = rail_pref;
            inp.rail_progress = 1.0;
            inp.inspector_open_w = insp_pref;
            inp.inspector_target_open = true;
            inp.inspector_progress = 1.0;
            let s = compute_docked_pane_slides(inp);

            assert!(s.rail.rail_content_w >= MIN_SESSIONS_WIDTH_PX, "vw={vw}");
            assert!(s.inspector.sheet_w >= MIN_INSPECTOR_WIDTH_PX, "vw={vw}");
            let remaining = vw - s.rail.clip_w - (s.inspector.sheet_w + PANE_INSET_PX);
            assert!(
                remaining >= MIN_TRANSCRIPT_WIDTH_PX - 1e-4,
                "vw={vw}: remaining={remaining} < 400"
            );
            assert_eq!(s.locked_column_w, None);
            assert!(
                (s.column_w - (remaining - 2.0 * s.content_pad_x).max(0.0).min(MAIN_COLUMN_MAX_WIDTH_PX))
                    .abs()
                    < 1e-4
            );
        }

        // 2. Opening inspector at 960px while wide custom rail is open: frame 0 keeps exact
        //    standalone rail width (zero jump) and narrows smoothly as inspector slides in.
        let vw = 960.0_f32;
        let rail_pref = layout.open_sessions_width(vw, UiDensity::Default);
        let insp_pref = layout.open_inspector_width(vw, 0.0);
        let mut inp = base_pane_slide_input(vw);
        inp.rail_open_w = rail_pref;
        inp.rail_progress = 1.0;
        inp.inspector_open_w = insp_pref;

        let settled_rail_only = compute_docked_pane_slides(inp);
        assert_eq!(settled_rail_only.rail.rail_content_w, rail_pref);

        inp.inspector_target_open = true;
        inp.inspector_animating = true;
        let mut prev_rail_w = settled_rail_only.rail.rail_content_w;
        for u in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
            inp.inspector_progress = u;
            let s = compute_docked_pane_slides(inp);
            if u == 0.0 {
                assert_eq!(s.rail.rail_content_w, settled_rail_only.rail.rail_content_w);
            }
            assert!(s.rail.rail_content_w <= prev_rail_w + 1e-4);
            assert!(s.rail.rail_content_w >= MIN_SESSIONS_WIDTH_PX);
            assert!(s.inspector.sheet_w >= MIN_INSPECTOR_WIDTH_PX);
            let remaining = vw - s.rail.clip_w - (s.inspector.sheet_w + PANE_INSET_PX) * u;
            assert!(remaining >= MIN_TRANSCRIPT_WIDTH_PX - 1e-4, "u={u}: rem={remaining}");
            prev_rail_w = s.rail.rail_content_w;
        }

        // 3. Closing rail at 960px while wide custom inspector is open: frame 0 keeps exact
        //    capped inspector width (zero jump) and widens smoothly to full preferred width.
        let mut inp2 = base_pane_slide_input(vw);
        inp2.rail_open_w = rail_pref;
        inp2.rail_progress = 1.0;
        inp2.inspector_open_w = insp_pref;
        inp2.inspector_target_open = true;
        inp2.inspector_progress = 1.0;
        let settled_both = compute_docked_pane_slides(inp2);

        inp2.rail_animating = true;
        let mut prev_insp_w = settled_both.inspector.sheet_w;
        for u in [1.0_f32, 0.75, 0.5, 0.25, 0.0] {
            inp2.rail_progress = u;
            let s = compute_docked_pane_slides(inp2);
            if u == 1.0 {
                assert_eq!(s.inspector.sheet_w, settled_both.inspector.sheet_w);
            }
            assert!(s.inspector.sheet_w + 1e-4 >= prev_insp_w);
            assert!(s.inspector.sheet_w <= insp_pref + 1e-4);
            let remaining = vw - s.rail.clip_w - (s.inspector.sheet_w + PANE_INSET_PX);
            assert!(remaining >= MIN_TRANSCRIPT_WIDTH_PX - 1e-4, "u={u}: rem={remaining}");
            prev_insp_w = s.inspector.sheet_w;
        }
        assert_eq!(prev_insp_w, insp_pref);
    }
}
