use crate::config::UiDensity;

pub const DEFAULT_LEFT_WIDTH_PX: f32 = 246.0;
pub const DEFAULT_RIGHT_WIDTH_PX: f32 = 244.0;
pub const MIN_LEFT_WIDTH_PX: f32 = 176.0;
pub const MAX_LEFT_WIDTH_PX: f32 = 360.0;
pub const MIN_RIGHT_WIDTH_PX: f32 = 180.0;
pub const MAX_RIGHT_WIDTH_PX: f32 = 360.0;
pub const MIN_CENTER_WIDTH_PX: f32 = 420.0;
pub const DIVIDER_WIDTH_PX: f32 = 6.0;
pub const WIDTH_STEP_PX: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DividerSide {
    Left,
    Right,
}

impl DividerSide {
    pub fn label(self) -> &'static str {
        match self {
            DividerSide::Left => "Sessions",
            DividerSide::Right => "Inspector",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveDividerDrag {
    pub side: DividerSide,
    pub start_x: f32,
    pub start_width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectiveLayoutWidths {
    pub left_px: f32,
    pub right_px: f32,
    pub center_px: f32,
    pub clamped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutDensityMetrics {
    pub toolbar_px: f32,
    pub toolbar_py: f32,
    pub toolbar_gap: f32,
    pub pane_px: f32,
    pub pane_py: f32,
    pub pane_gap: f32,
    pub session_row_px: f32,
    pub session_row_py: f32,
    pub session_group_gap: f32,
    pub session_item_gap: f32,
    pub inspector_card_px: f32,
    pub inspector_card_py: f32,
    pub inspector_row_gap: f32,
    pub transcript_px: f32,
    pub transcript_py: f32,
    pub transcript_gap: f32,
    pub msg_card_px: f32,
    pub msg_card_py: f32,
    pub composer_outer_px: f32,
    pub composer_outer_pt: f32,
    pub composer_outer_pb: f32,
    pub composer_input_px: f32,
    pub composer_input_pt: f32,
    pub composer_input_pb: f32,
    pub composer_min_h: f32,
    pub composer_bar_py: f32,
}

impl LayoutDensityMetrics {
    pub fn for_density(density: UiDensity) -> Self {
        match density {
            UiDensity::Compact => Self {
                toolbar_px: 10.0,
                toolbar_py: 5.0,
                toolbar_gap: 6.0,
                pane_px: 10.0,
                pane_py: 8.0,
                pane_gap: 6.0,
                session_row_px: 8.0,
                session_row_py: 5.0,
                session_group_gap: 8.0,
                session_item_gap: 2.0,
                inspector_card_px: 9.0,
                inspector_card_py: 7.0,
                inspector_row_gap: 5.0,
                transcript_px: 12.0,
                transcript_py: 10.0,
                transcript_gap: 8.0,
                msg_card_px: 10.0,
                msg_card_py: 8.0,
                composer_outer_px: 12.0,
                composer_outer_pt: 4.0,
                composer_outer_pb: 10.0,
                composer_input_px: 10.0,
                composer_input_pt: 6.0,
                composer_input_pb: 4.0,
                composer_min_h: 46.0,
                composer_bar_py: 5.0,
            },
            UiDensity::Default => Self {
                toolbar_px: 12.0,
                toolbar_py: 6.5,
                toolbar_gap: 8.0,
                pane_px: 12.0,
                pane_py: 10.0,
                pane_gap: 10.0,
                session_row_px: 10.0,
                session_row_py: 7.5,
                session_group_gap: 12.0,
                session_item_gap: 4.0,
                inspector_card_px: 11.0,
                inspector_card_py: 9.5,
                inspector_row_gap: 7.5,
                transcript_px: 16.0,
                transcript_py: 14.0,
                transcript_gap: 12.0,
                msg_card_px: 12.0,
                msg_card_py: 10.0,
                composer_outer_px: 16.0,
                composer_outer_pt: 6.0,
                composer_outer_pb: 14.0,
                composer_input_px: 12.0,
                composer_input_pt: 8.0,
                composer_input_pb: 6.0,
                composer_min_h: 52.0,
                composer_bar_py: 6.0,
            },
            UiDensity::Relaxed => Self {
                toolbar_px: 16.0,
                toolbar_py: 8.5,
                toolbar_gap: 10.0,
                pane_px: 15.0,
                pane_py: 14.0,
                pane_gap: 14.0,
                session_row_px: 12.0,
                session_row_py: 10.5,
                session_group_gap: 16.0,
                session_item_gap: 6.0,
                inspector_card_px: 14.0,
                inspector_card_py: 12.0,
                inspector_row_gap: 10.0,
                transcript_px: 22.0,
                transcript_py: 20.0,
                transcript_gap: 18.0,
                msg_card_px: 15.0,
                msg_card_py: 13.0,
                composer_outer_px: 22.0,
                composer_outer_pt: 10.0,
                composer_outer_pb: 18.0,
                composer_input_px: 14.0,
                composer_input_pt: 11.0,
                composer_input_pb: 9.0,
                composer_min_h: 62.0,
                composer_bar_py: 8.0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleSession {
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub time_label: &'static str,
    pub project: &'static str,
    pub branch: &'static str,
}

pub const SAMPLE_SESSION_GROUPS: [&str; 3] = ["Today", "Yesterday", "Earlier this week"];

pub const SAMPLE_SESSIONS: [SampleSession; 5] = [
    SampleSession {
        id: "webhook-retry",
        group: "Today",
        title: "Webhook retry timeout cap",
        time_label: "10:14",
        project: "mu-demo/webhook-worker",
        branch: "feat/webhook-retry",
    },
    SampleSession {
        id: "layout-studio",
        group: "Today",
        title: "Resizable 3-pane layout",
        time_label: "09:42",
        project: "mu-demo/ui-playground",
        branch: "feat/ui-playground",
    },
    SampleSession {
        id: "paper-contrast",
        group: "Yesterday",
        title: "Paper theme focus contrast",
        time_label: "18:20",
        project: "mu-demo/ui-playground",
        branch: "fix/paper-contrast",
    },
    SampleSession {
        id: "diff-gutters",
        group: "Yesterday",
        title: "Inline diff gutter alignment",
        time_label: "14:05",
        project: "mu-demo/ui-playground",
        branch: "feat/ui-playground",
    },
    SampleSession {
        id: "motion-policy",
        group: "Earlier this week",
        title: "Reduced motion discrete steps",
        time_label: "Mon",
        project: "mu-demo/motion-core",
        branch: "feat/motion-policy",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionFilter {
    #[default]
    All,
    Pinned,
}

impl SessionFilter {
    pub fn all() -> [SessionFilter; 2] {
        [SessionFilter::All, SessionFilter::Pinned]
    }

    pub fn label(self) -> &'static str {
        match self {
            SessionFilter::All => "All",
            SessionFilter::Pinned => "Pinned",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSection {
    pub heading: &'static str,
    pub is_pinned_group: bool,
    pub sessions: Vec<&'static SampleSession>,
}

#[derive(Debug, Clone)]
pub struct LayoutState {
    pub left_visible: bool,
    pub right_visible: bool,
    pub preferred_left_px: f32,
    pub preferred_right_px: f32,
    pub density: UiDensity,
    pub focus_mode: bool,
    pub pre_focus_visibility: Option<(bool, bool)>,
    pub active_drag: Option<ActiveDividerDrag>,
    pub selected_session_id: &'static str,
    pub pinned_session_ids: Vec<&'static str>,
    pub session_filter: SessionFilter,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self {
            left_visible: true,
            right_visible: true,
            preferred_left_px: DEFAULT_LEFT_WIDTH_PX,
            preferred_right_px: DEFAULT_RIGHT_WIDTH_PX,
            density: UiDensity::Compact,
            focus_mode: false,
            pre_focus_visibility: None,
            active_drag: None,
            selected_session_id: SAMPLE_SESSIONS[0].id,
            pinned_session_ids: Vec::new(),
            session_filter: SessionFilter::All,
        }
    }
}

impl LayoutState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn density_metrics(&self) -> LayoutDensityMetrics {
        LayoutDensityMetrics::for_density(self.density)
    }

    pub fn selected_session(&self) -> &'static SampleSession {
        SAMPLE_SESSIONS
            .iter()
            .find(|s| s.id == self.selected_session_id)
            .unwrap_or(&SAMPLE_SESSIONS[0])
    }

    pub fn select_session(&mut self, id: &'static str) -> bool {
        if SAMPLE_SESSIONS.iter().any(|s| s.id == id) && self.selected_session_id != id {
            self.selected_session_id = id;
            true
        } else {
            false
        }
    }

    pub fn is_session_pinned(&self, id: &str) -> bool {
        self.pinned_session_ids.contains(&id)
    }

    pub fn pinned_count(&self) -> usize {
        SAMPLE_SESSIONS
            .iter()
            .filter(|s| self.is_session_pinned(s.id))
            .count()
    }

    pub fn toggle_pin_session(&mut self, id: &'static str) -> Option<bool> {
        if !SAMPLE_SESSIONS.iter().any(|s| s.id == id) {
            return None;
        }
        if let Some(pos) = self.pinned_session_ids.iter().position(|&p| p == id) {
            self.pinned_session_ids.remove(pos);
            Some(false)
        } else {
            self.pinned_session_ids.push(id);
            Some(true)
        }
    }

    pub fn set_session_filter(&mut self, filter: SessionFilter) -> bool {
        if self.session_filter == filter {
            return false;
        }
        self.session_filter = filter;
        true
    }

    /// Returns ordered, deduplicated session sections for the Sessions rail.
    /// Pinned sessions always appear in a top "Pinned" section in stable `SAMPLE_SESSIONS` order,
    /// and date groups omit pinned sessions as well as any heading that would be empty.
    pub fn visible_session_sections(&self) -> Vec<SessionSection> {
        let pinned: Vec<&'static SampleSession> = SAMPLE_SESSIONS
            .iter()
            .filter(|s| self.is_session_pinned(s.id))
            .collect();

        let mut sections = Vec::new();
        if !pinned.is_empty() {
            sections.push(SessionSection {
                heading: "Pinned",
                is_pinned_group: true,
                sessions: pinned,
            });
        }

        if self.session_filter == SessionFilter::Pinned {
            return sections;
        }

        for group_name in SAMPLE_SESSION_GROUPS {
            let group_items: Vec<&'static SampleSession> = SAMPLE_SESSIONS
                .iter()
                .filter(|s| s.group == group_name && !self.is_session_pinned(s.id))
                .collect();
            if !group_items.is_empty() {
                sections.push(SessionSection {
                    heading: group_name,
                    is_pinned_group: false,
                    sessions: group_items,
                });
            }
        }

        sections
    }

    pub fn set_density(&mut self, density: UiDensity) -> bool {
        if self.density == density {
            return false;
        }
        self.density = density;
        true
    }

    pub fn toggle_left(&mut self) {
        self.end_drag();
        if self.focus_mode {
            self.focus_mode = false;
            self.pre_focus_visibility = None;
            self.left_visible = true;
            self.right_visible = false;
        } else {
            self.left_visible = !self.left_visible;
        }
    }

    pub fn toggle_right(&mut self) {
        self.end_drag();
        if self.focus_mode {
            self.focus_mode = false;
            self.pre_focus_visibility = None;
            self.left_visible = false;
            self.right_visible = true;
        } else {
            self.right_visible = !self.right_visible;
        }
    }

    pub fn toggle_focus(&mut self) {
        self.end_drag();
        if self.focus_mode {
            self.exit_focus();
        } else {
            self.pre_focus_visibility = Some((self.left_visible, self.right_visible));
            self.focus_mode = true;
            self.left_visible = false;
            self.right_visible = false;
        }
    }

    pub fn exit_focus(&mut self) -> bool {
        if !self.focus_mode {
            return false;
        }
        self.end_drag();
        self.focus_mode = false;
        let (left, right) = self.pre_focus_visibility.take().unwrap_or((true, true));
        self.left_visible = left;
        self.right_visible = right;
        true
    }

    pub fn restore_layout(&mut self) {
        let pinned_session_ids = std::mem::take(&mut self.pinned_session_ids);
        let session_filter = self.session_filter;
        *self = Self {
            pinned_session_ids,
            session_filter,
            ..Self::default()
        };
    }

    pub fn active_divider_count(&self) -> usize {
        usize::from(self.left_visible) + usize::from(self.right_visible)
    }

    pub fn effective_widths(&self, viewport_width: f32) -> EffectiveLayoutWidths {
        let viewport = viewport_width.max(0.0);
        let dividers_w = self.active_divider_count() as f32 * DIVIDER_WIDTH_PX;
        let available_for_sides = (viewport - MIN_CENTER_WIDTH_PX - dividers_w).max(0.0);

        match (self.left_visible, self.right_visible) {
            (false, false) => EffectiveLayoutWidths {
                left_px: 0.0,
                right_px: 0.0,
                center_px: viewport,
                clamped: false,
            },
            (true, false) => {
                let pref = self
                    .preferred_left_px
                    .clamp(MIN_LEFT_WIDTH_PX, MAX_LEFT_WIDTH_PX);
                let eff = pref.min(available_for_sides).round();
                let clamped = (eff - pref.round()).abs() >= 1.0;
                let center = (viewport - dividers_w - eff).max(0.0);
                EffectiveLayoutWidths {
                    left_px: eff,
                    right_px: 0.0,
                    center_px: center,
                    clamped,
                }
            }
            (false, true) => {
                let pref = self
                    .preferred_right_px
                    .clamp(MIN_RIGHT_WIDTH_PX, MAX_RIGHT_WIDTH_PX);
                let eff = pref.min(available_for_sides).round();
                let clamped = (eff - pref.round()).abs() >= 1.0;
                let center = (viewport - dividers_w - eff).max(0.0);
                EffectiveLayoutWidths {
                    left_px: 0.0,
                    right_px: eff,
                    center_px: center,
                    clamped,
                }
            }
            (true, true) => {
                let pref_l = self
                    .preferred_left_px
                    .clamp(MIN_LEFT_WIDTH_PX, MAX_LEFT_WIDTH_PX);
                let pref_r = self
                    .preferred_right_px
                    .clamp(MIN_RIGHT_WIDTH_PX, MAX_RIGHT_WIDTH_PX);
                let pref_sum = pref_l + pref_r;

                let (eff_l, eff_r, clamped) = if pref_sum <= available_for_sides {
                    (pref_l.round(), pref_r.round(), false)
                } else if available_for_sides <= 0.0 {
                    (0.0, 0.0, true)
                } else {
                    let ratio_l = pref_l / pref_sum;
                    let mut l = (available_for_sides * ratio_l).floor();
                    let mut r = (available_for_sides - l).floor();
                    // Keep both panes balanced above their minimums whenever total budget permits.
                    let min_sum = MIN_LEFT_WIDTH_PX + MIN_RIGHT_WIDTH_PX;
                    if available_for_sides >= min_sum {
                        if l < MIN_LEFT_WIDTH_PX {
                            l = MIN_LEFT_WIDTH_PX;
                            r = (available_for_sides - l).max(MIN_RIGHT_WIDTH_PX);
                        } else if r < MIN_RIGHT_WIDTH_PX {
                            r = MIN_RIGHT_WIDTH_PX;
                            l = (available_for_sides - r).max(MIN_LEFT_WIDTH_PX);
                        }
                    }
                    (l, r, true)
                };

                let center = (viewport - dividers_w - eff_l - eff_r).max(0.0);
                EffectiveLayoutWidths {
                    left_px: eff_l,
                    right_px: eff_r,
                    center_px: center,
                    clamped,
                }
            }
        }
    }

    pub fn max_preferred_for_viewport(&self, side: DividerSide, viewport_width: f32) -> f32 {
        let dividers_w = self.active_divider_count() as f32 * DIVIDER_WIDTH_PX;
        let available_for_sides = (viewport_width - MIN_CENTER_WIDTH_PX - dividers_w).max(0.0);
        match side {
            DividerSide::Left => {
                let other_min = if self.right_visible {
                    MIN_RIGHT_WIDTH_PX.min(available_for_sides * 0.5)
                } else {
                    0.0
                };
                (available_for_sides - other_min).clamp(MIN_LEFT_WIDTH_PX, MAX_LEFT_WIDTH_PX)
            }
            DividerSide::Right => {
                let other_min = if self.left_visible {
                    MIN_LEFT_WIDTH_PX.min(available_for_sides * 0.5)
                } else {
                    0.0
                };
                (available_for_sides - other_min).clamp(MIN_RIGHT_WIDTH_PX, MAX_RIGHT_WIDTH_PX)
            }
        }
    }

    pub fn step_width(&mut self, side: DividerSide, delta_px: f32, viewport_width: f32) -> bool {
        self.end_drag();
        let eff = self.effective_widths(viewport_width);
        let max_w = self.max_preferred_for_viewport(side, viewport_width);
        match side {
            DividerSide::Left => {
                if !self.left_visible {
                    return false;
                }
                let base = eff.left_px;
                let next = (base + delta_px)
                    .clamp(MIN_LEFT_WIDTH_PX, max_w)
                    .round();
                if (next - self.preferred_left_px).abs() < 0.5 {
                    return false;
                }
                self.preferred_left_px = next;
                true
            }
            DividerSide::Right => {
                if !self.right_visible {
                    return false;
                }
                let base = eff.right_px;
                let next = (base + delta_px)
                    .clamp(MIN_RIGHT_WIDTH_PX, max_w)
                    .round();
                if (next - self.preferred_right_px).abs() < 0.5 {
                    return false;
                }
                self.preferred_right_px = next;
                true
            }
        }
    }

    pub fn begin_drag(&mut self, side: DividerSide, start_x: f32, viewport_width: f32) {
        let eff = self.effective_widths(viewport_width);
        let start_width = match side {
            DividerSide::Left => eff.left_px,
            DividerSide::Right => eff.right_px,
        };
        self.active_drag = Some(ActiveDividerDrag {
            side,
            start_x,
            start_width,
        });
    }

    pub fn update_drag(&mut self, current_x: f32, viewport_width: f32) -> bool {
        let Some(drag) = self.active_drag else {
            return false;
        };
        let max_w = self.max_preferred_for_viewport(drag.side, viewport_width);
        match drag.side {
            DividerSide::Left => {
                let next = (drag.start_width + (current_x - drag.start_x))
                    .clamp(MIN_LEFT_WIDTH_PX, max_w)
                    .round();
                if (next - self.preferred_left_px).abs() < 0.5 {
                    return false;
                }
                self.preferred_left_px = next;
                true
            }
            DividerSide::Right => {
                let next = (drag.start_width + (drag.start_x - current_x))
                    .clamp(MIN_RIGHT_WIDTH_PX, max_w)
                    .round();
                if (next - self.preferred_right_px).abs() < 0.5 {
                    return false;
                }
                self.preferred_right_px = next;
                true
            }
        }
    }

    pub fn end_drag(&mut self) -> bool {
        self.active_drag.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_start_compact_with_both_sides_at_expected_widths() {
        let layout = LayoutState::new();
        assert_eq!(layout.density, UiDensity::Compact);
        assert!(layout.left_visible);
        assert!(layout.right_visible);
        assert!(!layout.focus_mode);
        assert!(layout.active_drag.is_none());

        let eff = layout.effective_widths(1160.0);
        assert_eq!(eff.left_px, DEFAULT_LEFT_WIDTH_PX);
        assert_eq!(eff.right_px, DEFAULT_RIGHT_WIDTH_PX);
        assert!(!eff.clamped);
        assert!(eff.center_px >= 650.0);
    }

    #[test]
    fn narrow_viewport_clamps_to_preserve_centered_composer_and_restores_on_grow() {
        let mut layout = LayoutState::new();
        layout.preferred_left_px = 300.0;
        layout.preferred_right_px = 280.0;

        // Narrow 860px viewport must preserve MIN_CENTER_WIDTH_PX.
        let narrow = layout.effective_widths(860.0);
        assert!(narrow.clamped);
        assert!(
            narrow.center_px >= MIN_CENTER_WIDTH_PX,
            "center width {} must be >= {}",
            narrow.center_px,
            MIN_CENTER_WIDTH_PX
        );
        assert!(narrow.left_px >= MIN_LEFT_WIDTH_PX);
        assert!(narrow.right_px >= MIN_RIGHT_WIDTH_PX);
        assert!(narrow.left_px < 300.0);
        assert!(narrow.right_px < 280.0);

        // Growing back restores the user's preferred widths automatically.
        let wide = layout.effective_widths(1200.0);
        assert!(!wide.clamped);
        assert_eq!(wide.left_px, 300.0);
        assert_eq!(wide.right_px, 280.0);
    }

    #[test]
    fn drag_and_step_resize_clamp_safely_and_never_stick() {
        let mut layout = LayoutState::new();
        layout.begin_drag(DividerSide::Left, 246.0, 1160.0);
        assert!(layout.active_drag.is_some());
        assert!(layout.update_drag(310.0, 1160.0));
        assert_eq!(layout.preferred_left_px, 310.0);

        // Attempting to drag past MAX_LEFT_WIDTH_PX clamps cleanly.
        assert!(layout.update_drag(900.0, 1160.0));
        assert_eq!(layout.preferred_left_px, MAX_LEFT_WIDTH_PX);

        assert!(layout.end_drag());
        assert!(layout.active_drag.is_none());
        // Further updates after drag end are ignored.
        assert!(!layout.update_drag(200.0, 1160.0));
        assert_eq!(layout.preferred_left_px, MAX_LEFT_WIDTH_PX);

        // Right divider drags leftward to widen.
        layout.begin_drag(DividerSide::Right, 900.0, 1160.0);
        assert!(layout.update_drag(860.0, 1160.0));
        assert_eq!(layout.preferred_right_px, DEFAULT_RIGHT_WIDTH_PX + 40.0);
        assert!(layout.end_drag());

        // +/- step alternative adjusts width cleanly.
        let before = layout.preferred_left_px;
        assert!(layout.step_width(DividerSide::Left, -WIDTH_STEP_PX, 1160.0));
        assert_eq!(layout.preferred_left_px, before - WIDTH_STEP_PX);
    }

    #[test]
    fn focus_mode_hides_both_sides_and_restores_previous_visibility_widths_and_density() {
        let mut layout = LayoutState::new();
        layout.set_density(UiDensity::Relaxed);
        layout.preferred_left_px = 290.0;
        layout.preferred_right_px = 270.0;
        layout.toggle_right(); // Hide right before entering focus.
        assert!(layout.left_visible);
        assert!(!layout.right_visible);

        layout.toggle_focus();
        assert!(layout.focus_mode);
        assert!(!layout.left_visible);
        assert!(!layout.right_visible);
        assert_eq!(layout.density, UiDensity::Relaxed);

        let focused_eff = layout.effective_widths(1160.0);
        assert_eq!(focused_eff.left_px, 0.0);
        assert_eq!(focused_eff.right_px, 0.0);
        assert_eq!(focused_eff.center_px, 1160.0);

        assert!(layout.exit_focus());
        assert!(!layout.focus_mode);
        assert!(layout.left_visible);
        assert!(!layout.right_visible);
        assert_eq!(layout.preferred_left_px, 290.0);
        assert_eq!(layout.preferred_right_px, 270.0);
        assert_eq!(layout.density, UiDensity::Relaxed);
    }

    #[test]
    fn restore_layout_resets_layout_only_to_compact_defaults() {
        let mut layout = LayoutState::new();
        layout.set_density(UiDensity::Relaxed);
        layout.preferred_left_px = 320.0;
        layout.preferred_right_px = 310.0;
        layout.toggle_focus();
        layout.select_session("paper-contrast");

        layout.restore_layout();

        assert_eq!(layout.density, UiDensity::Compact);
        assert!(layout.left_visible);
        assert!(layout.right_visible);
        assert!(!layout.focus_mode);
        assert_eq!(layout.preferred_left_px, DEFAULT_LEFT_WIDTH_PX);
        assert_eq!(layout.preferred_right_px, DEFAULT_RIGHT_WIDTH_PX);
        assert_eq!(layout.selected_session_id, SAMPLE_SESSIONS[0].id);
    }

    #[test]
    fn density_metrics_scale_spacing_monotonically_from_compact_to_relaxed() {
        let compact = LayoutDensityMetrics::for_density(UiDensity::Compact);
        let default = LayoutDensityMetrics::for_density(UiDensity::Default);
        let relaxed = LayoutDensityMetrics::for_density(UiDensity::Relaxed);

        assert!(compact.session_row_py < default.session_row_py);
        assert!(default.session_row_py < relaxed.session_row_py);
        assert!(compact.transcript_gap < default.transcript_gap);
        assert!(default.transcript_gap < relaxed.transcript_gap);
        assert!(compact.composer_outer_px < default.composer_outer_px);
        assert!(default.composer_outer_px < relaxed.composer_outer_px);
        assert!(compact.inspector_card_py < default.inspector_card_py);
        assert!(default.inspector_card_py < relaxed.inspector_card_py);
    }

    #[test]
    fn pin_unpin_creates_top_pinned_group_with_stable_order_and_no_duplicates() {
        let mut layout = LayoutState::new();
        assert_eq!(layout.pinned_count(), 0);
        assert_eq!(layout.session_filter, SessionFilter::All);
        assert_eq!(layout.toggle_pin_session("unknown-session"), None);

        // Pin out of canonical order; Pinned group stays in stable SAMPLE_SESSIONS order.
        assert_eq!(layout.toggle_pin_session("motion-policy"), Some(true));
        assert_eq!(layout.toggle_pin_session("webhook-retry"), Some(true));
        assert_eq!(layout.pinned_count(), 2);

        let sections = layout.visible_session_sections();
        assert_eq!(sections[0].heading, "Pinned");
        assert!(sections[0].is_pinned_group);
        let pinned_ids: Vec<&str> = sections[0].sessions.iter().map(|s| s.id).collect();
        assert_eq!(pinned_ids, vec!["webhook-retry", "motion-policy"]);

        // "Earlier this week" had only motion-policy, so its empty heading must be omitted.
        let headings: Vec<&str> = sections.iter().map(|s| s.heading).collect();
        assert_eq!(headings, vec!["Pinned", "Today", "Yesterday"]);

        // Total visible sessions across all sections equals SAMPLE_SESSIONS.len() with zero duplicates.
        let mut seen = Vec::new();
        for section in &sections {
            for session in &section.sessions {
                assert!(
                    !seen.contains(&session.id),
                    "duplicate session row: {}",
                    session.id
                );
                seen.push(session.id);
            }
        }
        assert_eq!(seen.len(), SAMPLE_SESSIONS.len());

        // Unpinning returns session to its date group and restores heading.
        assert_eq!(layout.toggle_pin_session("motion-policy"), Some(false));
        assert_eq!(layout.pinned_count(), 1);
        let after_unpin: Vec<&str> = layout
            .visible_session_sections()
            .iter()
            .map(|s| s.heading)
            .collect();
        assert_eq!(
            after_unpin,
            vec!["Pinned", "Today", "Yesterday", "Earlier this week"]
        );

        // Unpinning the last session removes the Pinned group cleanly.
        assert_eq!(layout.toggle_pin_session("webhook-retry"), Some(false));
        assert_eq!(layout.pinned_count(), 0);
        let all_unpinned: Vec<&str> = layout
            .visible_session_sections()
            .iter()
            .map(|s| s.heading)
            .collect();
        assert_eq!(all_unpinned, vec!["Today", "Yesterday", "Earlier this week"]);
    }

    #[test]
    fn pinning_all_sessions_in_a_group_or_rail_omits_empty_date_headings() {
        let mut layout = LayoutState::new();
        assert_eq!(layout.toggle_pin_session("webhook-retry"), Some(true));
        assert_eq!(layout.toggle_pin_session("layout-studio"), Some(true));

        let headings: Vec<&str> = layout
            .visible_session_sections()
            .iter()
            .map(|s| s.heading)
            .collect();
        assert_eq!(headings, vec!["Pinned", "Yesterday", "Earlier this week"]);

        for s in SAMPLE_SESSIONS {
            if !layout.is_session_pinned(s.id) {
                assert_eq!(layout.toggle_pin_session(s.id), Some(true));
            }
        }
        let sections = layout.visible_session_sections();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].heading, "Pinned");
        assert_eq!(sections[0].sessions.len(), SAMPLE_SESSIONS.len());
    }

    #[test]
    fn pinned_filter_preserves_selection_and_handles_empty_state() {
        let mut layout = LayoutState::new();
        assert!(layout.select_session("paper-contrast"));
        assert_eq!(layout.selected_session().id, "paper-contrast");

        // Switching to Pinned with nothing pinned yields empty sections but preserves selection.
        assert!(layout.set_session_filter(SessionFilter::Pinned));
        assert!(!layout.set_session_filter(SessionFilter::Pinned));
        assert!(layout.visible_session_sections().is_empty());
        assert_eq!(layout.selected_session_id, "paper-contrast");

        // Pinning a different session does not alter selection.
        assert_eq!(layout.toggle_pin_session("layout-studio"), Some(true));
        assert_eq!(layout.selected_session_id, "paper-contrast");
        let sections = layout.visible_session_sections();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].heading, "Pinned");
        assert_eq!(sections[0].sessions.len(), 1);
        assert_eq!(sections[0].sessions[0].id, "layout-studio");

        // Returning to All keeps the preserved selection intact.
        assert!(layout.set_session_filter(SessionFilter::All));
        assert_eq!(layout.selected_session_id, "paper-contrast");
    }

    #[test]
    fn pin_state_survives_focus_pane_toggles_and_restore_layout_but_clears_on_default_reset() {
        let mut layout = LayoutState::new();
        assert_eq!(layout.toggle_pin_session("diff-gutters"), Some(true));
        assert_eq!(layout.toggle_pin_session("webhook-retry"), Some(true));
        assert!(layout.set_session_filter(SessionFilter::Pinned));

        // Pane hide/show keeps pins intact.
        layout.toggle_left();
        layout.toggle_left();
        layout.toggle_right();
        layout.toggle_right();
        assert!(layout.is_session_pinned("diff-gutters"));
        assert!(layout.is_session_pinned("webhook-retry"));
        assert_eq!(layout.session_filter, SessionFilter::Pinned);

        // Focus mode entry/exit keeps pins intact.
        layout.toggle_focus();
        assert!(layout.focus_mode);
        assert!(layout.exit_focus());
        assert!(layout.is_session_pinned("diff-gutters"));
        assert!(layout.is_session_pinned("webhook-retry"));
        assert_eq!(layout.session_filter, SessionFilter::Pinned);

        // Local Restore layout resets geometry/density/selection but preserves pins and filter.
        layout.set_density(UiDensity::Relaxed);
        layout.preferred_left_px = 320.0;
        layout.select_session("paper-contrast");
        layout.restore_layout();
        assert_eq!(layout.density, UiDensity::Compact);
        assert_eq!(layout.preferred_left_px, DEFAULT_LEFT_WIDTH_PX);
        assert_eq!(layout.selected_session_id, SAMPLE_SESSIONS[0].id);
        assert!(layout.is_session_pinned("diff-gutters"));
        assert!(layout.is_session_pinned("webhook-retry"));
        assert_eq!(layout.pinned_count(), 2);
        assert_eq!(layout.session_filter, SessionFilter::Pinned);

        // Global Reset constructs a fresh LayoutState::new() / default(), clearing pins and filter.
        let reset = LayoutState::new();
        assert_eq!(reset.pinned_count(), 0);
        assert_eq!(reset.session_filter, SessionFilter::All);
    }
}
