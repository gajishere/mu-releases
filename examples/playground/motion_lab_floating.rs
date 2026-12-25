//! Pure geometry, state, shadow, and escape helpers for the full-window Motion Lab
//! Current vs Floating layout prototype.

use gpui_kit::{BoxShadow, Rgba, point, px};

use crate::ui::palette::OledPalette;

use super::motion_lab_panels::{RIGHT_PANEL_DESKTOP_W_PX, RIGHT_PANEL_MIN_DOCKED_W_PX};
use super::{
    ANCHORED_TOGGLE_X_PX, CHAT_CONTENT_MAX_WIDTH_PX, DESKTOP_RAIL_WIDTH_PX,
    MIN_DOCKED_RAIL_WIDTH_PX, NARROW_BREAKPOINT_PX, SHELL_COMPOSER_MAX_WIDTH_PX, ShellFrameGeometry,
};

pub(super) const FLOATING_SHEET_RADIUS_PX: f32 = 18.0;
pub(super) const FLOATING_SHEET_INSET_PX: f32 = 10.0;
pub(super) const FLOATING_SHEET_OFFSCREEN_GAP_PX: f32 = 16.0;
pub(super) const FLOATING_MIN_CENTER_W_PX: f32 = 380.0;
pub(super) const FLOATING_LEFT_MIN_W_PX: f32 = 200.0;
pub(super) const FLOATING_RIGHT_MIN_W_PX: f32 = 230.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ShellLayoutMode {
    #[default]
    Current,
    Floating,
}

impl ShellLayoutMode {
    pub(super) const ALL: [Self; 2] = [Self::Current, Self::Floating];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Current => "Current",
            Self::Floating => "Floating",
        }
    }

    pub(super) const fn compact_label(self) -> &'static str {
        match self {
            Self::Current => "Curr",
            Self::Floating => "Float",
        }
    }

    pub(super) const fn tooltip(self) -> &'static str {
        match self {
            Self::Current => "Current layout: docked split panes on desktop",
            Self::Floating => "Floating layout: persistent rounded inset sheets alongside the workspace",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum FloatingPaneSide {
    #[default]
    Sidebar,
    RightPanel,
}

/// Responsive density rules for the full-window Motion Lab top bar so all controls
/// (including `Current | Floating` and both pane toggles) stay reachable even when narrow
/// without pushing native window controls off-screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ShellTopBarDensity {
    pub(super) compact_layout_labels: bool,
    pub(super) compact_refresh_labels: bool,
    pub(super) compact_exit_label: bool,
    pub(super) icon_only_exit: bool,
    pub(super) show_title: bool,
    pub(super) show_branch_badge: bool,
    pub(super) show_reduced_badge: bool,
    pub(super) group_gap_px: f32,
}

pub(super) fn compute_top_bar_density(viewport_w: f32) -> ShellTopBarDensity {
    let vw = sanitize_viewport_w(viewport_w);
    ShellTopBarDensity {
        compact_layout_labels: vw < 620.0,
        compact_refresh_labels: vw < 920.0,
        compact_exit_label: vw < 1080.0,
        icon_only_exit: vw < 760.0,
        show_title: vw >= 800.0,
        show_branch_badge: vw >= 1000.0,
        show_reduced_badge: vw >= 1120.0,
        group_gap_px: if vw < NARROW_BREAKPOINT_PX {
            3.0
        } else if vw < 860.0 {
            6.0
        } else {
            8.0
        },
    }
}

/// Geometry for a single fixed-size floating sheet sliding from just off-edge to its resting inset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FloatingSheetGeometry {
    pub(super) progress: f32,
    pub(super) visible: bool,
    pub(super) interactive: bool,
    pub(super) width_px: f32,
    pub(super) inset_px: f32,
    pub(super) radius_px: f32,
    /// Offset from the anchored viewport edge (`left` for sidebar, `right` for right panel).
    /// Starts off-edge at `-(width_px + FLOATING_SHEET_OFFSCREEN_GAP_PX)` when `progress == 0.0`
    /// and settles at `inset_px` when `progress == 1.0`.
    pub(super) edge_offset_px: f32,
}

/// Complete frame geometry for Floating layout mode.
/// Both floating sheets are persistent non-modal panes: they never dim or block the workspace,
/// and their horizontal footprint (`width + outer inset`) is reserved smoothly via flex spacers
/// on both sides so chat and composer stay centered and resize smoothly with `remaining_panel_w`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FloatingShellGeometry {
    pub(super) workspace: ShellFrameGeometry,
    pub(super) left_sheet: FloatingSheetGeometry,
    pub(super) right_sheet: FloatingSheetGeometry,
    pub(super) left_spacer_w: f32,
    pub(super) right_spacer_w: f32,
    pub(super) can_show_both: bool,
    pub(super) backdrop_opacity: f32,
}

pub(super) fn sanitize_viewport_w(viewport_w: f32) -> f32 {
    if viewport_w.is_finite() {
        viewport_w.max(320.0)
    } else {
        1160.0
    }
}

/// Computes fixed sheet widths for left (sidebar) and right (workspace inspector) floating sheets.
/// Reduces sheet widths progressively on smaller screens so both panes fit alongside a usable
/// center column at 1160px and 960px, and a single pane fits alongside chat even at 650px.
pub(super) fn floating_sheet_widths(viewport_w: f32) -> (f32, f32) {
    let vw = sanitize_viewport_w(viewport_w);
    let max_single_w = (vw - FLOATING_SHEET_INSET_PX - 260.0)
        .max(180.0)
        .min((vw - 2.0 * FLOATING_SHEET_INSET_PX).max(180.0));

    let left_w = if vw >= 1120.0 {
        DESKTOP_RAIL_WIDTH_PX
    } else if vw >= 900.0 {
        (vw * 0.23).clamp(MIN_DOCKED_RAIL_WIDTH_PX, DESKTOP_RAIL_WIDTH_PX)
    } else {
        (vw * 0.31).clamp(FLOATING_LEFT_MIN_W_PX, MIN_DOCKED_RAIL_WIDTH_PX)
    }
    .min(max_single_w);

    let right_w = if vw >= 1200.0 {
        RIGHT_PANEL_DESKTOP_W_PX
    } else if vw >= 1040.0 {
        (vw * 0.30).clamp(RIGHT_PANEL_MIN_DOCKED_W_PX, RIGHT_PANEL_DESKTOP_W_PX)
    } else if vw >= 900.0 {
        (vw * 0.3125).clamp(290.0, 312.0)
    } else {
        (vw * 0.38).clamp(FLOATING_RIGHT_MIN_W_PX, 290.0)
    }
    .min(max_single_w);

    (left_w, right_w)
}

/// Returns true only when both floating sheets can be displayed simultaneously while still
/// protecting a useful center chat column (`>= FLOATING_MIN_CENTER_W_PX`).
pub(super) fn floating_allows_both(viewport_w: f32) -> bool {
    let vw = sanitize_viewport_w(viewport_w);
    let (left_w, right_w) = floating_sheet_widths(vw);
    let remaining_center =
        vw - (left_w + FLOATING_SHEET_INSET_PX) - (right_w + FLOATING_SHEET_INSET_PX);
    remaining_center >= FLOATING_MIN_CENTER_W_PX
}

/// Resolves simultaneous open states when the viewport is too narrow to show both sheets.
/// Returns `(keep_sidebar_open, keep_right_panel_open)`.
pub(super) fn resolve_narrow_pane_conflict(
    viewport_w: f32,
    sidebar_open: bool,
    right_panel_open: bool,
    preferred: FloatingPaneSide,
) -> (bool, bool) {
    if !(sidebar_open && right_panel_open) || floating_allows_both(viewport_w) {
        return (sidebar_open, right_panel_open);
    }
    match preferred {
        FloatingPaneSide::Sidebar => (true, false),
        FloatingPaneSide::RightPanel => (false, true),
    }
}

pub(super) fn compute_floating_sheet_geometry(
    width_px: f32,
    open: bool,
    raw_progress: f32,
) -> FloatingSheetGeometry {
    let progress = raw_progress.clamp(0.0, 1.0);
    let visible = open || progress > 0.001;
    let closed_offset = -(width_px + FLOATING_SHEET_OFFSCREEN_GAP_PX);
    let resting_offset = FLOATING_SHEET_INSET_PX;
    let edge_offset_px = closed_offset + (resting_offset - closed_offset) * progress;

    FloatingSheetGeometry {
        progress,
        visible,
        interactive: open,
        width_px,
        inset_px: FLOATING_SHEET_INSET_PX,
        radius_px: FLOATING_SHEET_RADIUS_PX,
        edge_offset_px,
    }
}

/// Continuously interpolates horizontal workspace inset between 14px and 24px across
/// `remaining_panel_w` in `440..=560` so `remaining_panel_w - 2 * content_pad_x` stays
/// strictly monotonic without a discrete jump at 500px.
fn floating_content_pad_x(remaining_panel_w: f32, is_narrow: bool) -> f32 {
    if is_narrow {
        return 14.0;
    }
    let t = ((remaining_panel_w - 440.0) / 120.0).clamp(0.0, 1.0);
    14.0 + 10.0 * t
}

pub(super) fn compute_floating_shell_geometry(
    viewport_w: f32,
    sidebar_open: bool,
    sidebar_progress: f32,
    right_open: bool,
    right_progress: f32,
    preferred_pane: FloatingPaneSide,
) -> FloatingShellGeometry {
    let vw = sanitize_viewport_w(viewport_w);
    let is_narrow = vw < NARROW_BREAKPOINT_PX;
    let compact_header = vw < 860.0;
    let (left_w, right_w) = floating_sheet_widths(vw);
    let can_show_both = floating_allows_both(vw);

    // When the viewport cannot host both sheets alongside a usable chat column, suppress the
    // non-preferred sheet immediately—including while it is still animating closed during a
    // live resize or cross-switch—so both sheets never squeeze or overlap the workspace.
    let (eff_sidebar_open, eff_right_open) =
        resolve_narrow_pane_conflict(vw, sidebar_open, right_open, preferred_pane);
    let suppress_left = !can_show_both
        && (eff_right_open
            || (!eff_sidebar_open
                && right_progress > 0.001
                && preferred_pane == FloatingPaneSide::RightPanel));
    let suppress_right = !can_show_both
        && (eff_sidebar_open
            || (!eff_right_open
                && sidebar_progress > 0.001
                && preferred_pane == FloatingPaneSide::Sidebar));
    let eff_sidebar_progress = if suppress_left { 0.0 } else { sidebar_progress };
    let eff_right_progress = if suppress_right { 0.0 } else { right_progress };

    let left_sheet = compute_floating_sheet_geometry(left_w, eff_sidebar_open, eff_sidebar_progress);
    let right_sheet = compute_floating_sheet_geometry(right_w, eff_right_open, eff_right_progress);

    // Reserve each sheet's full horizontal footprint (width + outer inset) smoothly via real
    // flex spacers so chat and composer glide smoothly with either panel and never overlap it.
    let left_footprint = left_sheet.width_px + left_sheet.inset_px;
    let right_footprint = right_sheet.width_px + right_sheet.inset_px;
    let left_spacer_w = left_footprint * left_sheet.progress;
    let right_spacer_w = right_footprint * right_sheet.progress;
    let remaining_panel_w = (vw - left_spacer_w - right_spacer_w).max(0.0);

    // Smoothly derive chat & composer widths and horizontal inset from actual animated
    // remaining_panel_w as both spacers move (no visibility-based width locking or 500px jump).
    let content_pad_x = floating_content_pad_x(remaining_panel_w, is_narrow);
    let usable_w = (remaining_panel_w - 2.0 * content_pad_x).max(0.0);
    let chat_column_w = usable_w.min(CHAT_CONTENT_MAX_WIDTH_PX);
    let composer_w = usable_w.min(SHELL_COMPOSER_MAX_WIDTH_PX);
    let chat_center_x = left_spacer_w + remaining_panel_w * 0.5;

    let workspace = ShellFrameGeometry {
        progress: left_sheet.progress,
        is_narrow,
        compact_header,
        anchored_toggle_x: ANCHORED_TOGGLE_X_PX,
        rail_content_w: left_w,
        sidebar_offset_px: left_spacer_w,
        sidebar_clip_w: left_w,
        sidebar_docked_w: left_spacer_w,
        sidebar_content_shift_x: 0.0,
        remaining_panel_w,
        content_pad_x,
        chat_column_w,
        composer_w,
        chat_center_x,
        overlay_backdrop_opacity: 0.0,
    };

    FloatingShellGeometry {
        workspace,
        left_sheet,
        right_sheet,
        left_spacer_w,
        right_spacer_w,
        can_show_both,
        backdrop_opacity: 0.0,
    }
}

/// Soft directional + ambient animated shadow for a floating sheet.
pub(super) fn floating_sheet_shadows(
    p: &OledPalette,
    side: FloatingPaneSide,
    progress: f32,
) -> Vec<BoxShadow> {
    let t = progress.clamp(0.0, 1.0);
    if t <= 0.001 {
        return Vec::new();
    }
    let dir_x = match side {
        FloatingPaneSide::Sidebar => 1.0,
        FloatingPaneSide::RightPanel => -1.0,
    };
    let (primary_alpha, ambient_alpha, base_rgb) = if p.is_light {
        (0.14 * t, 0.07 * t, (0.07, 0.07, 0.09))
    } else {
        (0.48 * t, 0.26 * t, (0.0, 0.0, 0.0))
    };
    let primary = Rgba {
        r: base_rgb.0,
        g: base_rgb.1,
        b: base_rgb.2,
        a: primary_alpha,
    };
    let ambient = Rgba {
        r: base_rgb.0,
        g: base_rgb.1,
        b: base_rgb.2,
        a: ambient_alpha,
    };

    vec![
        BoxShadow {
            color: primary.into(),
            offset: point(px(dir_x * 8.0 * t), px(10.0 * t)),
            blur_radius: px(28.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: ambient.into(),
            offset: point(px(dir_x * 2.0 * t), px(4.0 * t)),
            blur_radius: px(10.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::super::motion_lab_panels::RightPanelTab;
    use super::super::{
        MotionLab, ShellMotionMode, SidebarTrack, TRANSCRIPT_NAV_CLEARANCE_PX,
        compute_composer_toolbar_layout, compute_transcript_column_layout,
    };
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};
    use crate::motion_lab_popovers::{ShellEscapeOutcome, resolve_shell_escape_target};
    use std::time::{Duration, Instant};

    #[test]
    fn floating_panes_resize_chat_and_composer_smoothly_without_jumps_or_dim() {
        for vw in [1160.0_f32, 960.0] {
            let closed = compute_floating_shell_geometry(
                vw,
                false,
                0.0,
                false,
                0.0,
                FloatingPaneSide::Sidebar,
            );
            assert_eq!(closed.backdrop_opacity, 0.0);
            assert_eq!(closed.workspace.overlay_backdrop_opacity, 0.0);
            assert_eq!(closed.left_spacer_w, 0.0);
            assert_eq!(closed.right_spacer_w, 0.0);
            assert!((closed.workspace.remaining_panel_w - vw).abs() < 1e-3);
            assert!((closed.workspace.chat_center_x - vw * 0.5).abs() < 1e-3);

            // Sweep left-only, right-only, and both panes across the full [0, 1] interval
            // (including first/last samples): strictly monotonic with proportional per-step shifts.
            for (open_l, open_r, pref) in [
                (true, false, FloatingPaneSide::Sidebar),
                (false, true, FloatingPaneSide::RightPanel),
                (true, true, FloatingPaneSide::RightPanel),
            ] {
                let mut prev = closed;
                let mut prev_t = compute_transcript_column_layout(
                    prev.workspace.remaining_panel_w,
                    prev.workspace.content_pad_x,
                );
                for step in 1..=50 {
                    let p = step as f32 / 50.0;
                    let g = compute_floating_shell_geometry(
                        vw,
                        open_l,
                        if open_l { p } else { 0.0 },
                        open_r,
                        if open_r { p } else { 0.0 },
                        pref,
                    );
                    let t = compute_transcript_column_layout(
                        g.workspace.remaining_panel_w,
                        g.workspace.content_pad_x,
                    );
                    assert_eq!(g.backdrop_opacity, 0.0);
                    let d_rem = prev.workspace.remaining_panel_w - g.workspace.remaining_panel_w;
                    assert!(d_rem > 0.0, "remaining_panel_w must shrink monotonically");
                    assert!(
                        g.workspace.content_pad_x >= 14.0 - 1e-4
                            && g.workspace.content_pad_x <= prev.workspace.content_pad_x + 1e-4
                    );
                    assert!(
                        (prev.workspace.content_pad_x - g.workspace.content_pad_x).abs()
                            <= d_rem + 1e-3
                    );
                    assert!(g.workspace.chat_column_w <= prev.workspace.chat_column_w + 1e-4);
                    assert!(g.workspace.composer_w <= prev.workspace.composer_w + 1e-4);
                    assert!(
                        (prev.workspace.chat_column_w - g.workspace.chat_column_w).abs()
                            <= d_rem + 1e-3
                    );
                    assert!(
                        (prev.workspace.composer_w - g.workspace.composer_w).abs()
                            <= d_rem + 1e-3
                    );
                    assert!(t.transcript_col_w <= prev_t.transcript_col_w + 1e-4);
                    assert!((prev_t.transcript_col_w - t.transcript_col_w).abs() <= d_rem + 1e-3);
                    assert!((prev_t.left_edge_x - t.left_edge_x).abs() <= d_rem + 1e-3);
                    assert!(t.right_gap_px >= TRANSCRIPT_NAV_CLEARANCE_PX - 1e-3);
                    prev = g;
                    prev_t = t;
                }
                if open_l {
                    assert!(
                        (prev.left_spacer_w - (prev.left_sheet.width_px + FLOATING_SHEET_INSET_PX))
                            .abs()
                            < 1e-3
                    );
                }
                if open_r {
                    assert!(
                        (prev.right_spacer_w
                            - (prev.right_sheet.width_px + FLOATING_SHEET_INSET_PX))
                            .abs()
                            < 1e-3
                    );
                }
                assert!(closed.workspace.composer_w >= prev.workspace.composer_w);
            }
        }

        // Mid-slide reversal preserves exact widths and center position with zero snap.
        let t0 = Instant::now();
        let mut left_track = SidebarTrack::settled(false, ShellMotionMode::Fluid);
        let mut right_track = SidebarTrack::settled(false, ShellMotionMode::Fluid);
        left_track.set_open(true, t0, ShellMotionMode::Fluid, false);
        right_track.set_open(true, t0, ShellMotionMode::Fluid, false);

        let t_rev = t0 + Duration::from_millis(160);
        let before = compute_floating_shell_geometry(
            960.0,
            true,
            left_track.sample(t_rev, false),
            true,
            right_track.sample(t_rev, false),
            FloatingPaneSide::RightPanel,
        );
        left_track.set_open(false, t_rev, ShellMotionMode::Fluid, false);
        right_track.set_open(false, t_rev, ShellMotionMode::Fluid, false);
        let at_rev = compute_floating_shell_geometry(
            960.0,
            false,
            left_track.sample(t_rev, false),
            false,
            right_track.sample(t_rev, false),
            FloatingPaneSide::RightPanel,
        );
        assert!((at_rev.workspace.chat_column_w - before.workspace.chat_column_w).abs() < 1e-4);
        assert!((at_rev.workspace.composer_w - before.workspace.composer_w).abs() < 1e-4);
        assert!((at_rev.workspace.chat_center_x - before.workspace.chat_center_x).abs() < 1e-4);

        let t_back = t_rev + Duration::from_millis(80);
        let returning = compute_floating_shell_geometry(
            960.0,
            false,
            left_track.sample(t_back, false),
            false,
            right_track.sample(t_back, false),
            FloatingPaneSide::RightPanel,
        );
        assert!(returning.workspace.remaining_panel_w > at_rev.workspace.remaining_panel_w);
        assert!(returning.workspace.composer_w >= at_rev.workspace.composer_w);
    }

    #[test]
    fn floating_sheet_slides_fixed_width_from_off_edge_to_resting_inset() {
        let w = 256.0_f32;
        let closed = compute_floating_sheet_geometry(w, false, 0.0);
        let mid = compute_floating_sheet_geometry(w, true, 0.5);
        let open = compute_floating_sheet_geometry(w, true, 1.0);

        assert!(!closed.visible);
        assert!(!closed.interactive);
        assert!((closed.width_px - w).abs() < 1e-3);
        assert!((closed.edge_offset_px - -(w + FLOATING_SHEET_OFFSCREEN_GAP_PX)).abs() < 1e-3);

        assert!(mid.visible);
        assert!(mid.interactive);
        assert!((mid.width_px - w).abs() < 1e-3);
        assert!(mid.edge_offset_px > closed.edge_offset_px);
        assert!(mid.edge_offset_px < open.edge_offset_px);

        assert!(open.visible);
        assert!(open.interactive);
        assert!((open.width_px - w).abs() < 1e-3);
        assert!((open.edge_offset_px - FLOATING_SHEET_INSET_PX).abs() < 1e-3);
        assert!((open.inset_px - 10.0).abs() < 1e-3);
        assert!((open.radius_px - 18.0).abs() < 1e-3);
    }

    #[test]
    fn floating_keeps_both_panes_usable_at_1160_and_960_without_dim_or_overflow() {
        for vw in [1160.0_f32, 960.0] {
            let both = compute_floating_shell_geometry(
                vw,
                true,
                1.0,
                true,
                1.0,
                FloatingPaneSide::RightPanel,
            );
            assert!(both.can_show_both, "expected both panes allowed at vw={vw}");
            assert_eq!(both.backdrop_opacity, 0.0);
            assert_eq!(both.workspace.overlay_backdrop_opacity, 0.0);
            assert!(both.left_sheet.visible && both.right_sheet.visible);

            let left_right_edge = both.left_sheet.edge_offset_px + both.left_sheet.width_px;
            let right_left_edge = vw - both.right_sheet.edge_offset_px - both.right_sheet.width_px;
            assert!(
                right_left_edge - left_right_edge >= FLOATING_MIN_CENTER_W_PX,
                "expected usable center >= {}px at vw={vw}, got {}",
                FLOATING_MIN_CENTER_W_PX,
                right_left_edge - left_right_edge
            );
            assert!(
                both.workspace.remaining_panel_w >= FLOATING_MIN_CENTER_W_PX,
                "expected remaining_panel_w >= {}px at vw={vw}",
                FLOATING_MIN_CENTER_W_PX
            );
            assert!(
                both.workspace.composer_w + 2.0 * both.workspace.content_pad_x
                    <= both.workspace.remaining_panel_w + 0.5
            );
            assert!(
                both.workspace.chat_column_w + 2.0 * both.workspace.content_pad_x
                    <= both.workspace.remaining_panel_w + 0.5
            );
            let toolbar = compute_composer_toolbar_layout(both.workspace.composer_w, 3);
            assert!(
                toolbar.add_btn_reachable,
                "composer toolbar add button must stay reachable at vw={vw}"
            );
        }
    }

    #[test]
    fn limited_space_prefers_last_pane_and_fits_single_pane_alongside_chat_even_at_650() {
        // At 860, 760, 650, and 620, showing both panes would squeeze chat below FLOATING_MIN_CENTER_W_PX,
        // so floating_allows_both returns false and prefers the last opened pane without dimming.
        for vw in [860.0_f32, 760.0, 650.0, 620.0] {
            let g_right = compute_floating_shell_geometry(
                vw,
                true,
                1.0,
                true,
                1.0,
                FloatingPaneSide::RightPanel,
            );
            assert!(!g_right.can_show_both, "expected single-pane mode at vw={vw}");
            assert!(!g_right.left_sheet.visible);
            assert!(g_right.right_sheet.visible);
            assert_eq!(g_right.left_spacer_w, 0.0);
            assert!(g_right.right_spacer_w > 0.0);
            assert_eq!(g_right.backdrop_opacity, 0.0);

            let g_left = compute_floating_shell_geometry(
                vw,
                true,
                1.0,
                true,
                1.0,
                FloatingPaneSide::Sidebar,
            );
            assert!(!g_left.can_show_both, "expected single-pane mode at vw={vw}");
            assert!(g_left.left_sheet.visible);
            assert!(!g_left.right_sheet.visible);
            assert!(g_left.left_spacer_w > 0.0);
            assert_eq!(g_left.right_spacer_w, 0.0);
            assert_eq!(g_left.backdrop_opacity, 0.0);
        }

        // Even at 650px, a single floating pane fits cleanly alongside a usable chat column
        // without covering/dimming it and keeps composer controls reachable.
        let left_650 = compute_floating_shell_geometry(
            650.0,
            true,
            1.0,
            false,
            0.0,
            FloatingPaneSide::Sidebar,
        );
        assert!(left_650.workspace.remaining_panel_w >= FLOATING_MIN_CENTER_W_PX);
        assert!(
            compute_composer_toolbar_layout(left_650.workspace.composer_w, 3).add_btn_reachable
        );

        let right_650 = compute_floating_shell_geometry(
            650.0,
            false,
            0.0,
            true,
            1.0,
            FloatingPaneSide::RightPanel,
        );
        assert!(right_650.workspace.remaining_panel_w >= FLOATING_MIN_CENTER_W_PX);
        assert!(
            compute_composer_toolbar_layout(right_650.workspace.composer_w, 3).add_btn_reachable
        );

        // Non-preferred closing sheet must not reappear over the preferred sheet during
        // narrow resize or cross-switch animations.
        let g_cross_right = compute_floating_shell_geometry(
            650.0,
            false,
            0.7,
            true,
            0.3,
            FloatingPaneSide::RightPanel,
        );
        assert!(!g_cross_right.left_sheet.visible);
        assert!(g_cross_right.right_sheet.visible);

        let g_cross_left = compute_floating_shell_geometry(
            650.0,
            true,
            0.3,
            false,
            0.7,
            FloatingPaneSide::Sidebar,
        );
        assert!(g_cross_left.left_sheet.visible);
        assert!(!g_cross_left.right_sheet.visible);
    }

    #[test]
    fn escape_target_treats_floating_sidebar_as_overlay_on_wide_viewports() {
        let is_overlay =
            |is_narrow: bool, mode: ShellLayoutMode| is_narrow || mode == ShellLayoutMode::Floating;

        // Current mode on wide: sidebar is docked, so Escape exits lab once popovers & right panel are closed.
        assert_eq!(
            resolve_shell_escape_target(false, false, is_overlay(false, ShellLayoutMode::Current), true),
            ShellEscapeOutcome::ExitLab
        );

        // Floating mode on wide: floating sidebar is dismissed before exiting lab.
        assert_eq!(
            resolve_shell_escape_target(false, false, is_overlay(false, ShellLayoutMode::Floating), true),
            ShellEscapeOutcome::CloseNarrowSidebar
        );
        assert_eq!(
            resolve_shell_escape_target(false, false, is_overlay(false, ShellLayoutMode::Floating), false),
            ShellEscapeOutcome::ExitLab
        );
        // Popovers always outrank floating sheets.
        assert_eq!(
            resolve_shell_escape_target(false, true, is_overlay(false, ShellLayoutMode::Floating), true),
            ShellEscapeOutcome::DismissModelPopover
        );
    }

    #[test]
    fn switching_layout_in_place_retains_session_draft_open_states_and_controls() {
        let now = Instant::now();
        let mut lab = MotionLab::new(true);
        assert_eq!(lab.layout_mode, ShellLayoutMode::Current);

        lab.switch_shell_session(2, Some("draft-0".into()), now, false);
        lab.set_active_session_draft("draft-2".into(), now, false);
        lab.toggle_demo_mic();
        lab.right_panel
            .open_tab(RightPanelTab::Terminal, now, ShellMotionMode::Fluid, false);
        assert!(lab.sidebar_open);
        assert!(lab.right_panel.open);

        // Switch to Floating on wide viewport: everything retained in place.
        lab.set_layout_mode(ShellLayoutMode::Floating, 1160.0, now, false);
        assert_eq!(lab.layout_mode, ShellLayoutMode::Floating);
        assert_eq!(lab.active_session, 2);
        assert_eq!(lab.active_session_draft(), "draft-2");
        assert_eq!(lab.session_draft(0), "draft-0");
        assert!(lab.demo_mic_active);
        assert!(lab.sidebar_open);
        assert!(lab.right_panel.open);
        assert_eq!(lab.right_panel.active_tab, RightPanelTab::Terminal);

        // Resize to narrow with both open: reconciles overlap cleanly keeping preferred pane.
        lab.last_opened_pane = FloatingPaneSide::RightPanel;
        assert!(lab.reconcile_narrow_pane_overlap(620.0, now, false));
        assert!(!lab.sidebar_open);
        assert!(lab.right_panel.open);

        // Opening sidebar via toggle on narrow closes right panel.
        lab.last_viewport_w.set(620.0);
        lab.toggle_sidebar(now + Duration::from_millis(50), false);
        assert!(lab.sidebar_open);
        assert!(!lab.right_panel.open);

        // Switching back to Current retains active session, draft, and controls.
        lab.set_layout_mode(ShellLayoutMode::Current, 1160.0, now + Duration::from_millis(80), false);
        assert_eq!(lab.layout_mode, ShellLayoutMode::Current);
        assert_eq!(lab.active_session, 2);
        assert_eq!(lab.active_session_draft(), "draft-2");
        assert!(lab.demo_mic_active);
    }

    #[test]
    fn floating_shadows_scale_with_progress_and_adapt_to_theme() {
        let dark = OledPalette::from_appearance(&AppearanceSettings {
            theme: SurfaceTheme::AmoledPureBlack,
            ..Default::default()
        });
        let light = OledPalette::from_appearance(&AppearanceSettings {
            theme: SurfaceTheme::PaperLight,
            ..Default::default()
        });
        assert!(floating_sheet_shadows(&dark, FloatingPaneSide::Sidebar, 0.0).is_empty());
        let dark_mid = floating_sheet_shadows(&dark, FloatingPaneSide::Sidebar, 0.5);
        let dark_full = floating_sheet_shadows(&dark, FloatingPaneSide::Sidebar, 1.0);
        let light_full = floating_sheet_shadows(&light, FloatingPaneSide::RightPanel, 1.0);
        assert_eq!(dark_mid.len(), 2);
        assert_eq!(dark_full.len(), 2);
        assert_eq!(light_full.len(), 2);
        assert!(dark_full[0].color.a > dark_mid[0].color.a);
        assert!(dark_full[0].color.a > light_full[0].color.a);
    }

    #[test]
    fn top_bar_density_compacts_progressively_on_narrow_widths() {
        let wide = compute_top_bar_density(1160.0);
        assert!(!wide.compact_layout_labels);
        assert!(!wide.compact_refresh_labels);
        assert!(!wide.compact_exit_label);
        assert!(!wide.icon_only_exit);
        assert!(wide.show_title);
        assert!(wide.show_branch_badge);
        assert!(wide.show_reduced_badge);

        let mid = compute_top_bar_density(900.0);
        assert!(!mid.compact_layout_labels);
        assert!(mid.show_title);
        assert!(!mid.show_branch_badge);
        assert!(mid.compact_exit_label);
        assert!(!mid.icon_only_exit);

        let tight = compute_top_bar_density(650.0);
        assert!(!tight.compact_layout_labels);
        assert!(!tight.show_title);
        assert!(!tight.show_branch_badge);
        assert!(tight.compact_refresh_labels);
        assert!(tight.compact_exit_label);
        assert!(tight.icon_only_exit);

        let ultra_narrow = compute_top_bar_density(560.0);
        assert!(ultra_narrow.compact_layout_labels);
        assert!(!ultra_narrow.show_title);
        assert!(ultra_narrow.icon_only_exit);
    }
}
