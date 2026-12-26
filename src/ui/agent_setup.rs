//! Pure state, filtering, keyboard routing, reorder, and geometry logic for the compact
//! Agent Setup popover.
//!
//! Layout is identical across all animation feels; only inner transition tracks animate when
//! `motion.is_fluid_family() && !motion.is_reduced()`, snapping with zero idle
//! frames on Instant or reduced motion.

use std::time::Instant;

use gpui_kit::Keystroke;

#[cfg(test)]
use crate::config::AnimationFeel;
use crate::model::{
    AgentNode, EffortLevel, HandoffTrigger, ModelSpec, Provider, RoleCategory, RolePreset,
    SandboxMode,
};
use crate::provider_catalog::filter_picker_models;
use crate::ui::motion::{MotionSpec, fluid_overlay_ease};

pub const AGENT_SETUP_TARGET_WIDTH_PX: f32 = 440.0;
pub const AGENT_SETUP_MIN_WIDTH_PX: f32 = 276.0;
pub const AGENT_SETUP_VIEWPORT_MARGIN_PX: f32 = 12.0;

pub const AGENT_SETUP_MIN_WORKERS: u8 = 1;
pub const AGENT_SETUP_MAX_WORKERS: u8 = 8;

pub const AGENT_SETUP_DROPDOWN_OPEN_FLUID_MS: f32 = 140.0;
pub const AGENT_SETUP_DROPDOWN_CLOSE_FLUID_MS: f32 = 105.0;
pub const AGENT_SETUP_OVERFLOW_OPEN_FLUID_MS: f32 = 120.0;
pub const AGENT_SETUP_OVERFLOW_CLOSE_FLUID_MS: f32 = 95.0;
pub const AGENT_SETUP_EFFORT_FLUID_MS: f32 = 140.0;
pub const AGENT_SETUP_ULTRACODE_FLUID_MS: f32 = 120.0;
pub const AGENT_SETUP_ADVANCED_OPEN_FLUID_MS: f32 = 160.0;
pub const AGENT_SETUP_ADVANCED_CLOSE_FLUID_MS: f32 = 120.0;

pub const ROLE_GROUPS: [RoleCategory; 5] = [
    RoleCategory::Decide,
    RoleCategory::Think,
    RoleCategory::Look,
    RoleCategory::Do,
    RoleCategory::Check,
];

/// Returns all built-in role presets grouped in display order: Decide / Think / Look / Do / Check.
/// Each item carries its flat index into `AgentNode::role_presets()`.
pub fn grouped_role_presets() -> Vec<(RoleCategory, Vec<(usize, RolePreset)>)> {
    let presets = AgentNode::role_presets();
    ROLE_GROUPS
        .iter()
        .copied()
        .map(|group| {
            let entries = presets
                .iter()
                .enumerate()
                .filter(|(_, p)| p.category == group)
                .map(|(idx, p)| (idx, p.clone()))
                .collect();
            (group, entries)
        })
        .collect()
}

/// Finds the built-in role preset matching `node.role` (if any), returning its flat index and preset.
pub fn matched_role_preset(node: &AgentNode) -> Option<(usize, RolePreset)> {
    AgentNode::role_presets()
        .into_iter()
        .enumerate()
        .find(|(_, preset)| node.role.eq_ignore_ascii_case(preset.role))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelProviderFilter {
    #[default]
    All,
    Only(Provider),
}

impl ModelProviderFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Only(p) => p.label(),
        }
    }

    pub fn matches(self, provider: Provider) -> bool {
        match self {
            Self::All => true,
            Self::Only(p) => p == provider,
        }
    }

    pub fn as_option(self) -> Option<Provider> {
        match self {
            Self::All => None,
            Self::Only(p) => Some(p),
        }
    }

    pub fn all_options() -> [Self; 5] {
        [
            Self::All,
            Self::Only(Provider::Anthropic),
            Self::Only(Provider::OpenAI),
            Self::Only(Provider::Google),
            Self::Only(Provider::XAi),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPickerEntry {
    Catalog(ModelSpec),
    CustomId { id: String, provider: Provider },
}

impl ModelPickerEntry {
    pub fn provider(&self) -> Provider {
        match self {
            Self::Catalog(spec) => spec.provider,
            Self::CustomId { provider, .. } => *provider,
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Self::Catalog(spec) => &spec.display_name,
            Self::CustomId { id, .. } => id,
        }
    }

    pub fn is_custom(&self) -> bool {
        matches!(self, Self::CustomId { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPickerResult {
    pub entries: Vec<ModelPickerEntry>,
    pub can_toggle_older: bool,
    pub toggle_label: String,
}

/// Filters the model catalog by provider and search query.
/// - When `query` is empty, respects `show_older` via `filter_picker_models` (keeping featured + active
///   models visible when collapsed, with an "All models (N)" / "Show fewer" toggle).
/// - When `query` is non-empty, searches across the entire catalog matching `filter`, and appends a
///   `CustomId` entry whenever the trimmed query does not exact-match any catalog model ID.
pub fn filter_agent_setup_models(
    catalog: &[ModelSpec],
    filter: ModelProviderFilter,
    query: &str,
    active_model_id: &str,
    show_older: bool,
    fallback_provider: Provider,
) -> ModelPickerResult {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        let view = filter_picker_models(catalog, filter.as_option(), active_model_id, show_older);
        return ModelPickerResult {
            entries: view
                .visible
                .into_iter()
                .map(ModelPickerEntry::Catalog)
                .collect(),
            can_toggle_older: view.can_toggle,
            toggle_label: view.toggle_label,
        };
    }

    let needle = trimmed.to_ascii_lowercase();
    let mut entries: Vec<ModelPickerEntry> = catalog
        .iter()
        .filter(|spec| filter.matches(spec.provider))
        .filter(|spec| {
            spec.display_name.to_ascii_lowercase().contains(&needle)
                || spec.cli_model_id.to_ascii_lowercase().contains(&needle)
                || spec.pi_model_id.to_ascii_lowercase().contains(&needle)
                || spec.provider.label().to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .map(ModelPickerEntry::Catalog)
        .collect();

    let exact_match = catalog.iter().any(|spec| spec.matches_id(trimmed));
    if !exact_match {
        let inferred = Provider::infer_from_model_id(trimmed).unwrap_or_else(|| match filter {
            ModelProviderFilter::Only(p) => p,
            ModelProviderFilter::All => ModelSpec::infer_provider(trimmed, fallback_provider),
        });
        entries.push(ModelPickerEntry::CustomId {
            id: trimmed.to_string(),
            provider: inferred,
        });
    }

    ModelPickerResult {
        entries,
        can_toggle_older: false,
        toggle_label: String::new(),
    }
}

/// Returns the effort levels selectable for `model` (production exposes all 5 levels uniformly).
pub fn effort_options_for_model(_model: &ModelSpec) -> [EffortLevel; 5] {
    EffortLevel::all()
}

pub fn effort_index(effort: EffortLevel) -> usize {
    match effort {
        EffortLevel::Low => 0,
        EffortLevel::Medium => 1,
        EffortLevel::High => 2,
        EffortLevel::XHigh => 3,
        EffortLevel::Max => 4,
    }
}

pub fn effort_norm(effort: EffortLevel) -> f32 {
    effort_index(effort) as f32 / 4.0
}

/// Steps `effort` by `delta` (-1 / +1), clamping to `[Low, Max]`.
pub fn step_effort(current: EffortLevel, delta: isize) -> EffortLevel {
    let all = EffortLevel::all();
    let idx = (effort_index(current) as isize + delta).clamp(0, (all.len() - 1) as isize) as usize;
    all[idx]
}

pub fn worker_range_label(min_workers: u8, max_workers: u8) -> String {
    if min_workers == max_workers {
        format!("{min_workers}")
    } else {
        format!("{min_workers}–{max_workers}")
    }
}

pub fn can_step_worker(value: u8, delta: i8) -> bool {
    let next = (value as i16 + delta as i16)
        .clamp(AGENT_SETUP_MIN_WORKERS as i16, AGENT_SETUP_MAX_WORKERS as i16) as u8;
    next != value
}

pub fn sandbox_options() -> [SandboxMode; 3] {
    [
        SandboxMode::MainWorkspace,
        SandboxMode::GitWorktree,
        SandboxMode::ReadOnly,
    ]
}

pub fn sandbox_short_label(mode: SandboxMode) -> &'static str {
    match mode {
        SandboxMode::MainWorkspace => "Main",
        SandboxMode::GitWorktree => "Worktree",
        SandboxMode::ReadOnly => "Read-only",
    }
}

pub fn trigger_options() -> [HandoffTrigger; 4] {
    [
        HandoffTrigger::Entry,
        HandoffTrigger::OnDelegate,
        HandoffTrigger::AutoOnDiff,
        HandoffTrigger::Manual,
    ]
}

pub fn trigger_short_label(trigger: HandoffTrigger) -> &'static str {
    match trigger {
        HandoffTrigger::Entry => "Entry",
        HandoffTrigger::OnDelegate => "On delegate",
        HandoffTrigger::AutoOnDiff => "Auto on diff",
        HandoffTrigger::Manual => "Manual",
    }
}

/// Returns true iff `target_id` can move by `delta` (`-1` earlier, `+1` later) while strictly
/// keeping the lead node pinned at index 0.
pub fn can_move_node(nodes: &[AgentNode], target_id: &str, delta: isize) -> bool {
    if delta == 0 {
        return false;
    }
    let Some(idx) = nodes.iter().position(|n| n.id == target_id) else {
        return false;
    };
    // Index 0 is the lead node and must stay first.
    if idx == 0 {
        return false;
    }
    let target = idx as isize + delta;
    target >= 1 && target < nodes.len() as isize
}

/// Reorders `target_id` by `delta` (`-1` earlier, `+1` later) within `nodes`, keeping index 0
/// (the lead node) fixed at position 0. Returns `true` if a swap occurred.
pub fn reorder_session_node(nodes: &mut [AgentNode], target_id: &str, delta: isize) -> bool {
    if !can_move_node(nodes, target_id, delta) {
        return false;
    }
    let Some(idx) = nodes.iter().position(|n| n.id == target_id) else {
        return false;
    };
    let target = (idx as isize + delta) as usize;
    nodes.swap(idx, target);
    true
}

/// Returns true iff `target_id` may be removed (cannot remove the last remaining node).
pub fn can_remove_node(nodes: &[AgentNode], target_id: &str) -> bool {
    nodes.len() > 1 && nodes.iter().any(|n| n.id == target_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentSetupNestedSurface {
    #[default]
    None,
    OverflowMenu,
    RoleDropdown,
    ModelDropdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSetupEscapeStep {
    NotOpen,
    CloseOverflowMenu,
    CloseRoleDropdown,
    CloseModelDropdown,
    ClosePanel,
}

/// Topmost-first Escape resolution for the Agent Setup panel.
pub fn resolve_agent_setup_escape(
    open: bool,
    nested: AgentSetupNestedSurface,
) -> AgentSetupEscapeStep {
    if !open {
        return AgentSetupEscapeStep::NotOpen;
    }
    match nested {
        AgentSetupNestedSurface::OverflowMenu => AgentSetupEscapeStep::CloseOverflowMenu,
        AgentSetupNestedSurface::RoleDropdown => AgentSetupEscapeStep::CloseRoleDropdown,
        AgentSetupNestedSurface::ModelDropdown => AgentSetupEscapeStep::CloseModelDropdown,
        AgentSetupNestedSurface::None => AgentSetupEscapeStep::ClosePanel,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSetupKeyIntent {
    DismissNested,
    DismissPanel,
    RoleMoveSelection(isize),
    RoleConfirm,
    ModelMoveSelection(isize),
    ModelConfirm,
    Passthrough,
}

/// Routes keystrokes while the Agent Setup panel is open and no higher modal overlay is active.
pub fn route_agent_setup_keystroke(
    ks: &Keystroke,
    modal_overlay_open: bool,
    panel_open: bool,
    nested: AgentSetupNestedSurface,
) -> Option<AgentSetupKeyIntent> {
    if modal_overlay_open || !panel_open {
        return None;
    }
    let mods = ks.modifiers;
    if ks.key.eq_ignore_ascii_case("escape")
        && !mods.control
        && !mods.alt
        && !mods.platform
        && !mods.function
    {
        return match resolve_agent_setup_escape(panel_open, nested) {
            AgentSetupEscapeStep::NotOpen => None,
            AgentSetupEscapeStep::CloseOverflowMenu
            | AgentSetupEscapeStep::CloseRoleDropdown
            | AgentSetupEscapeStep::CloseModelDropdown => Some(AgentSetupKeyIntent::DismissNested),
            AgentSetupEscapeStep::ClosePanel => Some(AgentSetupKeyIntent::DismissPanel),
        };
    }
    let plain_nav = !mods.control && !mods.alt && !mods.platform && !mods.function;
    match nested {
        AgentSetupNestedSurface::RoleDropdown => {
            if plain_nav && ks.key.eq_ignore_ascii_case("up") {
                return Some(AgentSetupKeyIntent::RoleMoveSelection(-1));
            }
            if plain_nav && ks.key.eq_ignore_ascii_case("down") {
                return Some(AgentSetupKeyIntent::RoleMoveSelection(1));
            }
            if plain_nav && !mods.shift && ks.key.eq_ignore_ascii_case("enter") {
                return Some(AgentSetupKeyIntent::RoleConfirm);
            }
        }
        AgentSetupNestedSurface::ModelDropdown => {
            if plain_nav && ks.key.eq_ignore_ascii_case("up") {
                return Some(AgentSetupKeyIntent::ModelMoveSelection(-1));
            }
            if plain_nav && ks.key.eq_ignore_ascii_case("down") {
                return Some(AgentSetupKeyIntent::ModelMoveSelection(1));
            }
            if plain_nav && !mods.shift && ks.key.eq_ignore_ascii_case("enter") {
                return Some(AgentSetupKeyIntent::ModelConfirm);
            }
        }
        AgentSetupNestedSurface::OverflowMenu | AgentSetupNestedSurface::None => {}
    }
    Some(AgentSetupKeyIntent::Passthrough)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AgentSetupGeometry {
    pub width_px: f32,
    pub offset_x_px: f32,
    pub max_popover_h_px: f32,
    pub max_body_h_px: f32,
    pub compact_layout: bool,
    pub centered_fallback: bool,
}

/// Estimates the horizontal left offset (relative to the composer column left edge) of the
/// clicked agent pill in the composer toolbar.
pub fn estimated_node_anchor_x(
    selected_idx: usize,
    node_count: usize,
    compact_chain: bool,
) -> f32 {
    if node_count == 0 || selected_idx == 0 {
        return 12.0;
    }
    let lead_w = 152.0;
    let stride = if compact_chain { 38.0 } else { 126.0 };
    12.0 + lead_w + ((selected_idx - 1) as f32) * stride
}

/// Which stage pills keep their labels so the row stays one line tall: the rest shrink to their
/// logo, idle ones first and from the end. The lead always keeps its label.
pub fn labelled_pills(full: &[f32], icon_px: f32, matters: &[bool], room_px: f32) -> Vec<bool> {
    let mut keep = vec![true; full.len()];
    let mut total: f32 = full.iter().sum();
    let idle = (1..full.len()).rev().filter(|&i| !matters[i]);
    let busy = (1..full.len()).rev().filter(|&i| matters[i]);
    for i in idle.chain(busy) {
        if total <= room_px {
            break;
        }
        keep[i] = false;
        total -= (full[i] - icon_px).max(0.);
    }
    keep
}

/// Computes compact Agent Setup panel dimensions and horizontal offset relative to the composer
/// column left edge:
/// - Target width ~440px, clamped to fit inside the viewport with 12px horizontal margins.
/// - Anchored near `anchor_rel_x` on normal windows, clamped strictly inside the window.
/// - Falls back to centered above the composer on small windows (`viewport_w < 540` or narrow column).
/// - Bounded max height with internal body scroll on short viewports.
pub fn compute_agent_setup_geometry(
    viewport_w: f32,
    viewport_h: f32,
    column_w: f32,
    column_left_x: f32,
    anchor_rel_x: f32,
) -> AgentSetupGeometry {
    let vw = if viewport_w.is_finite() {
        viewport_w.max(320.0)
    } else {
        1160.0
    };
    let vh = if viewport_h.is_finite() {
        viewport_h.max(320.0)
    } else {
        820.0
    };
    let max_fit_w = (vw - 2.0 * AGENT_SETUP_VIEWPORT_MARGIN_PX).max(240.0);
    let width_px = AGENT_SETUP_TARGET_WIDTH_PX
        .min(max_fit_w)
        .max(AGENT_SETUP_MIN_WIDTH_PX.min(max_fit_w));

    let col_w = if column_w.is_finite() && column_w > 0.0 {
        column_w.min(vw)
    } else {
        max_fit_w
    };
    let col_left = if column_left_x.is_finite() {
        column_left_x
    } else {
        ((vw - col_w) * 0.5).max(0.0)
    };

    let centered_fallback = vw < 540.0 || col_w <= width_px + 24.0;
    let desired_abs_left = if centered_fallback {
        col_left + (col_w - width_px) * 0.5
    } else {
        let clamped_rel = if anchor_rel_x.is_finite() {
            anchor_rel_x.clamp(0.0, col_w)
        } else {
            0.0
        };
        col_left + clamped_rel
    };

    let max_abs_left =
        (vw - AGENT_SETUP_VIEWPORT_MARGIN_PX - width_px).max(AGENT_SETUP_VIEWPORT_MARGIN_PX);
    let clamped_abs_left = desired_abs_left
        .min(max_abs_left)
        .max(AGENT_SETUP_VIEWPORT_MARGIN_PX);
    let offset_x_px = clamped_abs_left - col_left;

    let max_popover_h_px = (vh - 196.0).clamp(200.0, 560.0);
    let header_and_footer_h = 84.0;
    let max_body_h_px = (max_popover_h_px - header_and_footer_h).max(116.0);

    AgentSetupGeometry {
        width_px,
        offset_x_px,
        max_popover_h_px,
        max_body_h_px,
        compact_layout: width_px < 372.0,
        centered_fallback,
    }
}

/// Lightweight per-frame scalar track for Fluid-only inner transitions (dropdowns, effort
/// indicator slide, ultracode toggle, advanced height). Snaps with zero idle frames on
/// Instant or reduced motion.
#[derive(Debug, Clone)]
pub struct InnerScalarTrack {
    from: f32,
    target: f32,
    start: Option<Instant>,
    duration_ms: f32,
}

impl InnerScalarTrack {
    pub fn settled(value: f32) -> Self {
        Self {
            from: value,
            target: value,
            start: None,
            duration_ms: 0.0,
        }
    }

    pub fn snap_to(&mut self, value: f32) {
        self.from = value;
        self.target = value;
        self.start = None;
        self.duration_ms = 0.0;
    }

    pub fn set(&mut self, target: f32, now: Instant, fluid_ms: f32, motion: MotionSpec) {
        let animate = motion.is_fluid_family()
            && !motion.is_reduced()
            && fluid_ms > 0.0;
        let current = self.sample(now, motion);
        if !animate || (target - current).abs() < 1e-4 {
            self.snap_to(target);
            return;
        }
        self.from = current;
        self.target = target;
        self.start = Some(now);
        self.duration_ms = fluid_ms * crate::ui::motion::speed();
    }

    pub fn sample(&self, now: Instant, motion: MotionSpec) -> f32 {
        if !motion.is_fluid_family() || motion.is_reduced() || self.duration_ms <= 0.0 {
            return self.target;
        }
        let Some(start) = self.start else {
            return self.target;
        };
        let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
        if elapsed_ms >= self.duration_ms {
            return self.target;
        }
        let t = (elapsed_ms / self.duration_ms).clamp(0.0, 1.0);
        self.from + (self.target - self.from) * fluid_overlay_ease(t)
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() || self.duration_ms <= 0.0 {
            return false;
        }
        let Some(start) = self.start else {
            return false;
        };
        let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
        elapsed_ms < self.duration_ms
    }

    pub fn prune_if_settled(&mut self, now: Instant, motion: MotionSpec) {
        if !self.is_animating(now, motion) && self.start.is_some() {
            self.snap_to(self.target);
        }
    }
}

/// Transient UI and Fluid animation state for the production Agent Setup panel.
#[derive(Debug, Clone)]
pub struct AgentSetupPanelState {
    pub nested: AgentSetupNestedSurface,
    pub advanced_open: bool,
    pub highlighted_role_idx: usize,
    pub highlighted_model_idx: usize,
    pub model_provider_filter: ModelProviderFilter,
    pub model_search_query: String,
    pub inputs_syncing: bool,
    pub last_viewport: (f32, f32),
    pub last_column_w: f32,
    pub last_column_left_x: f32,
    pub role_dropdown_track: InnerScalarTrack,
    pub model_dropdown_track: InnerScalarTrack,
    pub overflow_track: InnerScalarTrack,
    pub effort_track: InnerScalarTrack,
    pub ultracode_track: InnerScalarTrack,
    pub advanced_track: InnerScalarTrack,
}

impl Default for AgentSetupPanelState {
    fn default() -> Self {
        Self {
            nested: AgentSetupNestedSurface::None,
            advanced_open: false,
            highlighted_role_idx: 0,
            highlighted_model_idx: 0,
            model_provider_filter: ModelProviderFilter::All,
            model_search_query: String::new(),
            inputs_syncing: false,
            last_viewport: (1280.0, 820.0),
            last_column_w: 925.0,
            last_column_left_x: 177.5,
            role_dropdown_track: InnerScalarTrack::settled(0.0),
            model_dropdown_track: InnerScalarTrack::settled(0.0),
            overflow_track: InnerScalarTrack::settled(0.0),
            effort_track: InnerScalarTrack::settled(effort_norm(EffortLevel::Medium)),
            ultracode_track: InnerScalarTrack::settled(0.0),
            advanced_track: InnerScalarTrack::settled(0.0),
        }
    }
}

impl AgentSetupPanelState {
    /// Resets transient dropdown/advanced state and snaps effort/ultracode tracks to `node`
    /// when opening the panel on a newly selected node.
    pub fn reset_for_node(&mut self, node: &AgentNode) {
        self.nested = AgentSetupNestedSurface::None;
        self.advanced_open = false;
        self.highlighted_role_idx = matched_role_preset(node).map(|(i, _)| i).unwrap_or(0);
        self.highlighted_model_idx = 0;
        self.model_provider_filter = ModelProviderFilter::All;
        self.model_search_query.clear();
        self.role_dropdown_track.snap_to(0.0);
        self.model_dropdown_track.snap_to(0.0);
        self.overflow_track.snap_to(0.0);
        self.effort_track.snap_to(effort_norm(node.effort));
        self.ultracode_track
            .snap_to(if node.ultracode { 1.0 } else { 0.0 });
        self.advanced_track.snap_to(0.0);
    }

    pub fn set_nested(
        &mut self,
        next: AgentSetupNestedSurface,
        now: Instant,
        motion: MotionSpec,
    ) {
        if self.nested == next {
            return;
        }
        self.nested = next;
        let role_target = if next == AgentSetupNestedSurface::RoleDropdown {
            1.0
        } else {
            0.0
        };
        let model_target = if next == AgentSetupNestedSurface::ModelDropdown {
            1.0
        } else {
            0.0
        };
        let overflow_target = if next == AgentSetupNestedSurface::OverflowMenu {
            1.0
        } else {
            0.0
        };

        self.role_dropdown_track.set(
            role_target,
            now,
            if role_target > 0.5 {
                AGENT_SETUP_DROPDOWN_OPEN_FLUID_MS
            } else {
                AGENT_SETUP_DROPDOWN_CLOSE_FLUID_MS
            },
            motion,
        );
        self.model_dropdown_track.set(
            model_target,
            now,
            if model_target > 0.5 {
                AGENT_SETUP_DROPDOWN_OPEN_FLUID_MS
            } else {
                AGENT_SETUP_DROPDOWN_CLOSE_FLUID_MS
            },
            motion,
        );
        self.overflow_track.set(
            overflow_target,
            now,
            if overflow_target > 0.5 {
                AGENT_SETUP_OVERFLOW_OPEN_FLUID_MS
            } else {
                AGENT_SETUP_OVERFLOW_CLOSE_FLUID_MS
            },
            motion,
        );

        if next != AgentSetupNestedSurface::ModelDropdown {
            self.model_search_query.clear();
        }
    }

    pub fn toggle_nested(
        &mut self,
        target: AgentSetupNestedSurface,
        now: Instant,
        motion: MotionSpec,
    ) {
        let next = if self.nested == target {
            AgentSetupNestedSurface::None
        } else {
            target
        };
        self.set_nested(next, now, motion);
    }

    pub fn close_nested(&mut self, now: Instant, motion: MotionSpec) -> bool {
        if self.nested == AgentSetupNestedSurface::None {
            return false;
        }
        self.set_nested(AgentSetupNestedSurface::None, now, motion);
        true
    }

    pub fn toggle_advanced(&mut self, now: Instant, motion: MotionSpec) {
        self.advanced_open = !self.advanced_open;
        let ms = if self.advanced_open {
            AGENT_SETUP_ADVANCED_OPEN_FLUID_MS
        } else {
            AGENT_SETUP_ADVANCED_CLOSE_FLUID_MS
        };
        self.advanced_track
            .set(if self.advanced_open { 1.0 } else { 0.0 }, now, ms, motion);
    }

    pub fn animate_effort(&mut self, effort: EffortLevel, now: Instant, motion: MotionSpec) {
        self.effort_track
            .set(effort_norm(effort), now, AGENT_SETUP_EFFORT_FLUID_MS, motion);
    }

    pub fn animate_ultracode(&mut self, ultracode: bool, now: Instant, motion: MotionSpec) {
        self.ultracode_track.set(
            if ultracode { 1.0 } else { 0.0 },
            now,
            AGENT_SETUP_ULTRACODE_FLUID_MS,
            motion,
        );
    }

    pub fn move_role_highlight(&mut self, delta: isize) -> bool {
        if self.nested != AgentSetupNestedSurface::RoleDropdown {
            return false;
        }
        let len = AgentNode::role_presets().len() as isize;
        if len == 0 {
            return false;
        }
        let next = (self.highlighted_role_idx as isize + delta).rem_euclid(len) as usize;
        if next == self.highlighted_role_idx {
            return false;
        }
        self.highlighted_role_idx = next;
        true
    }

    pub fn move_model_highlight(&mut self, delta: isize, entry_count: usize) -> bool {
        if self.nested != AgentSetupNestedSurface::ModelDropdown || entry_count == 0 {
            return false;
        }
        let clamped = self.highlighted_model_idx.min(entry_count - 1) as isize;
        let next = (clamped + delta).rem_euclid(entry_count as isize) as usize;
        if next == self.highlighted_model_idx {
            return false;
        }
        self.highlighted_model_idx = next;
        true
    }

    pub fn role_dropdown_progress(&self, now: Instant, motion: MotionSpec) -> f32 {
        self.role_dropdown_track.sample(now, motion).clamp(0.0, 1.0)
    }

    pub fn model_dropdown_progress(&self, now: Instant, motion: MotionSpec) -> f32 {
        self.model_dropdown_track.sample(now, motion).clamp(0.0, 1.0)
    }

    pub fn overflow_progress(&self, now: Instant, motion: MotionSpec) -> f32 {
        self.overflow_track.sample(now, motion).clamp(0.0, 1.0)
    }

    pub fn effort_position(&self, now: Instant, motion: MotionSpec) -> f32 {
        self.effort_track.sample(now, motion).clamp(0.0, 1.0) * 4.0
    }

    pub fn ultracode_progress(&self, now: Instant, motion: MotionSpec) -> f32 {
        self.ultracode_track.sample(now, motion).clamp(0.0, 1.0)
    }

    pub fn advanced_progress(&self, now: Instant, motion: MotionSpec) -> f32 {
        self.advanced_track.sample(now, motion).clamp(0.0, 1.0)
    }

    pub fn is_animating(&self, now: Instant, motion: MotionSpec) -> bool {
        if !motion.is_fluid_family() || motion.is_reduced() {
            return false;
        }
        self.role_dropdown_track.is_animating(now, motion)
            || self.model_dropdown_track.is_animating(now, motion)
            || self.overflow_track.is_animating(now, motion)
            || self.effort_track.is_animating(now, motion)
            || self.ultracode_track.is_animating(now, motion)
            || self.advanced_track.is_animating(now, motion)
    }

    pub fn prune_settled(&mut self, now: Instant, motion: MotionSpec) {
        self.role_dropdown_track.prune_if_settled(now, motion);
        self.model_dropdown_track.prune_if_settled(now, motion);
        self.overflow_track.prune_if_settled(now, motion);
        self.effort_track.prune_if_settled(now, motion);
        self.ultracode_track.prune_if_settled(now, motion);
        self.advanced_track.prune_if_settled(now, motion);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pills_that_do_not_fit_shrink_but_never_the_lead() {
        let full = [150., 200., 180.];
        let fit = |matters: [bool; 3], room: f32| labelled_pills(&full, 40., &matters, room);
        assert_eq!(fit([false; 3], 530.), [true, true, true]);
        assert_eq!(fit([false; 3], 529.), [true, true, false]);
        assert_eq!(fit([false, false, true], 529.), [true, false, true], "the one at work keeps its name");
        assert_eq!(fit([false; 3], 230.), [true, false, false]);
        assert_eq!(fit([false, true, false], 100.), [true, false, false]);
        assert!(labelled_pills(&[], 40., &[], 0.).is_empty());
    }
    use std::time::Duration;

    fn sample_nodes() -> Vec<AgentNode> {
        AgentNode::default_chain()
    }

    #[test]
    fn role_presets_are_grouped_under_five_categories_with_ten_entries() {
        let grouped = grouped_role_presets();
        assert_eq!(grouped.len(), 5);
        let labels: Vec<(&str, usize)> = grouped
            .iter()
            .map(|(cat, items)| (cat.label(), items.len()))
            .collect();
        assert_eq!(
            labels,
            vec![
                ("Decide", 1),
                ("Think", 2),
                ("Look", 2),
                ("Do", 1),
                ("Check", 4),
            ]
        );
        let total: usize = grouped.iter().map(|(_, items)| items.len()).sum();
        assert_eq!(total, 10);
    }

    #[test]
    fn model_search_filters_by_provider_query_and_offers_custom_id() {
        let catalog = ModelSpec::catalog();
        assert!(catalog.len() >= 10);

        // Empty query respects featured vs all toggle.
        let collapsed = filter_agent_setup_models(
            &catalog,
            ModelProviderFilter::All,
            "",
            "",
            false,
            Provider::Anthropic,
        );
        let expanded = filter_agent_setup_models(
            &catalog,
            ModelProviderFilter::All,
            "",
            "",
            true,
            Provider::Anthropic,
        );
        assert!(expanded.entries.len() >= collapsed.entries.len());
        assert_eq!(expanded.entries.len(), catalog.len());

        // Provider filter restricts to Google only.
        let google_only = filter_agent_setup_models(
            &catalog,
            ModelProviderFilter::Only(Provider::Google),
            "",
            "",
            true,
            Provider::Anthropic,
        );
        assert!(!google_only.entries.is_empty());
        assert!(
            google_only
                .entries
                .iter()
                .all(|e| e.provider() == Provider::Google)
        );

        // Unknown query offers CustomId with inferred provider.
        let custom = filter_agent_setup_models(
            &catalog,
            ModelProviderFilter::All,
            "gpt-9-custom-preview",
            "",
            false,
            Provider::Anthropic,
        );
        assert_eq!(custom.entries.len(), 1);
        assert_eq!(
            custom.entries[0],
            ModelPickerEntry::CustomId {
                id: "gpt-9-custom-preview".to_string(),
                provider: Provider::OpenAI,
            }
        );

        // Exact catalog model ID does NOT duplicate as CustomId.
        let first_id = &catalog[0].cli_model_id;
        let exact = filter_agent_setup_models(
            &catalog,
            ModelProviderFilter::All,
            first_id,
            "",
            false,
            Provider::Anthropic,
        );
        assert!(exact.entries.iter().all(|e| !e.is_custom()));
    }

    #[test]
    fn effort_options_and_stepping_cover_all_five_levels() {
        let opts = effort_options_for_model(&ModelSpec::sonnet());
        assert_eq!(opts.len(), 5);
        assert_eq!(step_effort(EffortLevel::Low, -1), EffortLevel::Low);
        assert_eq!(step_effort(EffortLevel::Low, 1), EffortLevel::Medium);
        assert_eq!(step_effort(EffortLevel::Max, 1), EffortLevel::Max);
        assert_eq!(step_effort(EffortLevel::Max, -1), EffortLevel::XHigh);
    }

    #[test]
    fn worker_stepper_limits_enforce_one_to_eight_and_min_le_max() {
        let mut node = AgentNode::new_subagent();
        node.min_workers = 1;
        node.max_workers = 2;

        assert!(!can_step_worker(1, -1));
        assert!(can_step_worker(1, 1));
        assert!(!can_step_worker(8, 1));
        assert!(can_step_worker(8, -1));

        node.step_min_workers(3); // 1 -> 4, pushes max to 4
        assert_eq!((node.min_workers, node.max_workers), (4, 4));
        assert_eq!(worker_range_label(node.min_workers, node.max_workers), "4");

        node.step_max_workers(10); // clamps to 8
        assert_eq!((node.min_workers, node.max_workers), (4, 8));
        assert_eq!(
            worker_range_label(node.min_workers, node.max_workers),
            "4–8"
        );

        node.step_max_workers(-6); // 8 -> 2, pulls min down to 2
        assert_eq!((node.min_workers, node.max_workers), (2, 2));
    }

    #[test]
    fn reorder_keeps_lead_node_first_and_swaps_subagents_cleanly() {
        let mut nodes = sample_nodes();
        let lead_id = nodes[0].id.clone();
        let worker_id = nodes[1].id.clone();
        let reviewer_id = nodes[2].id.clone();

        // Lead node (index 0) cannot move left or right.
        assert!(!can_move_node(&nodes, &lead_id, -1));
        assert!(!can_move_node(&nodes, &lead_id, 1));
        assert!(!reorder_session_node(&mut nodes, &lead_id, 1));

        // First subagent (index 1) cannot move left into index 0.
        assert!(!can_move_node(&nodes, &worker_id, -1));
        assert!(!reorder_session_node(&mut nodes, &worker_id, -1));

        // First subagent CAN move right to swap with Reviewer.
        assert!(can_move_node(&nodes, &worker_id, 1));
        assert!(reorder_session_node(&mut nodes, &worker_id, 1));
        assert_eq!(nodes[0].id, lead_id);
        assert_eq!(nodes[1].id, reviewer_id);
        assert_eq!(nodes[2].id, worker_id);

        // Now Worker (at last index) cannot move right, can move left back to index 1.
        assert!(!can_move_node(&nodes, &worker_id, 1));
        assert!(can_move_node(&nodes, &worker_id, -1));
        assert!(reorder_session_node(&mut nodes, &worker_id, -1));
        assert_eq!(nodes[0].id, lead_id);
        assert_eq!(nodes[1].id, worker_id);
        assert_eq!(nodes[2].id, reviewer_id);
    }

    #[test]
    fn remove_guard_prevents_removing_last_node() {
        let mut nodes = sample_nodes();
        assert!(can_remove_node(&nodes, &nodes[1].id));
        nodes.truncate(1);
        assert!(!can_remove_node(&nodes, &nodes[0].id));
    }

    #[test]
    fn geometry_clamps_to_viewport_on_large_and_small_windows() {
        // Large window: anchored near clicked pill, stays within 12px margins.
        for anchor_x in [12.0, 160.0, 500.0, 900.0] {
            let g = compute_agent_setup_geometry(1440.0, 900.0, 925.0, 257.5, anchor_x);
            assert_eq!(g.width_px, AGENT_SETUP_TARGET_WIDTH_PX);
            assert!(!g.centered_fallback);
            assert!(!g.compact_layout);
            let abs_left = 257.5 + g.offset_x_px;
            assert!(abs_left >= AGENT_SETUP_VIEWPORT_MARGIN_PX - 1e-3);
            assert!(abs_left + g.width_px <= 1440.0 - AGENT_SETUP_VIEWPORT_MARGIN_PX + 1e-3);
            assert!(g.max_body_h_px < g.max_popover_h_px);
        }

        // Small window: falls back to centered above composer and compacts layout.
        let small = compute_agent_setup_geometry(380.0, 480.0, 356.0, 12.0, 220.0);
        assert!(small.centered_fallback);
        assert!(small.compact_layout);
        assert!(small.width_px <= 380.0 - 2.0 * AGENT_SETUP_VIEWPORT_MARGIN_PX);
        let abs_left = 12.0 + small.offset_x_px;
        assert!(abs_left >= AGENT_SETUP_VIEWPORT_MARGIN_PX - 1e-3);
        assert!(abs_left + small.width_px <= 380.0 - AGENT_SETUP_VIEWPORT_MARGIN_PX + 1e-3);
        assert!(small.max_popover_h_px < 360.0);
    }

    #[test]
    fn escape_closes_nested_dropdown_before_panel() {
        let parse = |s: &'static str| Keystroke::parse(s).expect("valid keystroke");

        assert_eq!(
            resolve_agent_setup_escape(true, AgentSetupNestedSurface::OverflowMenu),
            AgentSetupEscapeStep::CloseOverflowMenu
        );
        assert_eq!(
            resolve_agent_setup_escape(true, AgentSetupNestedSurface::RoleDropdown),
            AgentSetupEscapeStep::CloseRoleDropdown
        );
        assert_eq!(
            resolve_agent_setup_escape(true, AgentSetupNestedSurface::ModelDropdown),
            AgentSetupEscapeStep::CloseModelDropdown
        );
        assert_eq!(
            resolve_agent_setup_escape(true, AgentSetupNestedSurface::None),
            AgentSetupEscapeStep::ClosePanel
        );
        assert_eq!(
            resolve_agent_setup_escape(false, AgentSetupNestedSurface::None),
            AgentSetupEscapeStep::NotOpen
        );

        assert_eq!(
            route_agent_setup_keystroke(
                &parse("escape"),
                false,
                true,
                AgentSetupNestedSurface::ModelDropdown
            ),
            Some(AgentSetupKeyIntent::DismissNested)
        );
        assert_eq!(
            route_agent_setup_keystroke(
                &parse("escape"),
                false,
                true,
                AgentSetupNestedSurface::None
            ),
            Some(AgentSetupKeyIntent::DismissPanel)
        );
        assert_eq!(
            route_agent_setup_keystroke(
                &parse("down"),
                false,
                true,
                AgentSetupNestedSurface::RoleDropdown
            ),
            Some(AgentSetupKeyIntent::RoleMoveSelection(1))
        );
        assert_eq!(
            route_agent_setup_keystroke(
                &parse("enter"),
                false,
                true,
                AgentSetupNestedSurface::ModelDropdown
            ),
            Some(AgentSetupKeyIntent::ModelConfirm)
        );
        assert_eq!(
            route_agent_setup_keystroke(
                &parse("escape"),
                true,
                true,
                AgentSetupNestedSurface::RoleDropdown
            ),
            None
        );
    }

    #[test]
    fn fluid_inner_tracks_animate_and_settle_while_instant_and_reduced_snap() {
        let mut state = AgentSetupPanelState::default();
        let t0 = Instant::now();
        let fluid = MotionSpec::new(AnimationFeel::Fluid, false);
        let fluid_reduced = MotionSpec::new(AnimationFeel::Fluid, true);
        let instant = MotionSpec::new(AnimationFeel::Instant, false);

        state.toggle_nested(AgentSetupNestedSurface::RoleDropdown, t0, fluid);
        state.animate_effort(EffortLevel::Max, t0, fluid);
        state.toggle_advanced(t0, fluid);

        let mid = t0 + Duration::from_millis(60);
        assert!(state.is_animating(mid, fluid));
        let rp = state.role_dropdown_progress(mid, fluid);
        let ep = state.effort_position(mid, fluid);
        let ap = state.advanced_progress(mid, fluid);
        assert!(rp > 0.0 && rp < 1.0);
        assert!(ep > 1.0 && ep < 4.0);
        assert!(ap > 0.0 && ap < 1.0);

        let done = t0 + Duration::from_millis(200);
        assert!(!state.is_animating(done, fluid));
        assert_eq!(state.role_dropdown_progress(done, fluid), 1.0);
        assert_eq!(state.effort_position(done, fluid), 4.0);
        assert_eq!(state.advanced_progress(done, fluid), 1.0);

        // Instant and reduced motion snap immediately with zero animation frames.
        let mut instant_state = AgentSetupPanelState::default();
        instant_state.animate_effort(EffortLevel::Low, t0, instant);
        assert!(!instant_state.is_animating(t0, instant));
        assert_eq!(instant_state.effort_position(t0, instant), 0.0);

        let mut red_state = AgentSetupPanelState::default();
        red_state.toggle_advanced(t0, fluid_reduced);
        assert!(!red_state.is_animating(t0, fluid_reduced));
        assert_eq!(red_state.advanced_progress(t0, fluid_reduced), 1.0);
    }
}
