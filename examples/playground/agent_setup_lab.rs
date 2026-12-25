//! Multi-Agent Chain & Compact Agent Setup prototype for full-window Motion Lab ONLY.
//! Purely local in-memory state: no production config writes, real agents, or provider calls.
//!
//! Features:
//! - Compact horizontal multi-agent chain row in the shell composer above existing model/actions
//!   (default: Orchestrator → Researcher → Worker +), with horizontal overflow keeping `+` reachable.
//! - Flowing animated connectors between chips: subtle traveling dots idle in Fluid, brighter
//!   directional pulses while locally working, hover highlighting adjacent links, and entry /
//!   reposition / reconnect transitions on changes. Reduced motion & Crisp settle cleanly with zero
//!   unnecessary hidden frame loops.
//! - Clicking any chip edits only that agent's independent config (role, name/job, model, effort,
//!   Ultracode, min/max workers, sandbox, trigger) in the compact anchored popover; overflow menu
//!   provides Move left / Move right reordering (preserving stable IDs) and Remove.
//! - Clicking `+` opens the same compact editor for a NEW agent: Done appends, Escape / outside
//!   dismissal cancels the pending addition without mutating the chain.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnimationExt as _, AnyElement, AppContext as _, BoxShadow, Context, Div, ElementId,
    Entity, InteractiveElement as _, IntoElement, Keystroke, MouseButton, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled, Subscription, Transformation,
    Window,
    component::{
        StyledExt as _,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    deferred, div, point, prelude::FluentBuilder as _, px, radians, rgba, size, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::model::{
    AgentNode, EffortLevel, HandoffTrigger, ModelSpec, Provider, RoleCategory, SandboxMode,
};
use crate::motion_lab::{
    ComposerToolbarLayout, NARROW_BREAKPOINT_PX, SHELL_COMPOSER_ADD_BTN_PX,
    SHELL_COMPOSER_AGENT_CONNECTOR_PX, SHELL_COMPOSER_AGENT_ICON_PX,
    SHELL_COMPOSER_TOOLBAR_PAD_X_PX, ScalarTrack, ShellControl, ShellFrameGeometry,
    ShellMotionMode, compute_composer_toolbar_layout, compute_shell_control_visuals, lerp_rgba,
};
use crate::motion_lab_popovers::{OverlayTransitionVisuals, compute_overlay_visuals};
use crate::ui::assets::provider_svg_path;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::kbd_chip;

pub(crate) const AGENT_SETUP_OPEN_FLUID_MS: f32 = 180.0;
pub(crate) const AGENT_SETUP_CLOSE_FLUID_MS: f32 = 140.0;
pub(crate) const AGENT_SETUP_SLIDE_PX: f32 = 8.0;

pub(crate) const AGENT_SETUP_DROPDOWN_OPEN_FLUID_MS: f32 = 140.0;
pub(crate) const AGENT_SETUP_DROPDOWN_CLOSE_FLUID_MS: f32 = 105.0;
pub(crate) const AGENT_SETUP_OVERFLOW_OPEN_FLUID_MS: f32 = 120.0;
pub(crate) const AGENT_SETUP_OVERFLOW_CLOSE_FLUID_MS: f32 = 95.0;
pub(crate) const AGENT_SETUP_EFFORT_FLUID_MS: f32 = 140.0;
pub(crate) const AGENT_SETUP_ULTRACODE_FLUID_MS: f32 = 120.0;
pub(crate) const AGENT_SETUP_ADVANCED_OPEN_FLUID_MS: f32 = 160.0;
pub(crate) const AGENT_SETUP_ADVANCED_CLOSE_FLUID_MS: f32 = 120.0;

pub(crate) const CHAIN_CHIP_ENTER_FLUID_MS: f32 = 200.0;
pub(crate) const CHAIN_REPOSITION_FLUID_MS: f32 = 220.0;
pub(crate) const CHAIN_RECONNECT_FLUID_MS: f32 = 260.0;
pub(crate) const CHAIN_HOVER_IN_FLUID_MS: f32 = 120.0;
pub(crate) const CHAIN_HOVER_OUT_FLUID_MS: f32 = 150.0;
pub(crate) const CHAIN_FLOW_IDLE_PERIOD_MS: u64 = 2200;
pub(crate) const CHAIN_FLOW_WORK_PERIOD_MS: u64 = 920;
pub(crate) const CHAIN_CONNECTOR_WIDTH_PX: f32 = SHELL_COMPOSER_AGENT_CONNECTOR_PX;
#[allow(dead_code)]
pub(crate) const CHAIN_CONNECTOR_COMPACT_WIDTH_PX: f32 = 10.0;
pub(crate) const AGENT_ICON_TILE_SIZE_PX: f32 = SHELL_COMPOSER_AGENT_ICON_PX;

pub(crate) const AGENT_SETUP_TARGET_WIDTH_PX: f32 = 440.0;
pub(crate) const AGENT_SETUP_MIN_WIDTH_PX: f32 = 276.0;
pub(crate) const AGENT_SETUP_VIEWPORT_MARGIN_PX: f32 = 12.0;

pub(crate) const AGENT_SETUP_MIN_WORKERS: u8 = 1;
pub(crate) const AGENT_SETUP_MAX_WORKERS: u8 = 8;

pub(crate) const DEFAULT_SUBAGENT_NAME: &str = "Subagent";
pub(crate) const DEFAULT_SUBAGENT_JOB: &str =
    "Implements delegated tasks in an isolated worktree and reports back.";

pub(crate) const ROLE_GROUPS: [RoleCategory; 5] = [
    RoleCategory::Decide,
    RoleCategory::Think,
    RoleCategory::Look,
    RoleCategory::Do,
    RoleCategory::Check,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentRolePresetEntry {
    pub(crate) id: &'static str,
    pub(crate) category: RoleCategory,
    pub(crate) label: &'static str,
    pub(crate) brief: &'static str,
    pub(crate) model: ModelSpec,
    pub(crate) effort: EffortLevel,
    pub(crate) sandbox: SandboxMode,
    pub(crate) min_workers: u8,
    pub(crate) max_workers: u8,
    pub(crate) trigger: HandoffTrigger,
}

/// Returns the 10 role presets grouped under Decide / Think / Look / Do / Check.
pub(crate) fn agent_role_presets() -> Vec<AgentRolePresetEntry> {
    AgentNode::role_presets()
        .into_iter()
        .map(|preset| {
            let label = if preset.id == "orchestrator" {
                "Orchestrator"
            } else {
                preset.role
            };
            AgentRolePresetEntry {
                id: preset.id,
                category: preset.category,
                label,
                brief: preset.brief,
                model: preset.model,
                effort: preset.effort,
                sandbox: preset.sandbox,
                min_workers: preset.min_workers,
                max_workers: preset.max_workers,
                trigger: preset.trigger,
            }
        })
        .collect()
}

pub(crate) fn grouped_role_presets() -> Vec<(RoleCategory, Vec<(usize, AgentRolePresetEntry)>)> {
    let presets = agent_role_presets();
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelProviderFilter {
    All,
    Only(Provider),
}

impl ModelProviderFilter {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Only(p) => p.label(),
        }
    }

    pub(crate) fn matches(self, provider: Provider) -> bool {
        match self {
            Self::All => true,
            Self::Only(p) => p == provider,
        }
    }

    pub(crate) fn all_options() -> [Self; 4] {
        [
            Self::All,
            Self::Only(Provider::Anthropic),
            Self::Only(Provider::OpenAI),
            Self::Only(Provider::Google),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModelPickerEntry {
    Catalog(ModelSpec),
    CustomId { id: String, provider: Provider },
}

impl ModelPickerEntry {
    pub(crate) fn provider(&self) -> Provider {
        match self {
            Self::Catalog(spec) => spec.provider,
            Self::CustomId { provider, .. } => *provider,
        }
    }

    pub(crate) fn display_name(&self) -> &str {
        match self {
            Self::Catalog(spec) => &spec.display_name,
            Self::CustomId { id, .. } => id,
        }
    }

    pub(crate) fn is_custom(&self) -> bool {
        matches!(self, Self::CustomId { .. })
    }
}

/// Filters the available model catalog by provider and search query, appending a custom model ID
/// entry whenever the query is non-empty and does not exactly match an existing catalog model.
pub(crate) fn filter_model_catalog(
    catalog: &[ModelSpec],
    filter: ModelProviderFilter,
    query: &str,
    fallback_provider: Provider,
) -> Vec<ModelPickerEntry> {
    let trimmed = query.trim();
    let needle = trimmed.to_ascii_lowercase();
    let mut entries: Vec<ModelPickerEntry> = catalog
        .iter()
        .filter(|spec| filter.matches(spec.provider))
        .filter(|spec| {
            if needle.is_empty() {
                return true;
            }
            spec.display_name.to_ascii_lowercase().contains(&needle)
                || spec.cli_model_id.to_ascii_lowercase().contains(&needle)
                || spec.pi_model_id.to_ascii_lowercase().contains(&needle)
                || spec.provider.label().to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .map(ModelPickerEntry::Catalog)
        .collect();

    if !trimmed.is_empty() {
        let exact_match = catalog.iter().any(|spec| spec.matches_id(trimmed));
        if !exact_match {
            let inferred = Provider::infer_from_model_id(trimmed).unwrap_or_else(|| match filter {
                ModelProviderFilter::Only(p) => p,
                ModelProviderFilter::All => fallback_provider,
            });
            entries.push(ModelPickerEntry::CustomId {
                id: trimmed.to_string(),
                provider: inferred,
            });
        }
    }

    entries
}

pub(crate) fn effort_index(effort: EffortLevel) -> usize {
    match effort {
        EffortLevel::Low => 0,
        EffortLevel::Medium => 1,
        EffortLevel::High => 2,
        EffortLevel::XHigh => 3,
        EffortLevel::Max => 4,
    }
}

fn effort_norm(effort: EffortLevel) -> f32 {
    effort_index(effort) as f32 / 4.0
}

pub(crate) fn sandbox_options() -> [SandboxMode; 3] {
    [
        SandboxMode::MainWorkspace,
        SandboxMode::GitWorktree,
        SandboxMode::ReadOnly,
    ]
}

pub(crate) fn sandbox_short_label(mode: SandboxMode) -> &'static str {
    match mode {
        SandboxMode::MainWorkspace => "Main",
        SandboxMode::GitWorktree => "Worktree",
        SandboxMode::ReadOnly => "Read-only",
    }
}

pub(crate) fn trigger_options() -> [HandoffTrigger; 4] {
    [
        HandoffTrigger::Entry,
        HandoffTrigger::OnDelegate,
        HandoffTrigger::AutoOnDiff,
        HandoffTrigger::Manual,
    ]
}

pub(crate) fn trigger_short_label(trigger: HandoffTrigger) -> &'static str {
    match trigger {
        HandoffTrigger::Entry => "Entry",
        HandoffTrigger::OnDelegate => "On delegate",
        HandoffTrigger::AutoOnDiff => "Auto on diff",
        HandoffTrigger::Manual => "Manual",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentSetupConfig {
    pub(crate) name: String,
    pub(crate) preset_id: Option<&'static str>,
    pub(crate) job: String,
    pub(crate) model: ModelSpec,
    pub(crate) is_custom_model: bool,
    pub(crate) effort: EffortLevel,
    pub(crate) ultracode: bool,
    pub(crate) min_workers: u8,
    pub(crate) max_workers: u8,
    pub(crate) sandbox: SandboxMode,
    pub(crate) trigger: HandoffTrigger,
}

impl Default for AgentSetupConfig {
    fn default() -> Self {
        Self {
            name: DEFAULT_SUBAGENT_NAME.to_string(),
            preset_id: None,
            job: DEFAULT_SUBAGENT_JOB.to_string(),
            model: ModelSpec::sonnet(), // Claude Sonnet 5.6
            is_custom_model: false,
            effort: EffortLevel::Medium, // Med
            ultracode: false,
            min_workers: 1,
            max_workers: 2,
            sandbox: SandboxMode::GitWorktree,
            trigger: HandoffTrigger::OnDelegate,
        }
    }
}

impl AgentSetupConfig {
    pub(crate) fn from_preset_id(preset_id: &'static str) -> Option<Self> {
        let preset = agent_role_presets()
            .into_iter()
            .find(|p| p.id == preset_id)?;
        let min_workers = preset
            .min_workers
            .clamp(AGENT_SETUP_MIN_WORKERS, AGENT_SETUP_MAX_WORKERS);
        let max_workers = preset
            .max_workers
            .clamp(min_workers, AGENT_SETUP_MAX_WORKERS);
        Some(Self {
            name: preset.label.to_string(),
            preset_id: Some(preset.id),
            job: preset.brief.to_string(),
            model: preset.model,
            is_custom_model: false,
            effort: preset.effort,
            ultracode: false,
            min_workers,
            max_workers,
            sandbox: preset.sandbox,
            trigger: preset.trigger,
        })
    }

    pub(crate) fn display_name(&self) -> &str {
        let trimmed = self.name.trim();
        if trimmed.is_empty() {
            DEFAULT_SUBAGENT_NAME
        } else {
            trimmed
        }
    }

    pub(crate) fn workers_range_label(&self) -> String {
        if self.min_workers == self.max_workers {
            format!("{}", self.min_workers)
        } else {
            format!("{}–{}", self.min_workers, self.max_workers)
        }
    }
}

/// Concise, identifiable short model label for a chain chip (paired with its provider icon).
#[allow(dead_code)]
pub(crate) fn short_model_chip_label(model: &ModelSpec) -> String {
    let raw = model.display_name.trim();
    if let Some(rest) = raw.strip_prefix("Claude ") {
        return rest.to_string();
    }
    if let Some(rest) = raw.strip_prefix("Gemini 4 ") {
        return rest.to_string();
    }
    if let Some(rest) = raw.strip_prefix("Gemini ") {
        return rest.to_string();
    }
    if let Some(rest) = raw.strip_prefix("GPT-") {
        return rest.to_string();
    }
    raw.to_string()
}

/// Rich tooltip string for a chain chip showing full model name, effort, and worker range.
pub(crate) fn agent_chip_tooltip(cfg: &AgentSetupConfig) -> String {
    let mut parts = vec![
        cfg.display_name().to_string(),
        cfg.model.display_name.clone(),
        cfg.effort.label().to_string(),
        format!("{}w", cfg.workers_range_label()),
    ];
    if cfg.ultracode {
        parts.push("Ultracode".to_string());
    }
    if cfg.is_custom_model {
        parts.push("Custom ID".to_string());
    }
    parts.join(" · ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentChainMember {
    pub(crate) id: u64,
    pub(crate) config: AgentSetupConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentSetupEditTarget {
    /// Editing an existing chain member identified by its stable monotonic ID.
    Existing(u64),
    /// Creating a new agent; appended to the chain only when Done is clicked.
    AddingNew,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainFlowMode {
    /// Static directional connector (reduced motion, Crisp, < 2 chips, or outside full-window lab).
    Static,
    /// Fluid idle: calm subtle traveling dots along connectors.
    IdleFluid,
    /// Fluid locally working: brighter, faster directional pulses cascading left-to-right.
    WorkingPulse,
}

impl ChainFlowMode {
    pub(crate) fn should_animate(self) -> bool {
        !matches!(self, Self::Static)
    }

    pub(crate) fn period_ms(self) -> Option<u64> {
        match self {
            Self::Static => None,
            Self::IdleFluid => Some(CHAIN_FLOW_IDLE_PERIOD_MS),
            Self::WorkingPulse => Some(CHAIN_FLOW_WORK_PERIOD_MS),
        }
    }
}

/// Resolves whether chain connectors should animate, ensuring zero hidden or reduced-motion loops.
pub(crate) fn resolve_chain_flow_mode(
    full_window: bool,
    chain_len: usize,
    mode: ShellMotionMode,
    working: bool,
    reduced: bool,
) -> ChainFlowMode {
    if reduced || !full_window || chain_len < 2 || mode != ShellMotionMode::Fluid {
        return ChainFlowMode::Static;
    }
    if working {
        ChainFlowMode::WorkingPulse
    } else {
        ChainFlowMode::IdleFluid
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ConnectorDotVisual {
    pub(crate) x_px: f32,
    pub(crate) opacity: f32,
    pub(crate) width_px: f32,
    pub(crate) height_px: f32,
    pub(crate) halo_opacity: f32,
}

/// Deterministic left-to-right traveling dot/pulse sampler for a chain connector.
pub(crate) fn sample_connector_dot(
    cycle_t: f32,
    dot_index: usize,
    link_index: usize,
    flow_mode: ChainFlowMode,
    hover_boost: f32,
    reconnect_boost: f32,
    rail_width_px: f32,
) -> ConnectorDotVisual {
    if !flow_mode.should_animate() || rail_width_px <= 2.0 {
        return ConnectorDotVisual {
            x_px: 0.0,
            opacity: 0.0,
            width_px: 0.0,
            height_px: 0.0,
            halo_opacity: 0.0,
        };
    }

    let hover = hover_boost.clamp(0.0, 1.0);
    let reconnect = reconnect_boost.clamp(0.0, 1.0);
    let working = flow_mode == ChainFlowMode::WorkingPulse;
    let stagger = if working { 0.22 } else { 0.16 };
    let u = (cycle_t + (dot_index as f32) * 0.5 - (link_index as f32) * stagger).rem_euclid(1.0);

    // Smooth entry/exit fade envelope along the rail.
    let envelope = (u * std::f32::consts::PI).sin().max(0.0).powf(0.75);

    let (width_px, height_px, base_opacity, halo_opacity) = if working {
        (
            5.5 + 1.0 * hover,
            2.6,
            (0.95 + 0.05 * hover).min(1.0),
            (0.36 + 0.20 * hover + 0.18 * reconnect).min(0.75),
        )
    } else {
        (
            2.6 + 0.7 * hover + 0.8 * reconnect,
            2.6,
            (0.56 + 0.34 * hover + 0.32 * reconnect).min(1.0),
            (0.14 * hover + 0.24 * reconnect).min(0.5),
        )
    };

    let travel_span = (rail_width_px - width_px).max(1.0);
    let x_px = 1.0 + u * travel_span;

    ConnectorDotVisual {
        x_px,
        opacity: (base_opacity * envelope).clamp(0.0, 1.0),
        width_px,
        height_px,
        halo_opacity: (halo_opacity * envelope).clamp(0.0, 1.0),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentSetupNestedSurface {
    None,
    OverflowMenu,
    RoleDropdown,
    ModelDropdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentSetupEscapeStep {
    CloseOverflowMenu,
    CloseRoleDropdown,
    CloseModelDropdown,
    CloseAgentSetupPopover,
    NotOpen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentSetupKeyIntent {
    ToggleCommandPalette,
    ToggleSidebar,
    DismissNested,
    DismissPopover,
    RoleMoveSelection(isize),
    RoleConfirm,
    ModelMoveSelection(isize),
    ModelConfirm,
    Passthrough,
}

/// Topmost-first Escape resolution inside the Agent Setup popover.
pub(crate) fn resolve_agent_setup_escape(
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
        AgentSetupNestedSurface::None => AgentSetupEscapeStep::CloseAgentSetupPopover,
    }
}

/// Capture-phase keystroke routing while the Agent Setup popover is open.
/// Preserves global full-window shortcuts (Ctrl+K, Ctrl+B) and enforces nested-first Escape.
pub(crate) fn route_agent_setup_keystroke(
    ks: &Keystroke,
    command_palette_open: bool,
    agent_setup_open: bool,
    nested: AgentSetupNestedSurface,
) -> Option<AgentSetupKeyIntent> {
    if command_palette_open || !agent_setup_open {
        return None;
    }
    let mods = ks.modifiers;
    if mods.control && !mods.alt && !mods.platform && !mods.shift {
        if ks.key.eq_ignore_ascii_case("k") {
            return Some(AgentSetupKeyIntent::ToggleCommandPalette);
        }
        if ks.key.eq_ignore_ascii_case("b") {
            return Some(AgentSetupKeyIntent::ToggleSidebar);
        }
    }
    if ks.key.eq_ignore_ascii_case("escape") {
        return Some(if nested != AgentSetupNestedSurface::None {
            AgentSetupKeyIntent::DismissNested
        } else {
            AgentSetupKeyIntent::DismissPopover
        });
    }
    let plain_nav = !mods.control && !mods.alt && !mods.platform;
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
pub(crate) struct AgentSetupPopoverGeometry {
    pub(crate) width_px: f32,
    pub(crate) offset_x_px: f32,
    pub(crate) max_popover_h_px: f32,
    pub(crate) max_body_h_px: f32,
    pub(crate) compact_layout: bool,
    pub(crate) trigger_compact: bool,
}

/// Computes popover width (~440px clamped to viewport), horizontal offset relative to the inline
/// agent chain cluster left edge so the popover anchors above the clicked 30x30 icon or `+`
/// without overflowing viewport edges, and bounded scrollable body height on short screens.
pub(crate) fn compute_agent_setup_popover_geometry_with_origin(
    viewport_w: f32,
    viewport_h: f32,
    geom: ShellFrameGeometry,
    chain_origin_in_toolbar_px: f32,
    anchor_rel_x_in_row: f32,
) -> AgentSetupPopoverGeometry {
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

    let toolbar_left_x =
        geom.chat_center_x - geom.composer_w * 0.5 + SHELL_COMPOSER_TOOLBAR_PAD_X_PX;
    let origin_offset = if chain_origin_in_toolbar_px.is_finite() {
        chain_origin_in_toolbar_px.max(0.0)
    } else {
        0.0
    };
    let chain_row_left_x = toolbar_left_x + origin_offset;
    let chain_row_w = (geom.composer_w - 2.0 * SHELL_COMPOSER_TOOLBAR_PAD_X_PX - origin_offset)
        .max(SHELL_COMPOSER_ADD_BTN_PX);
    let clamped_rel = if anchor_rel_x_in_row.is_finite() {
        anchor_rel_x_in_row.clamp(0.0, chain_row_w)
    } else {
        0.0
    };
    let desired_left_x = chain_row_left_x + clamped_rel;
    let max_left_x =
        (vw - AGENT_SETUP_VIEWPORT_MARGIN_PX - width_px).max(AGENT_SETUP_VIEWPORT_MARGIN_PX);
    let clamped_left_x = desired_left_x
        .min(max_left_x)
        .max(AGENT_SETUP_VIEWPORT_MARGIN_PX);
    let offset_x_px = clamped_left_x - chain_row_left_x;

    let max_popover_h_px = (vh - 196.0).clamp(200.0, 560.0);
    let header_and_footer_h = 84.0;
    let max_body_h_px = (max_popover_h_px - header_and_footer_h).max(116.0);

    AgentSetupPopoverGeometry {
        width_px,
        offset_x_px,
        max_popover_h_px,
        max_body_h_px,
        compact_layout: width_px < 372.0,
        trigger_compact: geom.is_narrow || geom.composer_w < 540.0,
    }
}

#[allow(dead_code)]
pub(crate) fn compute_agent_setup_popover_geometry_for_anchor(
    viewport_w: f32,
    viewport_h: f32,
    geom: ShellFrameGeometry,
    anchor_rel_x_in_row: f32,
) -> AgentSetupPopoverGeometry {
    let toolbar_layout = compute_composer_toolbar_layout(geom.composer_w, 3);
    compute_agent_setup_popover_geometry_with_origin(
        viewport_w,
        viewport_h,
        geom,
        toolbar_layout.estimated_model_pill_w_px(),
        anchor_rel_x_in_row,
    )
}

#[derive(Debug, Clone)]
pub(crate) struct AgentSetupLabState {
    pub(crate) chain: Vec<AgentChainMember>,
    pub(crate) next_agent_id: u64,
    pub(crate) edit_target: Option<AgentSetupEditTarget>,
    pub(crate) pending_new_config: AgentSetupConfig,
    pub(crate) closing_snapshot: AgentSetupConfig,
    pub(crate) last_anchor_slot: Option<usize>,
    pub(crate) open: bool,
    pub(crate) nested: AgentSetupNestedSurface,
    pub(crate) advanced_open: bool,
    pub(crate) highlighted_role_idx: usize,
    pub(crate) highlighted_model_idx: usize,
    pub(crate) model_provider_filter: ModelProviderFilter,
    pub(crate) model_search_query: String,
    pub(crate) catalog: Vec<ModelSpec>,
    pub(crate) popover_track: ScalarTrack,
    pub(crate) role_dropdown_track: ScalarTrack,
    pub(crate) model_dropdown_track: ScalarTrack,
    pub(crate) overflow_track: ScalarTrack,
    pub(crate) effort_track: ScalarTrack,
    pub(crate) ultracode_track: ScalarTrack,
    pub(crate) advanced_track: ScalarTrack,
    pub(crate) hovered_member_id: Option<u64>,
    pub(crate) chip_hover_tracks: BTreeMap<u64, ScalarTrack>,
    pub(crate) chip_entry_tracks: BTreeMap<u64, ScalarTrack>,
    pub(crate) chip_shift_tracks: BTreeMap<u64, (f32, ScalarTrack)>,
    pub(crate) connector_reconnect_tracks: BTreeMap<(u64, u64), ScalarTrack>,
    pub(crate) add_btn_hover_track: ScalarTrack,
    pub(crate) add_btn_press_track: ScalarTrack,
}

impl Default for AgentSetupLabState {
    fn default() -> Self {
        let orchestrator = AgentSetupConfig::from_preset_id("orchestrator").unwrap_or_default();
        let researcher = AgentSetupConfig::from_preset_id("researcher").unwrap_or_default();
        let worker = AgentSetupConfig::from_preset_id("worker").unwrap_or_default();
        let initial_snapshot = orchestrator.clone();
        let chain = vec![
            AgentChainMember {
                id: 1,
                config: orchestrator,
            },
            AgentChainMember {
                id: 2,
                config: researcher,
            },
            AgentChainMember {
                id: 3,
                config: worker,
            },
        ];
        Self {
            effort_track: ScalarTrack::settled(effort_norm(initial_snapshot.effort)),
            ultracode_track: ScalarTrack::settled(if initial_snapshot.ultracode {
                1.0
            } else {
                0.0
            }),
            chain,
            next_agent_id: 4,
            edit_target: None,
            pending_new_config: AgentSetupConfig::default(),
            closing_snapshot: initial_snapshot,
            last_anchor_slot: Some(0),
            open: false,
            nested: AgentSetupNestedSurface::None,
            advanced_open: false,
            highlighted_role_idx: 0,
            highlighted_model_idx: 0,
            model_provider_filter: ModelProviderFilter::All,
            model_search_query: String::new(),
            catalog: ModelSpec::catalog(),
            popover_track: ScalarTrack::settled(0.0),
            role_dropdown_track: ScalarTrack::settled(0.0),
            model_dropdown_track: ScalarTrack::settled(0.0),
            overflow_track: ScalarTrack::settled(0.0),
            advanced_track: ScalarTrack::settled(0.0),
            hovered_member_id: None,
            chip_hover_tracks: BTreeMap::new(),
            chip_entry_tracks: BTreeMap::new(),
            chip_shift_tracks: BTreeMap::new(),
            connector_reconnect_tracks: BTreeMap::new(),
            add_btn_hover_track: ScalarTrack::settled(0.0),
            add_btn_press_track: ScalarTrack::settled(0.0),
        }
    }
}

impl AgentSetupLabState {
    fn duration_for(mode: ShellMotionMode, fluid_ms: f32) -> f32 {
        if mode == ShellMotionMode::Fluid {
            fluid_ms
        } else {
            0.0
        }
    }

    pub(crate) fn member(&self, id: u64) -> Option<&AgentChainMember> {
        self.chain.iter().find(|m| m.id == id)
    }

    pub(crate) fn member_index(&self, id: u64) -> Option<usize> {
        self.chain.iter().position(|m| m.id == id)
    }

    pub(crate) fn active_member_index(&self) -> Option<usize> {
        match self.edit_target {
            Some(AgentSetupEditTarget::Existing(id)) => self.member_index(id),
            _ => None,
        }
    }

    pub(crate) fn is_adding_new(&self) -> bool {
        self.edit_target == Some(AgentSetupEditTarget::AddingNew)
    }

    pub(crate) fn active_config(&self) -> &AgentSetupConfig {
        match self.edit_target {
            Some(AgentSetupEditTarget::Existing(id)) => self
                .member(id)
                .map(|m| &m.config)
                .unwrap_or(&self.closing_snapshot),
            Some(AgentSetupEditTarget::AddingNew) => &self.pending_new_config,
            None => &self.closing_snapshot,
        }
    }

    pub(crate) fn active_config_mut(&mut self) -> Option<&mut AgentSetupConfig> {
        match self.edit_target {
            Some(AgentSetupEditTarget::Existing(id)) => self
                .chain
                .iter_mut()
                .find(|m| m.id == id)
                .map(|m| &mut m.config),
            Some(AgentSetupEditTarget::AddingNew) => Some(&mut self.pending_new_config),
            None => None,
        }
    }

    pub(crate) fn can_move_active_left(&self) -> bool {
        self.active_member_index().is_some_and(|idx| idx > 0)
    }

    pub(crate) fn can_move_active_right(&self) -> bool {
        self.active_member_index()
            .is_some_and(|idx| idx + 1 < self.chain.len())
    }

    /// Opens the editor on the first chain member if present, or in Add-New mode when empty.
    #[cfg(test)]
    pub(crate) fn open(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        if let Some(first_id) = self.chain.first().map(|m| m.id) {
            let _ = self.open_edit_member(first_id, now, mode, reduced);
        } else {
            self.open_add_new(now, mode, reduced);
        }
    }

    /// Opens the compact editor for an existing chain member by stable ID.
    pub(crate) fn open_edit_member(
        &mut self,
        id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(idx) = self.member_index(id) else {
            return false;
        };
        if self.edit_target == Some(AgentSetupEditTarget::AddingNew) {
            self.pending_new_config = AgentSetupConfig::default();
        }
        let cfg = self.chain[idx].config.clone();
        self.edit_target = Some(AgentSetupEditTarget::Existing(id));
        self.last_anchor_slot = Some(idx);
        self.closing_snapshot = cfg.clone();
        self.open = true;
        self.advanced_open = false;
        self.model_search_query.clear();
        self.model_provider_filter = ModelProviderFilter::All;
        self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
        self.effort_track.snap_to(effort_norm(cfg.effort));
        self.ultracode_track
            .snap_to(if cfg.ultracode { 1.0 } else { 0.0 });
        self.advanced_track.snap_to(0.0);
        let ms = Self::duration_for(mode, AGENT_SETUP_OPEN_FLUID_MS);
        self.popover_track.set(1.0, now, ms, reduced);
        true
    }

    /// Opens the compact editor staged for a NEW agent; appended only on `commit_and_close`.
    pub(crate) fn open_add_new(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        self.pending_new_config = AgentSetupConfig::default();
        self.edit_target = Some(AgentSetupEditTarget::AddingNew);
        self.last_anchor_slot = None;
        self.closing_snapshot = self.pending_new_config.clone();
        self.open = true;
        self.advanced_open = false;
        self.model_search_query.clear();
        self.model_provider_filter = ModelProviderFilter::All;
        self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
        self.effort_track
            .snap_to(effort_norm(self.pending_new_config.effort));
        self.ultracode_track.snap_to(0.0);
        self.advanced_track.snap_to(0.0);
        let ms = Self::duration_for(mode, AGENT_SETUP_OPEN_FLUID_MS);
        self.popover_track.set(1.0, now, ms, reduced);
    }

    /// Commits via Done: appends pending new agent (returning its new stable ID) or closes an
    /// existing member editor (whose changes are saved in-place).
    pub(crate) fn commit_and_close(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> Option<u64> {
        if !self.open {
            return None;
        }
        let committed_id = match self.edit_target {
            Some(AgentSetupEditTarget::AddingNew) => {
                let id = self.next_agent_id;
                self.next_agent_id = self.next_agent_id.saturating_add(1).max(1);
                let prev_last_id = self.chain.last().map(|m| m.id);
                let cfg = self.pending_new_config.clone();
                self.chain.push(AgentChainMember {
                    id,
                    config: cfg.clone(),
                });
                self.closing_snapshot = cfg;
                self.last_anchor_slot = Some(self.chain.len().saturating_sub(1));
                self.pending_new_config = AgentSetupConfig::default();

                let enter_ms = Self::duration_for(mode, CHAIN_CHIP_ENTER_FLUID_MS);
                let mut enter_track = ScalarTrack::settled(0.0);
                enter_track.restart(0.0, 1.0, now, enter_ms, reduced);
                self.chip_entry_tracks.insert(id, enter_track);

                if let Some(left_id) = prev_last_id {
                    self.trigger_connector_reconnect(left_id, id, now, mode, reduced);
                }
                Some(id)
            }
            Some(AgentSetupEditTarget::Existing(id)) => {
                self.closing_snapshot = self.active_config().clone();
                Some(id)
            }
            None => None,
        };
        self.open = false;
        self.edit_target = None;
        self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
        let ms = Self::duration_for(mode, AGENT_SETUP_CLOSE_FLUID_MS);
        self.popover_track.set(0.0, now, ms, reduced);
        committed_id
    }

    /// Closes/dismisses the editor. Cancels any pending AddingNew draft without modifying the chain;
    /// preserves saved edits for Existing members.
    pub(crate) fn close(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if !self.open {
            return false;
        }
        self.closing_snapshot = self.active_config().clone();
        if self.edit_target == Some(AgentSetupEditTarget::AddingNew) {
            self.pending_new_config = AgentSetupConfig::default();
        }
        self.open = false;
        self.edit_target = None;
        self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
        let ms = Self::duration_for(mode, AGENT_SETUP_CLOSE_FLUID_MS);
        self.popover_track.set(0.0, now, ms, reduced);
        true
    }

    /// Reorders a chain member left (`delta = -1`) or right (`delta = +1`), keeping stable IDs
    /// and independent configs intact while triggering reposition and reconnect animations.
    pub(crate) fn move_member(
        &mut self,
        id: u64,
        delta: isize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(idx) = self.member_index(id) else {
            return false;
        };
        let target_isize = idx as isize + delta;
        if target_isize < 0 || target_isize >= self.chain.len() as isize || delta == 0 {
            return false;
        }
        let target = target_isize as usize;
        let displaced_id = self.chain[target].id;
        self.chain.swap(idx, target);
        if self.edit_target == Some(AgentSetupEditTarget::Existing(id)) {
            self.last_anchor_slot = Some(target);
        }

        let shift_ms = Self::duration_for(mode, CHAIN_REPOSITION_FLUID_MS);
        let moved_sign = if delta > 0 { -1.0 } else { 1.0 };
        let displaced_sign = -moved_sign;
        let mut moved_track = ScalarTrack::settled(0.0);
        moved_track.restart(1.0, 0.0, now, shift_ms, reduced);
        self.chip_shift_tracks.insert(id, (moved_sign, moved_track));
        let mut displaced_track = ScalarTrack::settled(0.0);
        displaced_track.restart(1.0, 0.0, now, shift_ms, reduced);
        self.chip_shift_tracks
            .insert(displaced_id, (displaced_sign, displaced_track));

        // Pulse every newly connected adjacent link affected by the swap.
        let low = idx.min(target);
        let high = idx.max(target);
        let start_link = low.saturating_sub(1);
        let end_link = (high + 1).min(self.chain.len().saturating_sub(1));
        for link_i in start_link..=end_link {
            if link_i + 1 < self.chain.len() {
                let left_id = self.chain[link_i].id;
                let right_id = self.chain[link_i + 1].id;
                self.trigger_connector_reconnect(left_id, right_id, now, mode, reduced);
            }
        }
        true
    }

    pub(crate) fn move_active_left(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(AgentSetupEditTarget::Existing(id)) = self.edit_target else {
            return false;
        };
        self.move_member(id, -1, now, mode, reduced)
    }

    pub(crate) fn move_active_right(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(AgentSetupEditTarget::Existing(id)) = self.edit_target else {
            return false;
        };
        self.move_member(id, 1, now, mode, reduced)
    }

    /// Removes a chain member by stable ID, closes its editor if active, and animates gap-close
    /// repositioning plus connector reconnection between newly adjacent neighbors.
    pub(crate) fn remove_member(
        &mut self,
        id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(idx) = self.member_index(id) else {
            return false;
        };
        let removed = self.chain.remove(idx);
        self.closing_snapshot = removed.config;
        self.chip_hover_tracks.remove(&id);
        self.chip_entry_tracks.remove(&id);
        self.chip_shift_tracks.remove(&id);
        self.connector_reconnect_tracks
            .retain(|&(l, r), _| l != id && r != id);
        if self.hovered_member_id == Some(id) {
            self.hovered_member_id = None;
        }

        let shift_ms = Self::duration_for(mode, CHAIN_REPOSITION_FLUID_MS);
        for member in self.chain.iter().skip(idx) {
            let mut shift = ScalarTrack::settled(0.0);
            shift.restart(1.0, 0.0, now, shift_ms, reduced);
            self.chip_shift_tracks.insert(member.id, (1.0, shift));
        }
        if idx > 0 && idx < self.chain.len() {
            let left_id = self.chain[idx - 1].id;
            let right_id = self.chain[idx].id;
            self.trigger_connector_reconnect(left_id, right_id, now, mode, reduced);
        }

        if self.edit_target == Some(AgentSetupEditTarget::Existing(id)) {
            self.open = false;
            self.edit_target = None;
            self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
            let close_ms = Self::duration_for(mode, AGENT_SETUP_CLOSE_FLUID_MS);
            self.popover_track.set(0.0, now, close_ms, reduced);
        }
        true
    }

    pub(crate) fn remove_active_agent(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(AgentSetupEditTarget::Existing(id)) = self.edit_target else {
            return false;
        };
        self.remove_member(id, now, mode, reduced)
    }

    fn trigger_connector_reconnect(
        &mut self,
        left_id: u64,
        right_id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        let ms = Self::duration_for(mode, CHAIN_RECONNECT_FLUID_MS);
        let mut track = ScalarTrack::settled(0.0);
        track.restart(1.0, 0.0, now, ms, reduced);
        self.connector_reconnect_tracks
            .insert((left_id, right_id), track);
    }

    pub(crate) fn set_member_hover(
        &mut self,
        id: u64,
        hovered: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if hovered {
            self.hovered_member_id = Some(id);
        } else if self.hovered_member_id == Some(id) {
            self.hovered_member_id = None;
        }
        let target = if hovered { 1.0 } else { 0.0 };
        let ms = Self::duration_for(
            mode,
            if hovered {
                CHAIN_HOVER_IN_FLUID_MS
            } else {
                CHAIN_HOVER_OUT_FLUID_MS
            },
        );
        let track = self
            .chip_hover_tracks
            .entry(id)
            .or_insert_with(|| ScalarTrack::settled(0.0));
        if (track.target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && track.is_animating(now, reduced))
        {
            track.set(target, now, ms, reduced);
            true
        } else {
            false
        }
    }

    pub(crate) fn sample_member_hover(
        &self,
        id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        let Some(track) = self.chip_hover_tracks.get(&id) else {
            return 0.0;
        };
        if mode == ShellMotionMode::Crisp || reduced {
            return track.target().clamp(0.0, 1.0);
        }
        track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn sample_adjacent_link_hover(
        &self,
        left_id: u64,
        right_id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        let left = self.sample_member_hover(left_id, now, mode, reduced);
        let right = self.sample_member_hover(right_id, now, mode, reduced);
        left.max(right)
    }

    pub(crate) fn sample_chip_entry(
        &self,
        id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        let Some(track) = self.chip_entry_tracks.get(&id) else {
            return 1.0;
        };
        if mode == ShellMotionMode::Crisp || reduced {
            return 1.0;
        }
        track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn sample_chip_shift(
        &self,
        id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        let Some(&(sign, ref track)) = self.chip_shift_tracks.get(&id) else {
            return 0.0;
        };
        if mode == ShellMotionMode::Crisp || reduced {
            return 0.0;
        }
        (sign * track.sample(now, reduced).clamp(0.0, 1.0)).clamp(-1.0, 1.0)
    }

    pub(crate) fn sample_connector_reconnect(
        &self,
        left_id: u64,
        right_id: u64,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        let Some(track) = self.connector_reconnect_tracks.get(&(left_id, right_id)) else {
            return 0.0;
        };
        if mode == ShellMotionMode::Crisp || reduced {
            return 0.0;
        }
        track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn set_add_btn_hover(
        &mut self,
        hovered: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let target = if hovered { 1.0 } else { 0.0 };
        let ms = Self::duration_for(
            mode,
            if hovered {
                CHAIN_HOVER_IN_FLUID_MS
            } else {
                CHAIN_HOVER_OUT_FLUID_MS
            },
        );
        let mut changed = false;
        if (self.add_btn_hover_track.target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.add_btn_hover_track.is_animating(now, reduced))
        {
            self.add_btn_hover_track.set(target, now, ms, reduced);
            changed = true;
        }
        if !hovered && self.set_add_btn_press(false, now, mode, reduced) {
            changed = true;
        }
        changed
    }

    pub(crate) fn set_add_btn_press(
        &mut self,
        pressed: bool,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let target = if pressed { 1.0 } else { 0.0 };
        let ms = Self::duration_for(mode, if pressed { 75.0 } else { 150.0 });
        if (self.add_btn_press_track.target() - target).abs() >= 1e-4
            || ((ms == 0.0 || reduced) && self.add_btn_press_track.is_animating(now, reduced))
        {
            self.add_btn_press_track.set(target, now, ms, reduced);
            true
        } else {
            false
        }
    }

    pub(crate) fn sample_add_btn_hover_press(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> (f32, f32) {
        if mode == ShellMotionMode::Crisp || reduced {
            return (
                self.add_btn_hover_track.target().clamp(0.0, 1.0),
                self.add_btn_press_track.target().clamp(0.0, 1.0),
            );
        }
        (
            self.add_btn_hover_track.sample(now, reduced).clamp(0.0, 1.0),
            self.add_btn_press_track.sample(now, reduced).clamp(0.0, 1.0),
        )
    }

    pub(crate) fn clear_chain_hover_states(&mut self) {
        self.hovered_member_id = None;
        for track in self.chip_hover_tracks.values_mut() {
            track.reset();
        }
        self.add_btn_hover_track.reset();
        self.add_btn_press_track.reset();
    }

    pub(crate) fn set_nested(
        &mut self,
        next: AgentSetupNestedSurface,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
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

        let role_ms = Self::duration_for(
            mode,
            if role_target > 0.5 {
                AGENT_SETUP_DROPDOWN_OPEN_FLUID_MS
            } else {
                AGENT_SETUP_DROPDOWN_CLOSE_FLUID_MS
            },
        );
        let model_ms = Self::duration_for(
            mode,
            if model_target > 0.5 {
                AGENT_SETUP_DROPDOWN_OPEN_FLUID_MS
            } else {
                AGENT_SETUP_DROPDOWN_CLOSE_FLUID_MS
            },
        );
        let overflow_ms = Self::duration_for(
            mode,
            if overflow_target > 0.5 {
                AGENT_SETUP_OVERFLOW_OPEN_FLUID_MS
            } else {
                AGENT_SETUP_OVERFLOW_CLOSE_FLUID_MS
            },
        );

        self.role_dropdown_track.set(role_target, now, role_ms, reduced);
        self.model_dropdown_track.set(model_target, now, model_ms, reduced);
        self.overflow_track.set(overflow_target, now, overflow_ms, reduced);

        match next {
            AgentSetupNestedSurface::RoleDropdown => {
                let presets = agent_role_presets();
                let preset_id = self.active_config().preset_id;
                self.highlighted_role_idx = preset_id
                    .and_then(|id| presets.iter().position(|p| p.id == id))
                    .unwrap_or(0);
            }
            AgentSetupNestedSurface::ModelDropdown => {
                self.model_search_query.clear();
                self.model_provider_filter = ModelProviderFilter::All;
                let entries = self.filtered_models();
                let active_model = self.active_config().model.clone();
                self.highlighted_model_idx = entries
                    .iter()
                    .position(|e| match e {
                        ModelPickerEntry::Catalog(spec) => {
                            spec.matches_id(active_model.effective_pi_model())
                                || spec.display_name == active_model.display_name
                        }
                        ModelPickerEntry::CustomId { .. } => false,
                    })
                    .unwrap_or(0);
            }
            AgentSetupNestedSurface::None | AgentSetupNestedSurface::OverflowMenu => {
                self.model_search_query.clear();
            }
        }
    }

    pub(crate) fn close_nested(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if self.nested == AgentSetupNestedSurface::None {
            return false;
        }
        self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
        true
    }

    pub(crate) fn toggle_nested(
        &mut self,
        target: AgentSetupNestedSurface,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) {
        let next = if self.nested == target {
            AgentSetupNestedSurface::None
        } else {
            target
        };
        self.set_nested(next, now, mode, reduced);
    }

    pub(crate) fn set_name(&mut self, raw: &str) {
        if let Some(cfg) = self.active_config_mut() {
            cfg.name = raw.to_string();
        }
    }

    pub(crate) fn set_job(&mut self, raw: &str) {
        if let Some(cfg) = self.active_config_mut() {
            cfg.job = raw.to_string();
        }
    }

    pub(crate) fn apply_role_preset(
        &mut self,
        flat_idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let presets = agent_role_presets();
        let Some(preset) = presets.get(flat_idx) else {
            return false;
        };
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        cfg.preset_id = Some(preset.id);
        cfg.name = preset.label.to_string();
        cfg.job = preset.brief.to_string();
        cfg.model = preset.model.clone();
        cfg.is_custom_model = false;
        cfg.effort = preset.effort;
        cfg.min_workers = preset
            .min_workers
            .clamp(AGENT_SETUP_MIN_WORKERS, AGENT_SETUP_MAX_WORKERS);
        cfg.max_workers = preset
            .max_workers
            .clamp(cfg.min_workers, AGENT_SETUP_MAX_WORKERS);
        cfg.sandbox = preset.sandbox;
        cfg.trigger = preset.trigger;
        let next_effort = cfg.effort;
        self.highlighted_role_idx = flat_idx;

        let effort_ms = Self::duration_for(mode, AGENT_SETUP_EFFORT_FLUID_MS);
        self.effort_track
            .set(effort_norm(next_effort), now, effort_ms, reduced);
        self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
        true
    }

    pub(crate) fn move_role_highlight(&mut self, delta: isize) -> bool {
        if self.nested != AgentSetupNestedSurface::RoleDropdown {
            return false;
        }
        let len = agent_role_presets().len() as isize;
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

    pub(crate) fn confirm_role_highlight(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if self.nested != AgentSetupNestedSurface::RoleDropdown {
            return false;
        }
        self.apply_role_preset(self.highlighted_role_idx, now, mode, reduced)
    }

    pub(crate) fn filtered_models(&self) -> Vec<ModelPickerEntry> {
        filter_model_catalog(
            &self.catalog,
            self.model_provider_filter,
            &self.model_search_query,
            self.active_config().model.provider,
        )
    }

    pub(crate) fn set_model_provider_filter(&mut self, filter: ModelProviderFilter) -> bool {
        if self.model_provider_filter == filter {
            return false;
        }
        self.model_provider_filter = filter;
        self.highlighted_model_idx = 0;
        true
    }

    pub(crate) fn set_model_search_query(&mut self, raw: &str) -> bool {
        if self.model_search_query == raw {
            return false;
        }
        self.model_search_query = raw.to_string();
        self.highlighted_model_idx = 0;
        true
    }

    pub(crate) fn move_model_highlight(&mut self, delta: isize) -> bool {
        if self.nested != AgentSetupNestedSurface::ModelDropdown {
            return false;
        }
        let entries = self.filtered_models();
        let len = entries.len() as isize;
        if len == 0 {
            return false;
        }
        let clamped_cur = self.highlighted_model_idx.min(entries.len() - 1) as isize;
        let next = (clamped_cur + delta).rem_euclid(len) as usize;
        if next == self.highlighted_model_idx {
            return false;
        }
        self.highlighted_model_idx = next;
        true
    }

    pub(crate) fn select_model_entry(
        &mut self,
        idx: usize,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let entries = self.filtered_models();
        let Some(entry) = entries.get(idx).cloned() else {
            return false;
        };
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        match entry {
            ModelPickerEntry::Catalog(spec) => {
                cfg.model = spec;
                cfg.is_custom_model = false;
            }
            ModelPickerEntry::CustomId { id, provider } => {
                cfg.model = ModelSpec::custom(id, provider);
                cfg.is_custom_model = true;
            }
        }
        self.highlighted_model_idx = idx;
        self.set_nested(AgentSetupNestedSurface::None, now, mode, reduced);
        true
    }

    pub(crate) fn confirm_model_highlight(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        if self.nested != AgentSetupNestedSurface::ModelDropdown {
            return false;
        }
        let entries = self.filtered_models();
        if entries.is_empty() {
            return false;
        }
        let idx = self.highlighted_model_idx.min(entries.len() - 1);
        self.select_model_entry(idx, now, mode, reduced)
    }

    pub(crate) fn set_effort(
        &mut self,
        effort: EffortLevel,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        if cfg.effort == effort {
            return false;
        }
        cfg.effort = effort;
        let ms = Self::duration_for(mode, AGENT_SETUP_EFFORT_FLUID_MS);
        self.effort_track.set(effort_norm(effort), now, ms, reduced);
        true
    }

    pub(crate) fn toggle_ultracode(
        &mut self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> bool {
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        cfg.ultracode = !cfg.ultracode;
        let active = cfg.ultracode;
        let ms = Self::duration_for(mode, AGENT_SETUP_ULTRACODE_FLUID_MS);
        self.ultracode_track
            .set(if active { 1.0 } else { 0.0 }, now, ms, reduced);
        true
    }

    pub(crate) fn step_min_workers(&mut self, delta: i8) -> bool {
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        let next = (cfg.min_workers as i16 + delta as i16)
            .clamp(AGENT_SETUP_MIN_WORKERS as i16, AGENT_SETUP_MAX_WORKERS as i16) as u8;
        if next == cfg.min_workers {
            return false;
        }
        cfg.min_workers = next;
        if cfg.max_workers < next {
            cfg.max_workers = next;
        }
        true
    }

    pub(crate) fn step_max_workers(&mut self, delta: i8) -> bool {
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        let next = (cfg.max_workers as i16 + delta as i16)
            .clamp(AGENT_SETUP_MIN_WORKERS as i16, AGENT_SETUP_MAX_WORKERS as i16) as u8;
        if next == cfg.max_workers {
            return false;
        }
        cfg.max_workers = next;
        if cfg.min_workers > next {
            cfg.min_workers = next;
        }
        true
    }

    pub(crate) fn toggle_advanced(&mut self, now: Instant, mode: ShellMotionMode, reduced: bool) {
        self.advanced_open = !self.advanced_open;
        let ms = Self::duration_for(
            mode,
            if self.advanced_open {
                AGENT_SETUP_ADVANCED_OPEN_FLUID_MS
            } else {
                AGENT_SETUP_ADVANCED_CLOSE_FLUID_MS
            },
        );
        self.advanced_track.set(
            if self.advanced_open { 1.0 } else { 0.0 },
            now,
            ms,
            reduced,
        );
    }

    pub(crate) fn set_sandbox(&mut self, sandbox: SandboxMode) -> bool {
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        if cfg.sandbox == sandbox {
            return false;
        }
        cfg.sandbox = sandbox;
        true
    }

    pub(crate) fn set_trigger(&mut self, trigger: HandoffTrigger) -> bool {
        let Some(cfg) = self.active_config_mut() else {
            return false;
        };
        if cfg.trigger == trigger {
            return false;
        }
        cfg.trigger = trigger;
        true
    }

    pub(crate) fn popover_visuals(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> OverlayTransitionVisuals {
        compute_overlay_visuals(
            self.open,
            &self.popover_track,
            now,
            mode,
            reduced,
            AGENT_SETUP_SLIDE_PX,
        )
    }

    pub(crate) fn role_dropdown_progress(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode == ShellMotionMode::Crisp || reduced {
            return if self.nested == AgentSetupNestedSurface::RoleDropdown {
                1.0
            } else {
                0.0
            };
        }
        self.role_dropdown_track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn model_dropdown_progress(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode == ShellMotionMode::Crisp || reduced {
            return if self.nested == AgentSetupNestedSurface::ModelDropdown {
                1.0
            } else {
                0.0
            };
        }
        self.model_dropdown_track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn overflow_progress(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode == ShellMotionMode::Crisp || reduced {
            return if self.nested == AgentSetupNestedSurface::OverflowMenu {
                1.0
            } else {
                0.0
            };
        }
        self.overflow_track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn effort_position(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode == ShellMotionMode::Crisp || reduced {
            return effort_index(self.active_config().effort) as f32;
        }
        self.effort_track.sample(now, reduced).clamp(0.0, 1.0) * 4.0
    }

    pub(crate) fn ultracode_progress(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode == ShellMotionMode::Crisp || reduced {
            return if self.active_config().ultracode {
                1.0
            } else {
                0.0
            };
        }
        self.ultracode_track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn advanced_progress(
        &self,
        now: Instant,
        mode: ShellMotionMode,
        reduced: bool,
    ) -> f32 {
        if mode == ShellMotionMode::Crisp || reduced {
            return if self.advanced_open { 1.0 } else { 0.0 };
        }
        self.advanced_track.sample(now, reduced).clamp(0.0, 1.0)
    }

    pub(crate) fn is_animating(&self, now: Instant, mode: ShellMotionMode, reduced: bool) -> bool {
        if mode != ShellMotionMode::Fluid || reduced {
            return false;
        }
        self.popover_track.is_animating(now, reduced)
            || self.role_dropdown_track.is_animating(now, reduced)
            || self.model_dropdown_track.is_animating(now, reduced)
            || self.overflow_track.is_animating(now, reduced)
            || self.effort_track.is_animating(now, reduced)
            || self.ultracode_track.is_animating(now, reduced)
            || self.advanced_track.is_animating(now, reduced)
            || self.add_btn_hover_track.is_animating(now, reduced)
            || self.add_btn_press_track.is_animating(now, reduced)
            || self
                .chip_hover_tracks
                .values()
                .any(|t| t.is_animating(now, reduced))
            || self
                .chip_entry_tracks
                .values()
                .any(|t| t.is_animating(now, reduced))
            || self
                .chip_shift_tracks
                .values()
                .any(|(_, t)| t.is_animating(now, reduced))
            || self
                .connector_reconnect_tracks
                .values()
                .any(|t| t.is_animating(now, reduced))
    }

    pub(crate) fn snap_to_target(&mut self) {
        let active_effort = self.active_config().effort;
        let active_ultra = self.active_config().ultracode;
        self.popover_track.snap_to(if self.open { 1.0 } else { 0.0 });
        self.role_dropdown_track.snap_to(
            if self.nested == AgentSetupNestedSurface::RoleDropdown {
                1.0
            } else {
                0.0
            },
        );
        self.model_dropdown_track.snap_to(
            if self.nested == AgentSetupNestedSurface::ModelDropdown {
                1.0
            } else {
                0.0
            },
        );
        self.overflow_track.snap_to(
            if self.nested == AgentSetupNestedSurface::OverflowMenu {
                1.0
            } else {
                0.0
            },
        );
        self.effort_track.snap_to(effort_norm(active_effort));
        self.ultracode_track
            .snap_to(if active_ultra { 1.0 } else { 0.0 });
        self.advanced_track
            .snap_to(if self.advanced_open { 1.0 } else { 0.0 });
        self.add_btn_hover_track.snap_to_target();
        self.add_btn_press_track.reset();
        for track in self.chip_hover_tracks.values_mut() {
            track.snap_to_target();
        }
        for track in self.chip_entry_tracks.values_mut() {
            track.snap_to(1.0);
        }
        for (_, track) in self.chip_shift_tracks.values_mut() {
            track.snap_to(0.0);
        }
        for track in self.connector_reconnect_tracks.values_mut() {
            track.snap_to(0.0);
        }
    }

    /// Resets transient overlay state when switching tabs or leaving the lab,
    /// while preserving all saved chain members and their independent configs.
    pub(crate) fn reset_overlay(&mut self) {
        if self.edit_target == Some(AgentSetupEditTarget::AddingNew) {
            self.pending_new_config = AgentSetupConfig::default();
        }
        self.open = false;
        self.edit_target = None;
        self.nested = AgentSetupNestedSurface::None;
        self.model_search_query.clear();
        self.popover_track.reset();
        self.role_dropdown_track.reset();
        self.model_dropdown_track.reset();
        self.overflow_track.reset();
        let active_effort = self.active_config().effort;
        let active_ultra = self.active_config().ultracode;
        self.effort_track.snap_to(effort_norm(active_effort));
        self.ultracode_track
            .snap_to(if active_ultra { 1.0 } else { 0.0 });
        self.advanced_track
            .snap_to(if self.advanced_open { 1.0 } else { 0.0 });
        self.clear_chain_hover_states();
        self.chip_entry_tracks.clear();
        self.chip_shift_tracks.clear();
        self.connector_reconnect_tracks.clear();
    }
}

pub(crate) struct AgentSetupInputsBundle {
    pub(crate) name_input: Entity<InputState>,
    pub(crate) job_input: Entity<InputState>,
    pub(crate) model_search_input: Entity<InputState>,
    pub(crate) subscriptions: Vec<Subscription>,
}

pub(crate) fn init_agent_setup_inputs(
    window: &mut Window,
    cx: &mut Context<PlaygroundApp>,
) -> AgentSetupInputsBundle {
    let default_cfg = AgentSetupConfig::default();

    let name_input = cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder("Agent name");
        input.set_value(default_cfg.name.clone(), window, cx);
        input
    });
    let job_input = cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder("What this agent owns…");
        input.set_value(default_cfg.job.clone(), window, cx);
        input
    });
    let model_search_input = cx.new(|cx| {
        InputState::new(window, cx).placeholder("Search models or type custom ID…")
    });

    let name_sub = cx.subscribe_in(
        &name_input,
        window,
        |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                if this.agent_setup_inputs_syncing
                    || !this.motion_lab.full_window
                    || !this.motion_lab.is_agent_setup_open()
                {
                    return;
                }
                let raw = state.read(cx).value().to_string();
                this.motion_lab.agent_setup.set_name(&raw);
                cx.notify();
            }
        },
    );

    let job_sub = cx.subscribe_in(
        &job_input,
        window,
        |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                if this.agent_setup_inputs_syncing
                    || !this.motion_lab.full_window
                    || !this.motion_lab.is_agent_setup_open()
                {
                    return;
                }
                let raw = state.read(cx).value().to_string();
                this.motion_lab.agent_setup.set_job(&raw);
                cx.notify();
            }
        },
    );

    let model_search_sub = cx.subscribe_in(
        &model_search_input,
        window,
        |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                if this.agent_setup_inputs_syncing
                    || !this.motion_lab.full_window
                    || !this.motion_lab.is_agent_setup_open()
                {
                    return;
                }
                let raw = state.read(cx).value().to_string();
                if this.motion_lab.agent_setup.set_model_search_query(&raw) {
                    this.agent_setup_model_list_scroll
                        .set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
            }
        },
    );

    AgentSetupInputsBundle {
        name_input,
        job_input,
        model_search_input,
        subscriptions: vec![name_sub, job_sub, model_search_sub],
    }
}

impl PlaygroundApp {
    pub(crate) fn sync_agent_setup_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_cfg = self.motion_lab.agent_setup.active_config();
        let name = active_cfg.name.clone();
        let job = active_cfg.job.clone();
        let search = self.motion_lab.agent_setup.model_search_query.clone();
        self.agent_setup_inputs_syncing = true;
        self.agent_setup_name_input
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.agent_setup_job_input
            .update(cx, |input, cx| input.set_value(job, window, cx));
        self.agent_setup_model_search_input
            .update(cx, |input, cx| input.set_value(search, window, cx));
        self.agent_setup_inputs_syncing = false;
    }

    pub(crate) fn sync_agent_setup_model_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.motion_lab.agent_setup.model_search_query.clone();
        self.agent_setup_inputs_syncing = true;
        self.agent_setup_model_search_input
            .update(cx, |input, cx| input.set_value(search, window, cx));
        self.agent_setup_inputs_syncing = false;
    }

    fn capture_agent_setup_prior_focus(
        &mut self,
        now: Instant,
        reduced: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.motion_lab.is_agent_setup_open() {
            return;
        }
        let prior = if self.motion_lab.is_model_popover_open() {
            let _ = self.motion_lab.close_model_popover(now, reduced);
            self.motion_lab
                .set_shell_control_press(ShellControl::ComposerModel, false, now, reduced);
            self.model_popover_prior_focus
        } else {
            self.capture_prior_focus(window, cx)
        };
        self.agent_setup_prior_focus = prior;
    }

    pub(crate) fn motion_lab_open_agent_member(
        &mut self,
        member_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.motion_lab.full_window {
            return;
        }
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        self.capture_agent_setup_prior_focus(now, reduced, window, cx);
        if self
            .motion_lab
            .open_agent_setup_for_member(member_id, now, reduced)
        {
            self.sync_agent_setup_inputs(window, cx);
            self.agent_setup_scroll_handle
                .set_offset(point(px(0.), px(0.)));
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn motion_lab_toggle_agent_member(
        &mut self,
        member_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.motion_lab.is_agent_setup_open()
            && self.motion_lab.agent_setup.edit_target
                == Some(AgentSetupEditTarget::Existing(member_id))
        {
            self.motion_lab_dismiss_agent_setup(window, cx);
        } else {
            self.motion_lab_open_agent_member(member_id, window, cx);
        }
    }

    pub(crate) fn motion_lab_open_add_agent(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.motion_lab.full_window {
            return;
        }
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        self.capture_agent_setup_prior_focus(now, reduced, window, cx);
        self.motion_lab.open_agent_setup_add_new(now, reduced);
        self.sync_agent_setup_inputs(window, cx);
        self.agent_setup_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn motion_lab_toggle_add_agent(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.motion_lab.is_agent_setup_open() && self.motion_lab.agent_setup.is_adding_new() {
            self.motion_lab_dismiss_agent_setup(window, cx);
        } else {
            self.motion_lab_open_add_agent(window, cx);
        }
    }

    pub(crate) fn motion_lab_commit_agent_setup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if self.motion_lab.commit_agent_setup(now, reduced).is_none() {
            return false;
        }
        self.motion_lab
            .agent_setup
            .set_add_btn_press(false, now, mode, reduced);
        let target = self.agent_setup_prior_focus;
        self.restore_focus_for_target(target, window, cx);
        cx.notify();
        true
    }

    pub(crate) fn motion_lab_dismiss_agent_setup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if !self.motion_lab.close_agent_setup(now, reduced) {
            return false;
        }
        self.motion_lab
            .agent_setup
            .set_add_btn_press(false, now, mode, reduced);
        let target = self.agent_setup_prior_focus;
        self.restore_focus_for_target(target, window, cx);
        cx.notify();
        true
    }

    pub(crate) fn motion_lab_move_active_agent(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        let moved = if delta < 0 {
            self.motion_lab
                .agent_setup
                .move_active_left(now, mode, reduced)
        } else {
            self.motion_lab
                .agent_setup
                .move_active_right(now, mode, reduced)
        };
        if moved {
            cx.notify();
        }
    }

    pub(crate) fn motion_lab_remove_active_agent(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if self
            .motion_lab
            .agent_setup
            .remove_active_agent(now, mode, reduced)
        {
            let target = self.agent_setup_prior_focus;
            self.restore_focus_for_target(target, window, cx);
            cx.notify();
        }
    }

    pub(crate) fn motion_lab_dismiss_agent_setup_nested(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;
        if self.motion_lab.agent_setup.close_nested(now, mode, reduced) {
            self.sync_agent_setup_model_search_input(window, cx);
            window.focus(&self.focus_handle, cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(crate) fn motion_lab_handle_agent_setup_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.motion_lab.full_window {
            return false;
        }
        match resolve_agent_setup_escape(
            self.motion_lab.agent_setup.open,
            self.motion_lab.agent_setup.nested,
        ) {
            AgentSetupEscapeStep::NotOpen => false,
            AgentSetupEscapeStep::CloseOverflowMenu
            | AgentSetupEscapeStep::CloseRoleDropdown
            | AgentSetupEscapeStep::CloseModelDropdown => {
                self.motion_lab_dismiss_agent_setup_nested(window, cx)
            }
            AgentSetupEscapeStep::CloseAgentSetupPopover => {
                self.motion_lab_dismiss_agent_setup(window, cx)
            }
        }
    }

    pub(crate) fn handle_agent_setup_key_intent(
        &mut self,
        intent: AgentSetupKeyIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let mode = self.motion_lab.shell_mode;

        match intent {
            AgentSetupKeyIntent::ToggleCommandPalette => {
                window.prevent_default();
                cx.stop_propagation();
                self.toggle_command_palette(window, cx);
            }
            AgentSetupKeyIntent::ToggleSidebar => {
                window.prevent_default();
                cx.stop_propagation();
                let vw: f32 = window.viewport_size().width.into();
                if vw < NARROW_BREAKPOINT_PX
                    && !self.motion_lab.sidebar_open
                    && self.motion_lab.is_agent_setup_open()
                {
                    self.motion_lab_dismiss_agent_setup(window, cx);
                }
                self.motion_lab_toggle_sidebar(cx);
            }
            AgentSetupKeyIntent::DismissNested => {
                window.prevent_default();
                cx.stop_propagation();
                self.motion_lab_dismiss_agent_setup_nested(window, cx);
            }
            AgentSetupKeyIntent::DismissPopover => {
                window.prevent_default();
                cx.stop_propagation();
                self.motion_lab_dismiss_agent_setup(window, cx);
            }
            AgentSetupKeyIntent::RoleMoveSelection(delta) => {
                window.prevent_default();
                cx.stop_propagation();
                if self.motion_lab.agent_setup.move_role_highlight(delta) {
                    cx.notify();
                }
            }
            AgentSetupKeyIntent::RoleConfirm => {
                window.prevent_default();
                cx.stop_propagation();
                if self
                    .motion_lab
                    .agent_setup
                    .confirm_role_highlight(now, mode, reduced)
                {
                    self.sync_agent_setup_inputs(window, cx);
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
            }
            AgentSetupKeyIntent::ModelMoveSelection(delta) => {
                window.prevent_default();
                cx.stop_propagation();
                if self.motion_lab.agent_setup.move_model_highlight(delta) {
                    cx.notify();
                }
            }
            AgentSetupKeyIntent::ModelConfirm => {
                window.prevent_default();
                cx.stop_propagation();
                if self
                    .motion_lab
                    .agent_setup
                    .confirm_model_highlight(now, mode, reduced)
                {
                    self.sync_agent_setup_model_search_input(window, cx);
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                }
            }
            AgentSetupKeyIntent::Passthrough => {}
        }
    }

    pub(crate) fn render_shell_agent_setup_backdrop(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.motion_lab.full_window || !self.motion_lab.is_agent_setup_open() {
            return None;
        }
        Some(
            deferred(
                div()
                    .id("motion-shell-agent-setup-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.motion_lab_dismiss_agent_setup(window, cx);
                    })),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_shell_agent_chain_row(
        &self,
        p: &OledPalette,
        geom: ShellFrameGeometry,
        toolbar_layout: ComposerToolbarLayout,
        shell_working: bool,
        now: Instant,
        reduced: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lab = &self.motion_lab;
        let setup = &lab.agent_setup;
        let mode = lab.shell_mode;
        let vis = setup.popover_visuals(now, mode, reduced);
        let selected_ink = accent_label_ink(p);
        let chain_empty = setup.chain.is_empty();
        let connector_w = toolbar_layout.connector_w_px;
        let lead_conn_w = if chain_empty { 0.0 } else { connector_w };

        let vw: f32 = window.viewport_size().width.into();
        let vh: f32 = window.viewport_size().height.into();
        let scroll_x: f32 = self.agent_chain_scroll_handle.offset().x.into();
        let icon_stride = AGENT_ICON_TILE_SIZE_PX + connector_w;
        let visible_agents_w = toolbar_layout
            .agents_content_w_px
            .min(toolbar_layout.agent_viewport_max_w_px);
        let add_anchor_x = lead_conn_w + visible_agents_w + toolbar_layout.pre_add_connector_w_px;
        let max_icon_anchor = (lead_conn_w + visible_agents_w - AGENT_ICON_TILE_SIZE_PX).max(0.0);
        let anchor_rel_x = match setup.edit_target {
            Some(AgentSetupEditTarget::Existing(id)) => {
                let idx = setup.member_index(id).unwrap_or(0);
                (lead_conn_w + idx as f32 * icon_stride + scroll_x).clamp(0.0, max_icon_anchor)
            }
            Some(AgentSetupEditTarget::AddingNew) => add_anchor_x,
            None => match setup.last_anchor_slot {
                Some(idx) => {
                    (lead_conn_w + idx as f32 * icon_stride + scroll_x).clamp(0.0, max_icon_anchor)
                }
                None => add_anchor_x,
            },
        };
        let pop_geom = compute_agent_setup_popover_geometry_with_origin(
            vw,
            vh,
            geom,
            toolbar_layout.estimated_model_pill_w_px(),
            anchor_rel_x,
        );

        let flow_mode = resolve_chain_flow_mode(
            lab.full_window,
            setup.chain.len(),
            mode,
            shell_working,
            reduced,
        );

        let lead_connector = setup.chain.first().map(|first| {
            let first_hover = setup.sample_member_hover(first.id, now, mode, reduced);
            self.render_agent_chain_connector(
                p,
                0,
                0,
                first.id,
                flow_mode,
                shell_working,
                first_hover,
                0.0,
                connector_w,
                reduced,
            )
        });

        let mut chain_items: Vec<AnyElement> = Vec::with_capacity(setup.chain.len() * 2);
        for (idx, member) in setup.chain.iter().enumerate() {
            if idx > 0 {
                let left_id = setup.chain[idx - 1].id;
                let right_id = member.id;
                let adj_hover = setup.sample_adjacent_link_hover(left_id, right_id, now, mode, reduced);
                let reconnect_t =
                    setup.sample_connector_reconnect(left_id, right_id, now, mode, reduced);
                chain_items.push(self.render_agent_chain_connector(
                    p,
                    idx,
                    left_id,
                    right_id,
                    flow_mode,
                    shell_working,
                    adj_hover,
                    reconnect_t,
                    connector_w,
                    reduced,
                ));
            }
            chain_items.push(self.render_agent_chain_chip(
                p,
                member,
                shell_working,
                now,
                reduced,
                cx,
            ));
        }

        let add_open = setup.open && setup.is_adding_new();
        let (add_h, add_d) = setup.sample_add_btn_hover_press(now, mode, reduced);
        let add_base_bg = if add_open { p.signal_soft } else { p.bg_2 };
        let add_vis = compute_shell_control_visuals(
            add_base_bg,
            p.hover,
            add_h,
            add_d,
            mode,
            reduced,
        );
        let add_border = if add_open {
            p.signal
        } else {
            lerp_rgba(p.line_strong, p.ink_3, add_h * 0.35)
        };

        let add_btn = div()
            .id("motion-shell-agent-chain-add")
            .w(px(SHELL_COMPOSER_ADD_BTN_PX))
            .h(px(SHELL_COMPOSER_ADD_BTN_PX))
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(add_vis.bg_color)
            .border_1()
            .border_color(add_border)
            .opacity(add_vis.button_opacity)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(|window, cx| Tooltip::new("Add agent to chain").build(window, cx))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                let now = Instant::now();
                let reduced = this.state.motion_spec().is_reduced();
                let mode = this.motion_lab.shell_mode;
                if this
                    .motion_lab
                    .agent_setup
                    .set_add_btn_hover(*over, now, mode, reduced)
                {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let now = Instant::now();
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    if this
                        .motion_lab
                        .agent_setup
                        .set_add_btn_press(false, now, mode, reduced)
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let now = Instant::now();
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    if this
                        .motion_lab
                        .agent_setup
                        .set_add_btn_press(false, now, mode, reduced)
                    {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let now = Instant::now();
                    let reduced = this.state.motion_spec().is_reduced();
                    let mode = this.motion_lab.shell_mode;
                    this.motion_lab
                        .agent_setup
                        .set_add_btn_press(true, now, mode, reduced);
                    this.motion_lab_toggle_add_agent(window, cx);
                }),
            )
            .child(
                svg()
                    .path("icons/plus.svg")
                    .size(px(13.))
                    .text_color(if add_open { selected_ink } else { p.ink_2 })
                    .with_transformation(
                        Transformation::default()
                            .with_scaling(size(add_vis.icon_scale, add_vis.icon_scale))
                            .with_translation(point(px(0.), px(add_vis.icon_dy_px))),
                    ),
            );

        let pre_add_connector = div()
            .w(px(toolbar_layout.pre_add_connector_w_px))
            .h(px(1.))
            .bg(p.line_strong)
            .flex_shrink_0();

        let popover = if vis.visible {
            Some(
                deferred(self.render_agent_setup_popover(
                    p, pop_geom, vis, now, reduced, cx,
                ))
                .with_priority(5)
                .into_any_element(),
            )
        } else {
            None
        };

        div()
            .id("motion-shell-agent-chain-row")
            .relative()
            .min_w_0()
            .flex_shrink(1.0)
            .flex()
            .items_center()
            .children(lead_connector)
            .when(!chain_empty, |d| {
                d.child(
                    div()
                        .id("motion-shell-agent-chain-scroll")
                        .min_w_0()
                        .max_w(px(toolbar_layout.agent_viewport_max_w_px))
                        .flex_shrink(1.0)
                        .overflow_x_scroll()
                        .track_scroll(&self.agent_chain_scroll_handle)
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .children(chain_items),
                        ),
                )
            })
            .child(pre_add_connector)
            .child(add_btn)
            .children(popover)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_chain_chip(
        &self,
        p: &OledPalette,
        member: &AgentChainMember,
        shell_working: bool,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lab = &self.motion_lab;
        let setup = &lab.agent_setup;
        let mode = lab.shell_mode;
        let cfg = &member.config;
        let member_id = member.id;
        let fluid_micro = mode == ShellMotionMode::Fluid && !reduced;

        let is_editing =
            setup.open && setup.edit_target == Some(AgentSetupEditTarget::Existing(member_id));
        let hover_t = setup.sample_member_hover(member_id, now, mode, reduced);
        let entry_t = setup.sample_chip_entry(member_id, now, mode, reduced);
        let shift_t = setup.sample_chip_shift(member_id, now, mode, reduced);

        let base_bg = if is_editing {
            p.signal_soft
        } else {
            p.bg_2
        };
        let chip_bg = if is_editing {
            p.signal_soft
        } else {
            lerp_rgba(base_bg, p.hover, hover_t)
        };
        let idle_border = if shell_working {
            lerp_rgba(p.line_strong, p.signal, 0.28)
        } else {
            p.line_strong
        };
        let chip_border = if is_editing {
            p.signal
        } else {
            lerp_rgba(idle_border, p.signal, hover_t * 0.55)
        };

        let dx_px = if !fluid_micro {
            0.0
        } else {
            (1.0 - entry_t) * -10.0 + shift_t * 18.0
        };
        let chip_opacity = if !fluid_micro {
            1.0
        } else {
            (0.2 + 0.8 * entry_t).clamp(0.0, 1.0)
        };
        let icon_scale = if fluid_micro {
            1.0 + hover_t * 0.06
        } else {
            1.0
        };

        let tip = agent_chip_tooltip(cfg);

        div()
            .id(("motion-shell-agent-chip", member_id))
            .relative()
            .when(dx_px.abs() > 0.05, |d| d.left(px(dx_px)))
            .w(px(AGENT_ICON_TILE_SIZE_PX))
            .h(px(AGENT_ICON_TILE_SIZE_PX))
            .rounded(px(8.))
            .bg(chip_bg)
            .border_1()
            .border_color(chip_border)
            .opacity(chip_opacity)
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let now = Instant::now();
                let reduced = this.state.motion_spec().is_reduced();
                let mode = this.motion_lab.shell_mode;
                if this
                    .motion_lab
                    .agent_setup
                    .set_member_hover(member_id, *over, now, mode, reduced)
                {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.motion_lab_toggle_agent_member(member_id, window, cx);
                }),
            )
            .child(
                svg()
                    .path(provider_svg_path(cfg.model.provider))
                    .size(px(14.))
                    .text_color(p.provider_color(cfg.model.provider))
                    .flex_shrink_0()
                    .with_transformation(
                        Transformation::default().with_scaling(size(icon_scale, icon_scale)),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_chain_connector(
        &self,
        p: &OledPalette,
        link_idx: usize,
        left_id: u64,
        right_id: u64,
        flow_mode: ChainFlowMode,
        shell_working: bool,
        adj_hover: f32,
        reconnect_t: f32,
        connector_w_px: f32,
        reduced: bool,
    ) -> AnyElement {
        let total_w = connector_w_px.max(6.0);
        let rail_w = total_w;
        let work_emphasis = if shell_working { 0.55 } else { 0.0 };
        let emphasis = adj_hover.max(work_emphasis).max(reconnect_t).clamp(0.0, 1.0);
        let rail_color = lerp_rgba(p.line_strong, p.signal, emphasis);

        let mut dots: Vec<AnyElement> = Vec::new();
        if let Some(period_ms) = flow_mode.period_ms() {
            let dot_color = if flow_mode == ChainFlowMode::WorkingPulse {
                p.signal
            } else {
                lerp_rgba(
                    p.ink_2,
                    p.signal,
                    (0.55 + 0.45 * adj_hover.max(reconnect_t)).min(1.0),
                )
            };
            let glow_base = p.signal;
            let mode_tag = if flow_mode == ChainFlowMode::WorkingPulse {
                "work"
            } else {
                "idle"
            };
            for dot_idx in 0..2 {
                dots.push(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "chain-dot-{left_id}-{right_id}-{dot_idx}-{mode_tag}"
                        ))))
                        .absolute()
                        .rounded_full()
                        .bg(dot_color)
                        .with_animation(
                            ElementId::Name(SharedString::from(format!(
                                "chain-flow-{left_id}-{right_id}-{dot_idx}-{mode_tag}"
                            ))),
                            self.state
                                .motion_spec()
                                .repeating_animation(Duration::from_millis(period_ms))
                                .with_easing(|t| t),
                            move |el, delta| {
                                let sample = sample_connector_dot(
                                    delta,
                                    dot_idx,
                                    link_idx,
                                    flow_mode,
                                    adj_hover,
                                    reconnect_t,
                                    rail_w,
                                );
                                let mut glow = glow_base;
                                glow.a = sample.halo_opacity;
                                let top_px = (AGENT_ICON_TILE_SIZE_PX - sample.height_px) * 0.5;
                                el.top(px(top_px))
                                    .left(px(sample.x_px))
                                    .w(px(sample.width_px))
                                    .h(px(sample.height_px))
                                    .opacity(sample.opacity)
                                    .when(sample.halo_opacity > 0.02, |d| {
                                        d.shadow(vec![BoxShadow {
                                            color: glow.into(),
                                            offset: point(px(0.), px(0.)),
                                            blur_radius: px(4.),
                                            spread_radius: px(0.5),
                                            inset: false,
                                        }])
                                    })
                            },
                        )
                        .into_any_element(),
                );
            }
        }

        let reconnect_dot = if !reduced && reconnect_t > 0.01 {
            let progress = 1.0 - reconnect_t;
            let x = progress * (rail_w - 4.0).max(1.0);
            Some(
                div()
                    .absolute()
                    .top(px((AGENT_ICON_TILE_SIZE_PX - 3.0) * 0.5))
                    .left(px(x))
                    .w(px(4.5))
                    .h(px(3.0))
                    .rounded_full()
                    .bg(p.signal)
                    .opacity(reconnect_t.clamp(0.0, 1.0))
                    .into_any_element(),
            )
        } else {
            None
        };

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "motion-shell-agent-link-{left_id}-{right_id}"
            ))))
            .relative()
            .w(px(total_w))
            .h(px(AGENT_ICON_TILE_SIZE_PX))
            .overflow_hidden()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                div()
                    .w_full()
                    .h(px(if emphasis > 0.35 { 1.5 } else { 1.0 }))
                    .bg(rail_color),
            )
            .children(dots)
            .children(reconnect_dot)
            .into_any_element()
    }

    fn render_agent_setup_popover(
        &self,
        p: &OledPalette,
        pop_geom: AgentSetupPopoverGeometry,
        vis: OverlayTransitionVisuals,
        now: Instant,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lab = &self.motion_lab;
        let setup = &lab.agent_setup;
        let cfg = setup.active_config();
        let adding_new = setup.is_adding_new();
        let mode = lab.shell_mode;
        let selected_ink = accent_label_ink(p);
        let shadow_color = if p.is_light {
            rgba(0x12121622)
        } else {
            rgba(0x00000078)
        };

        let role_p = setup.role_dropdown_progress(now, mode, reduced);
        let model_p = setup.model_dropdown_progress(now, mode, reduced);
        let overflow_p = setup.overflow_progress(now, mode, reduced);
        let effort_pos = setup.effort_position(now, mode, reduced);
        let ultra_p = setup.ultracode_progress(now, mode, reduced);
        let adv_p = setup.advanced_progress(now, mode, reduced);

        let header = self.render_agent_setup_header(p, vis.interactive, overflow_p, cx);
        let role_section = self.render_agent_setup_role_and_job(
            p,
            vis.interactive,
            role_p,
            reduced,
            cx,
        );
        let model_section =
            self.render_agent_setup_model_section(p, vis.interactive, model_p, reduced, cx);
        let effort_section = self.render_agent_setup_effort_and_ultracode(
            p,
            pop_geom,
            vis.interactive,
            effort_pos,
            ultra_p,
            cx,
        );
        let workers_section = self.render_agent_setup_workers_section(p, vis.interactive, cx);
        let advanced_section =
            self.render_agent_setup_advanced_section(p, vis.interactive, adv_p, reduced, cx);

        let esc_hint = if setup.nested != AgentSetupNestedSurface::None {
            "Close menu"
        } else if adding_new {
            "Cancel"
        } else {
            "Close"
        };

        let footer = div()
            .w_full()
            .h(px(40.))
            .px(px(12.))
            .bg(p.bg_1)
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
                    .gap_1p5()
                    .child(kbd_chip(p, "Esc"))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.ink_3)
                            .child(esc_hint),
                    ),
            )
            .child(
                div()
                    .id("agent-setup-done-btn")
                    .h(px(26.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .bg(p.signal)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(vis.interactive, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.opacity(0.92))
                            .active(|s| s.opacity(0.82))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.motion_lab_commit_agent_setup(window, cx);
                                }),
                            )
                    })
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.signal_fg)
                            .child("Done"),
                    ),
            );

        let overflow_menu = if !adding_new && overflow_p > 0.01 {
            let overflow_interactive =
                vis.interactive && setup.nested == AgentSetupNestedSurface::OverflowMenu;
            let can_left = setup.can_move_active_left();
            let can_right = setup.can_move_active_right();
            let hover_bg = p.hover;
            Some(
                div()
                    .id("agent-setup-overflow-menu")
                    .absolute()
                    .top(px(36.))
                    .right(px(36.))
                    .w(px(156.))
                    .p_1()
                    .rounded(px(7.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line_strong)
                    .opacity(overflow_p)
                    .shadow(vec![BoxShadow {
                        color: shadow_color.into(),
                        offset: point(px(0.), px(4.)),
                        blur_radius: px(12.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .when(overflow_interactive, |d| {
                        d.occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(
                        div()
                            .id("agent-setup-move-left-btn")
                            .w_full()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .opacity(if can_left { 1.0 } else { 0.4 })
                            .when(overflow_interactive && can_left, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .active(|s| s.opacity(0.84))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.motion_lab_move_active_agent(-1, cx);
                                        }),
                                    )
                            })
                            .child(
                                svg()
                                    .path("icons/chevron-right.svg")
                                    .size(px(12.))
                                    .text_color(if can_left { p.ink_2 } else { p.ink_3 })
                                    .flex_shrink_0()
                                    .with_transformation(Transformation::rotate(radians(
                                        std::f32::consts::PI,
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(if can_left { p.ink_1 } else { p.ink_3 })
                                    .child("Move left"),
                            ),
                    )
                    .child(
                        div()
                            .id("agent-setup-move-right-btn")
                            .w_full()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .opacity(if can_right { 1.0 } else { 0.4 })
                            .when(overflow_interactive && can_right, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(hover_bg))
                                    .active(|s| s.opacity(0.84))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.motion_lab_move_active_agent(1, cx);
                                        }),
                                    )
                            })
                            .child(
                                svg()
                                    .path("icons/chevron-right.svg")
                                    .size(px(12.))
                                    .text_color(if can_right { p.ink_2 } else { p.ink_3 })
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(if can_right { p.ink_1 } else { p.ink_3 })
                                    .child("Move right"),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).my(px(2.)).bg(p.line))
                    .child(
                        div()
                            .id("agent-setup-remove-btn")
                            .w_full()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(overflow_interactive, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(p.diff_del_bg))
                                    .active(|s| s.opacity(0.84))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.motion_lab_remove_active_agent(window, cx);
                                        }),
                                    )
                            })
                            .child(
                                svg()
                                    .path("icons/trash.svg")
                                    .size(px(12.))
                                    .text_color(p.diff_del_fg)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(p.diff_del_fg)
                                    .child("Remove"),
                            ),
                    ),
            )
        } else {
            None
        };

        let _ = (cfg, selected_ink);

        div()
            .id("motion-shell-agent-setup-popover")
            .absolute()
            .bottom_full()
            .left(px(pop_geom.offset_x_px))
            .mb(px((AGENT_SETUP_SLIDE_PX - vis.slide_y_px).max(0.0)))
            .w(px(pop_geom.width_px))
            .max_h(px(pop_geom.max_popover_h_px))
            .rounded(px(10.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line_strong)
            .opacity(vis.opacity)
            .shadow(vec![BoxShadow {
                color: shadow_color.into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(22.),
                spread_radius: px(0.),
                inset: false,
            }])
            .overflow_hidden()
            .flex()
            .flex_col()
            .when(vis.interactive, |d| {
                d.occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        if this.motion_lab.agent_setup.nested == AgentSetupNestedSurface::OverflowMenu
                        {
                            this.motion_lab_dismiss_agent_setup_nested(window, cx);
                        }
                    }),
                )
            })
            .child(header)
            .child(
                div()
                    .id("agent-setup-scroll-body")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .max_h(px(pop_geom.max_body_h_px))
                    .overflow_y_scroll()
                    .track_scroll(&self.agent_setup_scroll_handle)
                    .child(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(role_section)
                            .child(model_section)
                            .child(effort_section)
                            .child(workers_section)
                            .child(advanced_section),
                    ),
            )
            .child(footer)
            .children(overflow_menu)
    }

    fn render_agent_setup_header(
        &self,
        p: &OledPalette,
        interactive: bool,
        overflow_p: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let setup = &self.motion_lab.agent_setup;
        let cfg = setup.active_config();
        let adding_new = setup.is_adding_new();
        let overflow_open = setup.nested == AgentSetupNestedSurface::OverflowMenu;
        let selected_ink = accent_label_ink(p);
        let order_badge = setup
            .active_member_index()
            .map(|idx| format!("{}/{}", idx + 1, setup.chain.len()));

        let name_slot: AnyElement = if interactive {
            div()
                .flex_1()
                .min_w_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if this.motion_lab.agent_setup.nested != AgentSetupNestedSurface::None {
                            let reduced = this.state.motion_spec().is_reduced();
                            let mode = this.motion_lab.shell_mode;
                            this.motion_lab
                                .agent_setup
                                .close_nested(Instant::now(), mode, reduced);
                            cx.notify();
                        }
                    }),
                )
                .child(Input::new(&self.agent_setup_name_input).appearance(false))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .font_medium()
                .text_color(p.ink_1)
                .truncate()
                .child(cfg.display_name().to_string())
                .into_any_element()
        };

        let _ = overflow_p;

        div()
            .w_full()
            .h(px(40.))
            .px(px(12.))
            .bg(p.bg_1)
            .border_b_1()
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
                    .gap_2()
                    .child(
                        svg()
                            .path(provider_svg_path(cfg.model.provider))
                            .size(px(13.))
                            .text_color(p.provider_color(cfg.model.provider))
                            .flex_shrink_0(),
                    )
                    .child(name_slot),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(adding_new, |d| {
                        d.child(
                            div()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(4.))
                                .bg(p.signal_soft)
                                .text_size(px(10.))
                                .font_medium()
                                .text_color(selected_ink)
                                .child("New"),
                        )
                    })
                    .when(!adding_new, |d| {
                        d.when_some(order_badge, |d, badge| {
                            d.child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(p.bg_2)
                                    .text_size(px(10.))
                                    .text_color(p.ink_3)
                                    .child(badge),
                            )
                        })
                        .child(
                            div()
                                .id("agent-setup-overflow-btn")
                                .size(px(24.))
                                .rounded(px(5.))
                                .bg(if overflow_open { p.signal_soft } else { p.bg_1 })
                                .border_1()
                                .border_color(if overflow_open {
                                    p.signal
                                } else {
                                    rgba(0x00000000)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(2.))
                                .when(interactive, |d| {
                                    d.cursor_pointer()
                                        .when(!overflow_open, |s| s.hover(|h| h.bg(p.hover)))
                                        .active(|s| s.opacity(0.8))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                                let now = Instant::now();
                                                let reduced =
                                                    this.state.motion_spec().is_reduced();
                                                let mode = this.motion_lab.shell_mode;
                                                this.motion_lab.agent_setup.toggle_nested(
                                                    AgentSetupNestedSurface::OverflowMenu,
                                                    now,
                                                    mode,
                                                    reduced,
                                                );
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            }),
                                        )
                                })
                                .child(
                                    div()
                                        .size(px(2.5))
                                        .rounded_full()
                                        .bg(if overflow_open { selected_ink } else { p.ink_3 }),
                                )
                                .child(
                                    div()
                                        .size(px(2.5))
                                        .rounded_full()
                                        .bg(if overflow_open { selected_ink } else { p.ink_3 }),
                                )
                                .child(
                                    div()
                                        .size(px(2.5))
                                        .rounded_full()
                                        .bg(if overflow_open { selected_ink } else { p.ink_3 }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("agent-setup-close-btn")
                            .size(px(24.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(interactive, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .active(|s| s.opacity(0.8))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.motion_lab_dismiss_agent_setup(window, cx);
                                        }),
                                    )
                            })
                            .child(
                                svg()
                                    .path("icons/close.svg")
                                    .size(px(12.))
                                    .text_color(p.ink_3),
                            ),
                    ),
            )
    }

    fn render_agent_setup_role_and_job(
        &self,
        p: &OledPalette,
        interactive: bool,
        role_p: f32,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let setup = &self.motion_lab.agent_setup;
        let cfg = setup.active_config();
        let role_open = setup.nested == AgentSetupNestedSurface::RoleDropdown;
        let selected_ink = accent_label_ink(p);
        let presets = agent_role_presets();
        let active_preset = cfg
            .preset_id
            .and_then(|id| presets.iter().find(|entry| entry.id == id));

        let role_label = active_preset
            .map(|entry| entry.label)
            .unwrap_or("Custom role");
        let role_group_tag = active_preset.map(|entry| entry.category.label());
        let chevron_rot = if reduced {
            0.0
        } else {
            std::f32::consts::PI * role_p
        };

        let dropdown = if role_p > 0.01 {
            let dd_interactive = interactive && role_open;
            let groups = grouped_role_presets();
            let highlighted_idx = setup.highlighted_role_idx;
            let hover_bg = p.hover;

            let mut group_blocks: Vec<AnyElement> = Vec::new();
            for (group_idx, (category, items)) in groups.into_iter().enumerate() {
                let mut rows: Vec<AnyElement> = Vec::new();
                for (flat_idx, entry) in items {
                    let is_selected = cfg.preset_id == Some(entry.id);
                    let is_highlighted = flat_idx == highlighted_idx;
                    let row_bg = if is_highlighted {
                        p.signal_soft
                    } else if is_selected {
                        p.bg_3
                    } else {
                        rgba(0x00000000)
                    };

                    rows.push(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "agent-setup-role-opt-{flat_idx}-{}",
                                entry.id
                            ))))
                            .w_full()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(5.))
                            .bg(row_bg)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .when(dd_interactive, |d| {
                                d.cursor_pointer()
                                    .when(!is_highlighted, |s| s.hover(move |h| h.bg(hover_bg)))
                                    .active(|s| s.opacity(0.84))
                                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                        if *over
                                            && this.motion_lab.agent_setup.highlighted_role_idx
                                                != flat_idx
                                        {
                                            this.motion_lab.agent_setup.highlighted_role_idx =
                                                flat_idx;
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            let now = Instant::now();
                                            let reduced = this.state.motion_spec().is_reduced();
                                            let mode = this.motion_lab.shell_mode;
                                            if this
                                                .motion_lab
                                                .agent_setup
                                                .apply_role_preset(flat_idx, now, mode, reduced)
                                            {
                                                this.sync_agent_setup_inputs(window, cx);
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            }
                                        }),
                                    )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        svg()
                                            .path(provider_svg_path(entry.model.provider))
                                            .size(px(11.5))
                                            .text_color(p.provider_color(entry.model.provider))
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .when(is_selected || is_highlighted, |d| d.font_medium())
                                            .text_color(if is_highlighted {
                                                selected_ink
                                            } else {
                                                p.ink_1
                                            })
                                            .truncate()
                                            .child(entry.label),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(p.ink_3)
                                            .child(entry.model.display_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .w(px(12.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(is_selected, |d| {
                                                d.child(
                                                    svg()
                                                        .path("icons/check.svg")
                                                        .size(px(11.))
                                                        .text_color(selected_ink),
                                                )
                                            }),
                                    ),
                            )
                            .into_any_element(),
                    );
                }

                group_blocks.push(
                    div()
                        .w_full()
                        .when(group_idx > 0, |d| {
                            d.mt_1().pt_1().border_t_1().border_color(p.line)
                        })
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .text_size(px(9.5))
                                .font_medium()
                                .text_color(p.ink_3)
                                .child(category.label().to_ascii_uppercase()),
                        )
                        .children(rows)
                        .into_any_element(),
                );
            }

            Some(
                div()
                    .w_full()
                    .max_h(px(214.0 * role_p))
                    .opacity(role_p)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("agent-setup-role-dropdown")
                            .mt(px(4.))
                            .w_full()
                            .max_h(px(208.))
                            .rounded(px(7.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line_strong)
                            .overflow_y_scroll()
                            .track_scroll(&self.agent_setup_role_list_scroll)
                            .child(
                                div()
                                    .w_full()
                                    .flex_none()
                                    .p_1()
                                    .flex()
                                    .flex_col()
                                    .children(group_blocks),
                            ),
                    ),
            )
        } else {
            None
        };

        let job_slot: AnyElement = if interactive {
            div()
                .w_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if this.motion_lab.agent_setup.nested != AgentSetupNestedSurface::None {
                            let reduced = this.state.motion_spec().is_reduced();
                            let mode = this.motion_lab.shell_mode;
                            this.motion_lab
                                .agent_setup
                                .close_nested(Instant::now(), mode, reduced);
                            cx.notify();
                        }
                    }),
                )
                .child(Input::new(&self.agent_setup_job_input).appearance(false))
                .into_any_element()
        } else {
            div()
                .w_full()
                .text_size(px(12.))
                .text_color(if cfg.job.trim().is_empty() {
                    p.ink_3
                } else {
                    p.ink_1
                })
                .truncate()
                .child(if cfg.job.trim().is_empty() {
                    "What this agent owns…".to_string()
                } else {
                    cfg.job.clone()
                })
                .into_any_element()
        };

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Role"),
                    )
                    .child(
                        div()
                            .id("agent-setup-role-trigger")
                            .w_full()
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(if role_open { p.signal_soft } else { p.bg_1 })
                            .border_1()
                            .border_color(if role_open { p.signal } else { p.line })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .when(interactive, |d| {
                                d.cursor_pointer()
                                    .when(!role_open, |s| s.hover(|h| h.bg(p.hover)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            let now = Instant::now();
                                            let reduced = this.state.motion_spec().is_reduced();
                                            let mode = this.motion_lab.shell_mode;
                                            this.motion_lab.agent_setup.toggle_nested(
                                                AgentSetupNestedSurface::RoleDropdown,
                                                now,
                                                mode,
                                                reduced,
                                            );
                                            this.agent_setup_role_list_scroll
                                                .set_offset(point(px(0.), px(0.)));
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }),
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
                                        div()
                                            .text_size(px(12.))
                                            .font_medium()
                                            .text_color(if role_open {
                                                selected_ink
                                            } else {
                                                p.ink_1
                                            })
                                            .truncate()
                                            .child(role_label),
                                    )
                                    .when_some(role_group_tag, |d, tag| {
                                        d.child(
                                            div()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(p.bg_3)
                                                .text_size(px(9.5))
                                                .text_color(p.ink_3)
                                                .child(tag),
                                        )
                                    }),
                            )
                            .child(
                                svg()
                                    .path("icons/chevron-down.svg")
                                    .size(px(11.))
                                    .text_color(if role_open { selected_ink } else { p.ink_3 })
                                    .flex_shrink_0()
                                    .with_transformation(Transformation::rotate(radians(
                                        chevron_rot,
                                    ))),
                            ),
                    )
                    .children(dropdown),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Job"),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(28.))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .child(job_slot),
                    ),
            )
    }

    fn render_agent_setup_model_section(
        &self,
        p: &OledPalette,
        interactive: bool,
        model_p: f32,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let setup = &self.motion_lab.agent_setup;
        let cfg = setup.active_config();
        let model_open = setup.nested == AgentSetupNestedSurface::ModelDropdown;
        let selected_ink = accent_label_ink(p);
        let chevron_rot = if reduced {
            0.0
        } else {
            std::f32::consts::PI * model_p
        };

        let dropdown = if model_p > 0.01 {
            let dd_interactive = interactive && model_open;
            let entries = setup.filtered_models();
            let highlighted_idx = if entries.is_empty() {
                0
            } else {
                setup.highlighted_model_idx.min(entries.len() - 1)
            };
            let hover_bg = p.hover;

            let filter_chips = ModelProviderFilter::all_options().into_iter().map(|opt| {
                let active = setup.model_provider_filter == opt;
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-provider-filter-{}",
                        opt.label().to_ascii_lowercase()
                    ))))
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(5.))
                    .bg(if active { p.signal_soft } else { p.bg_2 })
                    .border_1()
                    .border_color(if active { p.signal } else { p.line })
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(dd_interactive, |d| {
                        d.cursor_pointer()
                            .when(!active, |s| s.hover(move |h| h.bg(hover_bg)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.motion_lab.agent_setup.set_model_provider_filter(opt) {
                                        this.agent_setup_model_list_scroll
                                            .set_offset(point(px(0.), px(0.)));
                                        cx.notify();
                                    }
                                }),
                            )
                    })
                    .when_some(
                        match opt {
                            ModelProviderFilter::Only(prov) => Some(prov),
                            ModelProviderFilter::All => None,
                        },
                        |d, prov| {
                            d.child(
                                svg()
                                    .path(provider_svg_path(prov))
                                    .size(px(10.5))
                                    .text_color(p.provider_color(prov))
                                    .flex_shrink_0(),
                            )
                        },
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .when(active, |d| d.font_medium())
                            .text_color(if active { selected_ink } else { p.ink_2 })
                            .child(opt.label()),
                    )
            });

            let rows: Vec<AnyElement> = entries
                .iter()
                .enumerate()
                .map(|(idx, entry)| {
                    let is_highlighted = idx == highlighted_idx;
                    let is_selected = match entry {
                        ModelPickerEntry::Catalog(spec) => {
                            !cfg.is_custom_model
                                && (spec.matches_id(cfg.model.effective_pi_model())
                                    || spec.display_name == cfg.model.display_name)
                        }
                        ModelPickerEntry::CustomId { id, .. } => {
                            cfg.is_custom_model && cfg.model.cli_model_id.eq_ignore_ascii_case(id)
                        }
                    };
                    let row_bg = if is_highlighted {
                        p.signal_soft
                    } else if is_selected {
                        p.bg_3
                    } else {
                        rgba(0x00000000)
                    };

                    let secondary = match entry {
                        ModelPickerEntry::Catalog(spec) => spec.effective_pi_model().to_string(),
                        ModelPickerEntry::CustomId { .. } => "Custom ID".to_string(),
                    };

                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "agent-setup-model-opt-{idx}"
                        ))))
                        .w_full()
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(px(5.))
                        .bg(row_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(dd_interactive, |d| {
                            d.cursor_pointer()
                                .when(!is_highlighted, |s| s.hover(move |h| h.bg(hover_bg)))
                                .active(|s| s.opacity(0.84))
                                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                    if *over
                                        && this.motion_lab.agent_setup.highlighted_model_idx != idx
                                    {
                                        this.motion_lab.agent_setup.highlighted_model_idx = idx;
                                        cx.notify();
                                    }
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        let now = Instant::now();
                                        let reduced = this.state.motion_spec().is_reduced();
                                        let mode = this.motion_lab.shell_mode;
                                        if this
                                            .motion_lab
                                            .agent_setup
                                            .select_model_entry(idx, now, mode, reduced)
                                        {
                                            this.sync_agent_setup_model_search_input(window, cx);
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }
                                    }),
                                )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .when(entry.is_custom(), |d| {
                                    d.child(
                                        svg()
                                            .path("icons/plus.svg")
                                            .size(px(11.))
                                            .text_color(selected_ink)
                                            .flex_shrink_0(),
                                    )
                                })
                                .child(
                                    svg()
                                        .path(provider_svg_path(entry.provider()))
                                        .size(px(11.5))
                                        .text_color(p.provider_color(entry.provider()))
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .when(is_selected || is_highlighted, |d| d.font_medium())
                                        .text_color(if is_highlighted {
                                            selected_ink
                                        } else {
                                            p.ink_1
                                        })
                                        .truncate()
                                        .child(if entry.is_custom() {
                                            format!("Use \"{}\"", entry.display_name())
                                        } else {
                                            entry.display_name().to_string()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .max_w(px(118.))
                                        .text_size(px(10.))
                                        .text_color(p.ink_3)
                                        .truncate()
                                        .child(secondary),
                                )
                                .child(
                                    div()
                                        .w(px(12.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(is_selected, |d| {
                                            d.child(
                                                svg()
                                                    .path("icons/check.svg")
                                                    .size(px(11.))
                                                    .text_color(selected_ink),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element()
                })
                .collect();

            let search_slot: AnyElement = if dd_interactive {
                div()
                    .flex_1()
                    .min_w_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&self.agent_setup_model_search_input).appearance(false))
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .text_color(p.ink_3)
                    .truncate()
                    .child(if setup.model_search_query.is_empty() {
                        "Search models or type custom ID…".to_string()
                    } else {
                        setup.model_search_query.clone()
                    })
                    .into_any_element()
            };

            Some(
                div()
                    .w_full()
                    .max_h(px(252.0 * model_p))
                    .opacity(model_p)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("agent-setup-model-dropdown")
                            .mt(px(4.))
                            .w_full()
                            .rounded(px(7.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line_strong)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .w_full()
                                    .h(px(30.))
                                    .px(px(8.))
                                    .border_b_1()
                                    .border_color(p.line)
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        svg()
                                            .path("icons/search.svg")
                                            .size(px(12.))
                                            .text_color(p.ink_3)
                                            .flex_shrink_0(),
                                    )
                                    .child(search_slot)
                                    .when(
                                        dd_interactive && !setup.model_search_query.is_empty(),
                                        |d| {
                                            d.child(
                                                div()
                                                    .id("agent-setup-model-search-clear")
                                                    .size(px(18.))
                                                    .rounded(px(4.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(p.hover))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            window.prevent_default();
                                                            cx.stop_propagation();
                                                            this.motion_lab
                                                                .agent_setup
                                                                .set_model_search_query("");
                                                            this.sync_agent_setup_model_search_input(
                                                                window, cx,
                                                            );
                                                            cx.notify();
                                                        }),
                                                    )
                                                    .child(
                                                        svg()
                                                            .path("icons/close.svg")
                                                            .size(px(10.))
                                                            .text_color(p.ink_3),
                                                    ),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .px(px(6.))
                                    .py(px(5.))
                                    .border_b_1()
                                    .border_color(p.line)
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .children(filter_chips),
                            )
                            .child(
                                div()
                                    .id("agent-setup-model-list")
                                    .w_full()
                                    .max_h(px(172.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.agent_setup_model_list_scroll)
                                    .child(
                                        div()
                                            .w_full()
                                            .flex_none()
                                            .p_1()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .children(rows),
                                    ),
                            ),
                    ),
            )
        } else {
            None
        };

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Model"),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(p.ink_3)
                            .child(if cfg.is_custom_model {
                                "Custom ID"
                            } else {
                                cfg.model.provider.label()
                            }),
                    ),
            )
            .child(
                div()
                    .id("agent-setup-model-trigger")
                    .w_full()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(if model_open { p.signal_soft } else { p.bg_1 })
                    .border_1()
                    .border_color(if model_open { p.signal } else { p.line })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .when(interactive, |d| {
                        d.cursor_pointer()
                            .when(!model_open, |s| s.hover(|h| h.bg(p.hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    let now = Instant::now();
                                    let reduced = this.state.motion_spec().is_reduced();
                                    let mode = this.motion_lab.shell_mode;
                                    this.motion_lab.agent_setup.toggle_nested(
                                        AgentSetupNestedSurface::ModelDropdown,
                                        now,
                                        mode,
                                        reduced,
                                    );
                                    this.sync_agent_setup_model_search_input(window, cx);
                                    this.agent_setup_model_list_scroll
                                        .set_offset(point(px(0.), px(0.)));
                                    if this.motion_lab.agent_setup.nested
                                        == AgentSetupNestedSurface::ModelDropdown
                                    {
                                        this.agent_setup_model_search_input
                                            .update(cx, |input, cx| input.focus(window, cx));
                                    } else {
                                        window.focus(&this.focus_handle, cx);
                                    }
                                    cx.notify();
                                }),
                            )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                svg()
                                    .path(provider_svg_path(cfg.model.provider))
                                    .size(px(12.5))
                                    .text_color(p.provider_color(cfg.model.provider))
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_medium()
                                    .text_color(if model_open { selected_ink } else { p.ink_1 })
                                    .truncate()
                                    .child(cfg.model.display_name.clone()),
                            ),
                    )
                    .child(
                        svg()
                            .path("icons/chevron-down.svg")
                            .size(px(11.))
                            .text_color(if model_open { selected_ink } else { p.ink_3 })
                            .flex_shrink_0()
                            .with_transformation(Transformation::rotate(radians(chevron_rot))),
                    ),
            )
            .children(dropdown)
    }

    fn render_agent_setup_effort_and_ultracode(
        &self,
        p: &OledPalette,
        pop_geom: AgentSetupPopoverGeometry,
        interactive: bool,
        effort_pos: f32,
        ultra_p: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let cfg = self.motion_lab.agent_setup.active_config();
        let selected_ink = accent_label_ink(p);
        let ultra_bg = lerp_rgba(p.bg_1, p.signal_soft, ultra_p);
        let ultra_border = lerp_rgba(p.line, p.signal, ultra_p);
        let ultra_ink = lerp_rgba(p.ink_2, selected_ink, ultra_p);
        let ultra_icon = lerp_rgba(p.ink_3, p.signal, ultra_p);

        // Compute exact inner width of the 5-segment effort bar so the sliding pill aligns tightly.
        let inner_content_w = (pop_geom.width_px - 24.0).max(220.0);
        let effort_bar_w = if pop_geom.compact_layout {
            inner_content_w
        } else {
            (inner_content_w - 108.0).clamp(210.0, 290.0)
        };
        let seg_inner_w = (effort_bar_w - 4.0).max(180.0);
        let seg_w = seg_inner_w / 5.0;
        let pill_x = 2.0 + effort_pos.clamp(0.0, 4.0) * seg_w;

        let effort_bar = div()
            .relative()
            .w(px(effort_bar_w))
            .h(px(28.))
            .p(px(2.))
            .rounded(px(6.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(px(pill_x))
                    .w(px(seg_w))
                    .h(px(22.))
                    .rounded(px(4.5))
                    .bg(p.bg_3)
                    .border_1()
                    .border_color(p.line_strong),
            )
            .children(EffortLevel::all().into_iter().map(|lvl| {
                let active = cfg.effort == lvl;
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-effort-{}",
                        lvl.cli_value()
                    ))))
                    .relative()
                    .w(px(seg_w))
                    .h(px(22.))
                    .rounded(px(4.5))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(interactive, |d| {
                        d.cursor_pointer()
                            .when(!active, |s| s.hover(|h| h.opacity(0.9)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let now = Instant::now();
                                    let reduced = this.state.motion_spec().is_reduced();
                                    let mode = this.motion_lab.shell_mode;
                                    if this.motion_lab.agent_setup.set_effort(
                                        lvl, now, mode, reduced,
                                    ) {
                                        cx.notify();
                                    }
                                }),
                            )
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .when(active, |d| d.font_medium())
                            .text_color(if active { selected_ink } else { p.ink_2 })
                            .child(lvl.label()),
                    )
            }));

        let ultracode_btn = div()
            .id("agent-setup-ultracode-toggle")
            .h(px(28.))
            .px(px(9.))
            .rounded(px(6.))
            .bg(ultra_bg)
            .border_1()
            .border_color(ultra_border)
            .flex()
            .items_center()
            .justify_center()
            .gap_1p5()
            .when(interactive, |d| {
                d.cursor_pointer()
                    .when(!cfg.ultracode, |s| s.hover(|h| h.bg(p.hover)))
                    .active(|s| s.opacity(0.84))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            let now = Instant::now();
                            let reduced = this.state.motion_spec().is_reduced();
                            let mode = this.motion_lab.shell_mode;
                            if this
                                .motion_lab
                                .agent_setup
                                .toggle_ultracode(now, mode, reduced)
                            {
                                cx.notify();
                            }
                        }),
                    )
            })
            .child(
                svg()
                    .path("icons/bolt.svg")
                    .size(px(11.))
                    .text_color(ultra_icon)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .font_medium()
                    .text_color(ultra_ink)
                    .child("Ultracode"),
            );

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Effort"),
                    )
                    .when(!pop_geom.compact_layout, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .text_color(if cfg.ultracode { selected_ink } else { p.ink_3 })
                                .child(if cfg.ultracode {
                                    "Ultracode on"
                                } else {
                                    "Deep boost"
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .when(pop_geom.compact_layout, |d| d.flex_col().items_stretch())
                    .when(!pop_geom.compact_layout, |d| {
                        d.items_center().justify_between()
                    })
                    .gap(px(8.))
                    .child(effort_bar)
                    .child(ultracode_btn),
            )
    }

    fn render_agent_setup_workers_section(
        &self,
        p: &OledPalette,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let cfg = self.motion_lab.agent_setup.active_config();
        let min_stepper = self.render_worker_stepper(
            p,
            "Min",
            cfg.min_workers,
            "agent-setup-min-dec",
            "agent-setup-min-inc",
            true,
            interactive,
            cx,
        );
        let max_stepper = self.render_worker_stepper(
            p,
            "Max",
            cfg.max_workers,
            "agent-setup-max-dec",
            "agent-setup-max-inc",
            false,
            interactive,
            cx,
        );

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("Workers"),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.ink_3)
                            .child(cfg.workers_range_label()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(min_stepper)
                    .child(max_stepper),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_worker_stepper(
        &self,
        p: &OledPalette,
        label: &'static str,
        value: u8,
        dec_id: &'static str,
        inc_id: &'static str,
        is_min: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_dec = value > AGENT_SETUP_MIN_WORKERS;
        let can_inc = value < AGENT_SETUP_MAX_WORKERS;

        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.ink_3)
                    .child(label),
            )
            .child(
                div()
                    .h(px(26.))
                    .rounded(px(6.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id(dec_id)
                            .w(px(24.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.5))
                            .text_color(if can_dec { p.ink_1 } else { p.ink_3 })
                            .opacity(if can_dec { 1.0 } else { 0.4 })
                            .when(interactive && can_dec, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .active(|s| s.opacity(0.75))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let changed = if is_min {
                                                this.motion_lab.agent_setup.step_min_workers(-1)
                                            } else {
                                                this.motion_lab.agent_setup.step_max_workers(-1)
                                            };
                                            if changed {
                                                cx.notify();
                                            }
                                        }),
                                    )
                            })
                            .child("−"),
                    )
                    .child(
                        div()
                            .w(px(24.))
                            .h_full()
                            .border_l_1()
                            .border_r_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child(format!("{value}")),
                    )
                    .child(
                        div()
                            .id(inc_id)
                            .w(px(24.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.5))
                            .text_color(if can_inc { p.ink_1 } else { p.ink_3 })
                            .opacity(if can_inc { 1.0 } else { 0.4 })
                            .when(interactive && can_inc, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .active(|s| s.opacity(0.75))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let changed = if is_min {
                                                this.motion_lab.agent_setup.step_min_workers(1)
                                            } else {
                                                this.motion_lab.agent_setup.step_max_workers(1)
                                            };
                                            if changed {
                                                cx.notify();
                                            }
                                        }),
                                    )
                            })
                            .child("+"),
                    ),
            )
    }

    fn render_agent_setup_advanced_section(
        &self,
        p: &OledPalette,
        interactive: bool,
        adv_p: f32,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let setup = &self.motion_lab.agent_setup;
        let cfg = setup.active_config();
        let selected_ink = accent_label_ink(p);
        let chevron_rot = if reduced {
            if setup.advanced_open {
                std::f32::consts::FRAC_PI_2
            } else {
                0.0
            }
        } else {
            std::f32::consts::FRAC_PI_2 * adv_p
        };

        let summary = format!("{} · {}", cfg.sandbox.label(), cfg.trigger.label());

        let expanded = if adv_p > 0.01 {
            let adv_interactive = interactive && setup.advanced_open;
            let hover_bg = p.hover;

            let sandbox_chips = sandbox_options().into_iter().map(|opt| {
                let active = cfg.sandbox == opt;
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-sandbox-{}",
                        opt.label()
                    ))))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .bg(if active { p.signal_soft } else { p.bg_1 })
                    .border_1()
                    .border_color(if active { p.signal } else { p.line })
                    .flex()
                    .items_center()
                    .when(adv_interactive, |d| {
                        d.cursor_pointer()
                            .when(!active, |s| s.hover(move |h| h.bg(hover_bg)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.motion_lab.agent_setup.set_sandbox(opt) {
                                        cx.notify();
                                    }
                                }),
                            )
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .when(active, |d| d.font_medium())
                            .text_color(if active { selected_ink } else { p.ink_2 })
                            .child(sandbox_short_label(opt)),
                    )
            });

            let trigger_chips = trigger_options().into_iter().map(|opt| {
                let active = cfg.trigger == opt;
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-trigger-{}",
                        opt.label().replace(' ', "-")
                    ))))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .bg(if active { p.signal_soft } else { p.bg_1 })
                    .border_1()
                    .border_color(if active { p.signal } else { p.line })
                    .flex()
                    .items_center()
                    .when(adv_interactive, |d| {
                        d.cursor_pointer()
                            .when(!active, |s| s.hover(move |h| h.bg(hover_bg)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.motion_lab.agent_setup.set_trigger(opt) {
                                        cx.notify();
                                    }
                                }),
                            )
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .when(active, |d| d.font_medium())
                            .text_color(if active { selected_ink } else { p.ink_2 })
                            .child(trigger_short_label(opt)),
                    )
            });

            Some(
                div()
                    .w_full()
                    .max_h(px(136.0 * adv_p))
                    .opacity(adv_p)
                    .overflow_hidden()
                    .child(
                        div()
                            .pt(px(8.))
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_medium()
                                            .text_color(p.ink_3)
                                            .child("Sandbox"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1p5()
                                            .children(sandbox_chips),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_medium()
                                            .text_color(p.ink_3)
                                            .child("Trigger"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1p5()
                                            .children(trigger_chips),
                                    ),
                            ),
                    ),
            )
        } else {
            None
        };

        div()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("agent-setup-advanced-toggle")
                    .w_full()
                    .h(px(24.))
                    .px(px(4.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .when(interactive, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    let now = Instant::now();
                                    let reduced = this.state.motion_spec().is_reduced();
                                    let mode = this.motion_lab.shell_mode;
                                    this.motion_lab
                                        .agent_setup
                                        .toggle_advanced(now, mode, reduced);
                                    cx.notify();
                                }),
                            )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/chevron-right.svg")
                                    .size(px(11.))
                                    .text_color(p.ink_3)
                                    .with_transformation(Transformation::rotate(radians(
                                        chevron_rot,
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(p.ink_2)
                                    .child("Advanced"),
                            ),
                    )
                    .when(adv_p < 0.85, |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .opacity((1.0 - adv_p).clamp(0.0, 1.0))
                                .truncate()
                                .child(summary),
                        )
                    }),
            )
            .children(expanded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion_lab::{MotionLab, compute_shell_geometry};
    use std::time::Duration;

    #[test]
    fn default_chain_models_labels_and_ten_grouped_role_presets_match_spec() {
        let state = AgentSetupLabState::default();
        assert!(!state.open);
        assert!(!state.advanced_open);
        assert_eq!(state.chain.len(), 3);
        assert_eq!(state.next_agent_id, 4);

        // Default chain: Orchestrator -> Researcher -> Worker with stable IDs 1, 2, 3.
        assert_eq!(state.chain[0].id, 1);
        assert_eq!(state.chain[0].config.name, "Orchestrator");
        assert_eq!(state.chain[0].config.model.display_name, "Claude Opus 5.6");
        assert_eq!(state.chain[0].config.model.provider, Provider::Anthropic);
        assert_eq!(
            short_model_chip_label(&state.chain[0].config.model),
            "Opus 5.6"
        );

        assert_eq!(state.chain[1].id, 2);
        assert_eq!(state.chain[1].config.name, "Researcher");
        assert_eq!(state.chain[1].config.model.display_name, "Gemini 4 Carbon");
        assert_eq!(state.chain[1].config.model.provider, Provider::Google);
        assert_eq!(
            short_model_chip_label(&state.chain[1].config.model),
            "Carbon"
        );

        assert_eq!(state.chain[2].id, 3);
        assert_eq!(state.chain[2].config.name, "Worker");
        assert_eq!(state.chain[2].config.model.display_name, "Gemini 4 Neon");
        assert_eq!(state.chain[2].config.model.provider, Provider::Google);
        assert_eq!(short_model_chip_label(&state.chain[2].config.model), "Neon");

        let tip = agent_chip_tooltip(&state.chain[2].config);
        assert!(tip.contains("Worker"));
        assert!(tip.contains("Gemini 4 Neon"));

        let grouped = grouped_role_presets();
        assert_eq!(grouped.len(), 5);
        let summary: Vec<(&str, Vec<&str>)> = grouped
            .iter()
            .map(|(cat, items)| {
                (
                    cat.label(),
                    items.iter().map(|(_, p)| p.label).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("Decide", vec!["Orchestrator"]),
                ("Think", vec!["Planner", "Plan 2nd Opinion"]),
                ("Look", vec!["Scout", "Researcher"]),
                ("Do", vec!["Worker"]),
                (
                    "Check",
                    vec![
                        "Diff Reviewer",
                        "Visual Checker",
                        "Browser Verifier",
                        "Bug 2nd Opinion",
                    ]
                ),
            ]
        );
        let total: usize = grouped.iter().map(|(_, items)| items.len()).sum();
        assert_eq!(total, 10);
    }

    #[test]
    fn editing_one_chip_is_fully_isolated_from_other_chain_members() {
        let mut state = AgentSetupLabState::default();
        let t0 = Instant::now();

        let original_orch = state.chain[0].config.clone();
        let original_worker = state.chain[2].config.clone();

        // Open Researcher (id=2) and edit every field independently.
        assert!(state.open_edit_member(2, t0, ShellMotionMode::Crisp, false));
        assert_eq!(state.edit_target, Some(AgentSetupEditTarget::Existing(2)));
        state.set_name("Deep Surveyor");
        state.set_job("Audits cross-crate impact before edits.");
        assert!(state.set_effort(EffortLevel::XHigh, t0, ShellMotionMode::Crisp, false));
        assert!(state.toggle_ultracode(t0, ShellMotionMode::Crisp, false));
        assert!(state.step_min_workers(2)); // min=3 pushes max=3
        assert!(state.step_max_workers(2)); // max=5
        assert!(state.set_sandbox(SandboxMode::MainWorkspace));
        assert!(state.set_trigger(HandoffTrigger::AutoOnDiff));

        // Pick a custom model ID for Researcher only.
        state.set_nested(
            AgentSetupNestedSurface::ModelDropdown,
            t0,
            ShellMotionMode::Crisp,
            false,
        );
        state.set_model_search_query("gpt-7-preview-custom");
        assert!(state.confirm_model_highlight(t0, ShellMotionMode::Crisp, false));

        // Commit/close preserves Researcher's independent config.
        assert_eq!(
            state.commit_and_close(t0, ShellMotionMode::Crisp, false),
            Some(2)
        );
        assert!(!state.open);

        let edited = &state.member(2).expect("Researcher still exists").config;
        assert_eq!(edited.name, "Deep Surveyor");
        assert_eq!(edited.job, "Audits cross-crate impact before edits.");
        assert_eq!(edited.effort, EffortLevel::XHigh);
        assert!(edited.ultracode);
        assert_eq!((edited.min_workers, edited.max_workers), (3, 5));
        assert_eq!(edited.sandbox, SandboxMode::MainWorkspace);
        assert_eq!(edited.trigger, HandoffTrigger::AutoOnDiff);
        assert!(edited.is_custom_model);
        assert_eq!(edited.model.display_name, "gpt-7-preview-custom");
        assert_eq!(edited.model.provider, Provider::OpenAI);

        // Orchestrator (id=1) and Worker (id=3) remain completely untouched!
        assert_eq!(state.member(1).unwrap().config, original_orch);
        assert_eq!(state.member(3).unwrap().config, original_worker);
    }

    #[test]
    fn add_new_agent_done_appends_and_escape_outside_cancels_pending_addition() {
        let mut state = AgentSetupLabState::default();
        let t0 = Instant::now();
        let initial_ids: Vec<u64> = state.chain.iter().map(|m| m.id).collect();
        assert_eq!(initial_ids, vec![1, 2, 3]);

        // Clicking + stages a pending new agent without mutating the chain.
        state.open_add_new(t0, ShellMotionMode::Fluid, false);
        assert!(state.open);
        assert!(state.is_adding_new());
        assert_eq!(state.chain.len(), 3);

        // Edits while adding only mutate the staged draft, not existing members.
        state.set_name("Temp Verifier");
        state.set_job("Checks regressions.");
        assert!(state.set_effort(EffortLevel::Max, t0, ShellMotionMode::Fluid, false));
        assert_eq!(state.chain.len(), 3);
        assert_eq!(state.chain[0].config.name, "Orchestrator");

        // Nested surface Escape closes only the dropdown, keeping pending addition open.
        state.set_nested(
            AgentSetupNestedSurface::RoleDropdown,
            t0,
            ShellMotionMode::Fluid,
            false,
        );
        assert_eq!(
            resolve_agent_setup_escape(state.open, state.nested),
            AgentSetupEscapeStep::CloseRoleDropdown
        );
        assert!(state.close_nested(t0, ShellMotionMode::Fluid, false));
        assert!(state.open && state.is_adding_new());
        assert_eq!(state.active_config().name, "Temp Verifier");

        // Top-level Escape / outside click cancels pending addition without appending!
        assert_eq!(
            resolve_agent_setup_escape(state.open, state.nested),
            AgentSetupEscapeStep::CloseAgentSetupPopover
        );
        assert!(state.close(t0, ShellMotionMode::Fluid, false));
        assert!(!state.open);
        assert_eq!(state.chain.len(), 3);
        assert_eq!(state.next_agent_id, 4);

        // Opening + again starts from a fresh default draft, applies a preset, and Done appends!
        let t1 = t0 + Duration::from_millis(200);
        state.open_add_new(t1, ShellMotionMode::Fluid, false);
        assert_eq!(state.active_config().name, DEFAULT_SUBAGENT_NAME);
        // Preset index 6 is Diff Reviewer.
        assert!(state.apply_role_preset(6, t1, ShellMotionMode::Fluid, false));
        assert_eq!(state.active_config().name, "Diff Reviewer");
        state.set_name("QA Reviewer");
        assert_eq!(state.chain.len(), 3); // Still not appended before Done!

        let new_id = state
            .commit_and_close(t1, ShellMotionMode::Fluid, false)
            .expect("Done must append and return new stable ID");
        assert_eq!(new_id, 4);
        assert!(!state.open);
        assert_eq!(state.chain.len(), 4);
        assert_eq!(state.chain[3].id, 4);
        assert_eq!(state.chain[3].config.name, "QA Reviewer");
        assert_eq!(state.chain[3].config.preset_id, Some("diff-reviewer"));
        assert_eq!(state.next_agent_id, 5);

        // Entry animation on chip 4 and reconnect animation on (3, 4) animate in Fluid & settle.
        let t_mid = t1 + Duration::from_millis(80);
        assert!(state.is_animating(t_mid, ShellMotionMode::Fluid, false));
        let entry = state.sample_chip_entry(4, t_mid, ShellMotionMode::Fluid, false);
        let reconn = state.sample_connector_reconnect(3, 4, t_mid, ShellMotionMode::Fluid, false);
        assert!(entry > 0.0 && entry < 1.0);
        assert!(reconn > 0.0 && reconn < 1.0);

        let t_done = t1 + Duration::from_millis(320);
        assert!(!state.is_animating(t_done, ShellMotionMode::Fluid, false));
        assert_eq!(state.sample_chip_entry(4, t_done, ShellMotionMode::Fluid, false), 1.0);
        assert_eq!(
            state.sample_connector_reconnect(3, 4, t_done, ShellMotionMode::Fluid, false),
            0.0
        );
    }

    #[test]
    fn reorder_move_left_right_and_remove_preserve_stable_ids_and_configs() {
        let mut state = AgentSetupLabState::default();
        let t0 = Instant::now();

        // Customize each member slightly so we verify configs move WITH their stable IDs.
        assert!(state.open_edit_member(1, t0, ShellMotionMode::Fluid, false));
        state.set_name("Lead-1");
        assert!(!state.can_move_active_left());
        assert!(state.can_move_active_right());
        assert!(!state.move_active_left(t0, ShellMotionMode::Fluid, false)); // boundary no-op

        // Move Orchestrator (id=1) right -> [Researcher(2), Lead-1(1), Worker(3)].
        assert!(state.move_active_right(t0, ShellMotionMode::Fluid, false));
        assert_eq!(
            state.chain.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        assert_eq!(state.chain[1].config.name, "Lead-1");
        assert_eq!(state.edit_target, Some(AgentSetupEditTarget::Existing(1)));
        assert_eq!(state.last_anchor_slot, Some(1));
        assert!(state.can_move_active_left());
        assert!(state.can_move_active_right());

        // Reposition shift glides in opposite directions for swapped chips and settles cleanly.
        let t_mid = t0 + Duration::from_millis(90);
        assert!(state.is_animating(t_mid, ShellMotionMode::Fluid, false));
        assert!(state.sample_chip_shift(1, t_mid, ShellMotionMode::Fluid, false) < 0.0);
        assert!(state.sample_chip_shift(2, t_mid, ShellMotionMode::Fluid, false) > 0.0);
        assert!(state.sample_connector_reconnect(2, 1, t_mid, ShellMotionMode::Fluid, false) > 0.0);
        assert!(state.sample_connector_reconnect(1, 3, t_mid, ShellMotionMode::Fluid, false) > 0.0);

        let t_settled = t0 + Duration::from_millis(320);
        assert!(!state.is_animating(t_settled, ShellMotionMode::Fluid, false));
        assert_eq!(
            state.sample_chip_shift(1, t_settled, ShellMotionMode::Fluid, false),
            0.0
        );

        // Move Lead-1 right again -> rightmost, cannot move further right.
        assert!(state.move_active_right(t_settled, ShellMotionMode::Crisp, false));
        assert_eq!(
            state.chain.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![2, 3, 1]
        );
        assert!(!state.can_move_active_right());
        assert!(!state.move_active_right(t_settled, ShellMotionMode::Crisp, false));

        // Move Lead-1 back left to center -> [2, 1, 3], then remove middle chip (id=1).
        assert!(state.move_active_left(t_settled, ShellMotionMode::Fluid, false));
        assert_eq!(
            state.chain.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        let t_rem = t_settled + Duration::from_millis(300);
        assert!(state.remove_active_agent(t_rem, ShellMotionMode::Fluid, false));
        assert!(!state.open);
        assert_eq!(
            state.chain.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![2, 3]
        );
        // Removing middle chip triggers reconnect pulse between newly adjacent (2, 3) and shift on 3!
        let t_rem_mid = t_rem + Duration::from_millis(80);
        assert!(
            state.sample_connector_reconnect(2, 3, t_rem_mid, ShellMotionMode::Fluid, false) > 0.0
        );
        assert!(state.sample_chip_shift(3, t_rem_mid, ShellMotionMode::Fluid, false) > 0.0);

        // Removing all remaining chips leaves an empty chain; adding a new one uses next monotonic ID (never reuses 1/2/3).
        assert!(state.remove_member(2, t_rem, ShellMotionMode::Crisp, false));
        assert!(state.remove_member(3, t_rem, ShellMotionMode::Crisp, false));
        assert!(state.chain.is_empty());
        state.open_add_new(t_rem, ShellMotionMode::Crisp, false);
        state.set_name("Fresh Agent");
        let fresh_id = state
            .commit_and_close(t_rem, ShellMotionMode::Crisp, false)
            .expect("appended");
        assert_eq!(fresh_id, 4);
        assert_eq!(state.chain.len(), 1);
        assert_eq!(state.chain[0].id, 4);
        assert_eq!(state.chain[0].config.name, "Fresh Agent");
    }

    #[test]
    fn connector_flow_modes_hover_adjacent_links_and_reduced_motion_safety() {
        // Flow mode resolution: zero hidden loops outside full-window, <2 chips, Crisp, or reduced.
        assert_eq!(
            resolve_chain_flow_mode(true, 3, ShellMotionMode::Fluid, false, false),
            ChainFlowMode::IdleFluid
        );
        assert_eq!(
            resolve_chain_flow_mode(true, 3, ShellMotionMode::Fluid, true, false),
            ChainFlowMode::WorkingPulse
        );
        assert_eq!(
            resolve_chain_flow_mode(true, 3, ShellMotionMode::Fluid, false, true),
            ChainFlowMode::Static
        );
        assert_eq!(
            resolve_chain_flow_mode(true, 3, ShellMotionMode::Fluid, true, true),
            ChainFlowMode::Static
        );
        assert_eq!(
            resolve_chain_flow_mode(false, 3, ShellMotionMode::Fluid, false, false),
            ChainFlowMode::Static
        );
        assert_eq!(
            resolve_chain_flow_mode(true, 1, ShellMotionMode::Fluid, true, false),
            ChainFlowMode::Static
        );
        assert_eq!(
            resolve_chain_flow_mode(true, 3, ShellMotionMode::Crisp, false, false),
            ChainFlowMode::Static
        );
        assert!(!ChainFlowMode::Static.should_animate());
        assert!(ChainFlowMode::IdleFluid.should_animate());
        assert!(ChainFlowMode::WorkingPulse.should_animate());
        assert!(
            ChainFlowMode::WorkingPulse.period_ms().unwrap()
                < ChainFlowMode::IdleFluid.period_ms().unwrap()
        );

        // Working pulses are brighter, wider directional pulses than subtle Fluid idle dots.
        let idle_dot = sample_connector_dot(0.5, 0, 0, ChainFlowMode::IdleFluid, 0.0, 0.0, 22.0);
        let hovered_idle =
            sample_connector_dot(0.5, 0, 0, ChainFlowMode::IdleFluid, 1.0, 0.0, 22.0);
        let work_dot =
            sample_connector_dot(0.5, 0, 0, ChainFlowMode::WorkingPulse, 0.0, 0.0, 22.0);
        let static_dot = sample_connector_dot(0.5, 0, 0, ChainFlowMode::Static, 1.0, 1.0, 22.0);
        assert_eq!(static_dot.opacity, 0.0);
        assert!(idle_dot.opacity > 0.3 && idle_dot.opacity < 0.7);
        assert!(hovered_idle.opacity > idle_dot.opacity);
        assert!(work_dot.opacity > idle_dot.opacity);
        assert!(work_dot.width_px > idle_dot.width_px);
        assert!(work_dot.halo_opacity > idle_dot.halo_opacity);

        // Dots travel monotonically left-to-right across the rail.
        let early = sample_connector_dot(0.15, 0, 0, ChainFlowMode::IdleFluid, 0.0, 0.0, 22.0);
        let late = sample_connector_dot(0.75, 0, 0, ChainFlowMode::IdleFluid, 0.0, 0.0, 22.0);
        assert!(late.x_px > early.x_px);

        // Hovering a chip highlights ONLY its adjacent links, and settles to zero frames.
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        assert!(!lab.should_request_display_frame(t0, false));
        // Hover middle chip (Researcher, id=2): adjacent to BOTH (1, 2) and (2, 3).
        assert!(lab
            .agent_setup
            .set_member_hover(2, true, t0, ShellMotionMode::Fluid, false));
        let t_mid = t0 + Duration::from_millis(50);
        assert!(lab.should_request_display_frame(t_mid, false));
        let adj_left = lab
            .agent_setup
            .sample_adjacent_link_hover(1, 2, t_mid, ShellMotionMode::Fluid, false);
        let adj_right = lab
            .agent_setup
            .sample_adjacent_link_hover(2, 3, t_mid, ShellMotionMode::Fluid, false);
        assert!(adj_left > 0.0 && adj_left < 1.0);
        assert_eq!(adj_left, adj_right);

        let t_hover_done = t0 + Duration::from_millis(180);
        assert!(!lab.should_request_display_frame(t_hover_done, false));
        assert_eq!(
            lab.agent_setup
                .sample_adjacent_link_hover(1, 2, t_hover_done, ShellMotionMode::Fluid, false),
            1.0
        );

        // Unhovering chip 2 and hovering chip 1 highlights (1, 2) ONLY, not (2, 3).
        lab.agent_setup
            .set_member_hover(2, false, t_hover_done, ShellMotionMode::Crisp, false);
        lab.agent_setup
            .set_member_hover(1, true, t_hover_done, ShellMotionMode::Crisp, false);
        assert_eq!(
            lab.agent_setup
                .sample_adjacent_link_hover(1, 2, t_hover_done, ShellMotionMode::Crisp, false),
            1.0
        );
        assert_eq!(
            lab.agent_setup
                .sample_adjacent_link_hover(2, 3, t_hover_done, ShellMotionMode::Crisp, false),
            0.0
        );

        // Reduced motion snaps structural transitions instantaneously with zero display frames.
        let mut reduced_lab = MotionLab::new(true);
        reduced_lab.open_agent_setup_add_new(t0, true);
        assert!(!reduced_lab.should_request_display_frame(t0, true));
        let added = reduced_lab.commit_agent_setup(t0, true).expect("added");
        assert!(!reduced_lab.should_request_display_frame(t0, true));
        assert_eq!(
            reduced_lab
                .agent_setup
                .sample_chip_entry(added, t0, ShellMotionMode::Fluid, true),
            1.0
        );
        assert_eq!(
            reduced_lab
                .agent_setup
                .sample_connector_reconnect(3, added, t0, ShellMotionMode::Fluid, true),
            0.0
        );
    }

    #[test]
    fn model_catalog_search_provider_filters_and_custom_model_id() {
        let mut state = AgentSetupLabState::default();
        let t0 = Instant::now();
        let full_catalog = ModelSpec::catalog();
        assert!(full_catalog.len() >= 15);
        assert_eq!(state.filtered_models().len(), full_catalog.len());

        // Provider filter narrows to Google only.
        assert!(state.set_model_provider_filter(ModelProviderFilter::Only(Provider::Google)));
        let google_models = state.filtered_models();
        assert!(!google_models.is_empty());
        assert!(google_models.iter().all(|e| e.provider() == Provider::Google));

        // Search within Google models finds Neon.
        assert!(state.set_model_search_query("neon"));
        let neon_matches = state.filtered_models();
        assert!(neon_matches.iter().any(|e| match e {
            ModelPickerEntry::Catalog(spec) => spec.display_name == "Gemini 4 Neon",
            _ => false,
        }));

        // Custom model ID appears when query doesn't match an exact catalog ID, inferring provider.
        assert!(state.set_model_provider_filter(ModelProviderFilter::All));
        assert!(state.set_model_search_query("gpt-7-preview-custom"));
        let custom_entries = state.filtered_models();
        assert_eq!(custom_entries.len(), 1);
        assert_eq!(
            custom_entries[0],
            ModelPickerEntry::CustomId {
                id: "gpt-7-preview-custom".to_string(),
                provider: Provider::OpenAI,
            }
        );

        // Confirming selects the custom model ID on the active member and closes the dropdown.
        state.open(t0, ShellMotionMode::Crisp, false);
        state.set_nested(
            AgentSetupNestedSurface::ModelDropdown,
            t0,
            ShellMotionMode::Crisp,
            false,
        );
        state.set_model_search_query("gpt-7-preview-custom");
        assert!(state.confirm_model_highlight(t0, ShellMotionMode::Crisp, false));
        assert_eq!(state.nested, AgentSetupNestedSurface::None);
        assert!(state.active_config().is_custom_model);
        assert_eq!(
            state.active_config().model.display_name,
            "gpt-7-preview-custom"
        );
        assert_eq!(state.active_config().model.provider, Provider::OpenAI);
    }

    #[test]
    fn nested_first_escape_and_shortcuts_preserve_drafts() {
        let parse = |spec: &'static str| Keystroke::parse(spec).expect("valid keystroke");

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
            AgentSetupEscapeStep::CloseAgentSetupPopover
        );
        assert_eq!(
            resolve_agent_setup_escape(false, AgentSetupNestedSurface::None),
            AgentSetupEscapeStep::NotOpen
        );

        assert_eq!(
            route_agent_setup_keystroke(
                &parse("ctrl-k"),
                false,
                true,
                AgentSetupNestedSurface::ModelDropdown
            ),
            Some(AgentSetupKeyIntent::ToggleCommandPalette)
        );
        assert_eq!(
            route_agent_setup_keystroke(
                &parse("ctrl-b"),
                false,
                true,
                AgentSetupNestedSurface::None
            ),
            Some(AgentSetupKeyIntent::ToggleSidebar)
        );
        assert_eq!(
            route_agent_setup_keystroke(
                &parse("escape"),
                false,
                true,
                AgentSetupNestedSurface::RoleDropdown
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
            Some(AgentSetupKeyIntent::DismissPopover)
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

        // Opening, editing, and closing Agent Setup never clobbers shell composer drafts.
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        lab.set_active_session_draft("Unsent composer prompt".into(), t0, false);
        assert!(lab.open_agent_setup_for_member(2, t0, false));
        assert!(lab.is_agent_setup_open());
        assert!(lab.agent_setup.set_effort(
            EffortLevel::High,
            t0,
            lab.shell_mode,
            false
        ));
        assert!(lab.close_agent_setup(t0 + Duration::from_millis(20), false));
        assert_eq!(lab.active_session_draft(), "Unsent composer prompt");
    }

    #[test]
    fn fluid_motion_timings_and_crisp_reduced_instant_settlement() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();
        assert!(!lab.should_request_display_frame(t0, false));

        // Fluid open (180ms): animating mid-flight, settled by 180ms+.
        assert!(lab.open_agent_setup_for_member(2, t0, false)); // Researcher starts at Medium (idx 1)
        assert!(lab.should_request_display_frame(t0, false));
        let mid_open = t0 + Duration::from_millis(90);
        let vis_mid = lab.agent_setup.popover_visuals(mid_open, lab.shell_mode, false);
        assert!(vis_mid.visible && vis_mid.interactive && vis_mid.animating);
        assert!(vis_mid.opacity > 0.0 && vis_mid.opacity < 1.0);
        assert!(vis_mid.slide_y_px > 0.0 && vis_mid.slide_y_px < AGENT_SETUP_SLIDE_PX);

        let done_open = t0 + Duration::from_millis(190);
        let vis_done = lab.agent_setup.popover_visuals(done_open, lab.shell_mode, false);
        assert!(vis_done.visible && vis_done.interactive && !vis_done.animating);
        assert_eq!(vis_done.opacity, 1.0);
        assert!(!lab.should_request_display_frame(done_open, false));

        // Dropdown, effort, and advanced transitions animate smoothly in Fluid and stop cleanly.
        let t_dd = done_open;
        lab.agent_setup.toggle_nested(
            AgentSetupNestedSurface::RoleDropdown,
            t_dd,
            lab.shell_mode,
            false,
        );
        lab.agent_setup
            .set_effort(EffortLevel::Max, t_dd, lab.shell_mode, false);
        lab.agent_setup
            .toggle_advanced(t_dd, lab.shell_mode, false);
        let t_dd_mid = t_dd + Duration::from_millis(60);
        assert!(lab.should_request_display_frame(t_dd_mid, false));
        let rp = lab
            .agent_setup
            .role_dropdown_progress(t_dd_mid, lab.shell_mode, false);
        let ep = lab
            .agent_setup
            .effort_position(t_dd_mid, lab.shell_mode, false);
        let ap = lab
            .agent_setup
            .advanced_progress(t_dd_mid, lab.shell_mode, false);
        assert!(rp > 0.0 && rp < 1.0);
        assert!(ep > 1.0 && ep < 4.0);
        assert!(ap > 0.0 && ap < 1.0);

        let t_dd_done = t_dd + Duration::from_millis(200);
        assert!(!lab.should_request_display_frame(t_dd_done, false));
        assert_eq!(
            lab.agent_setup
                .effort_position(t_dd_done, lab.shell_mode, false),
            4.0
        );
        assert_eq!(
            lab.agent_setup
                .advanced_progress(t_dd_done, lab.shell_mode, false),
            1.0
        );

        // Fluid close (140ms): non-interactive during fade-out, unmounted after 140ms+.
        assert!(lab.close_agent_setup(t_dd_done, false));
        let t_close_mid = t_dd_done + Duration::from_millis(60);
        let vis_cm = lab
            .agent_setup
            .popover_visuals(t_close_mid, lab.shell_mode, false);
        assert!(vis_cm.visible && !vis_cm.interactive && vis_cm.animating);
        let t_close_done = t_dd_done + Duration::from_millis(160);
        let vis_cd = lab
            .agent_setup
            .popover_visuals(t_close_done, lab.shell_mode, false);
        assert!(!vis_cd.visible && !vis_cd.animating);
        assert!(!lab.should_request_display_frame(t_close_done, false));

        // Crisp mode & reduced motion settle instantaneously with zero display frames.
        let mut crisp = MotionLab::new(true);
        crisp.set_shell_mode(ShellMotionMode::Crisp, t0, false);
        crisp.open_agent_setup(t0, false);
        assert_eq!(
            crisp.agent_setup.popover_visuals(t0, crisp.shell_mode, false),
            OverlayTransitionVisuals::instant(true)
        );
        assert!(!crisp.should_request_display_frame(t0, false));
        crisp
            .agent_setup
            .set_effort(EffortLevel::Low, t0, crisp.shell_mode, false);
        assert_eq!(
            crisp.agent_setup.effort_position(t0, crisp.shell_mode, false),
            0.0
        );
        assert!(!crisp.should_request_display_frame(t0, false));

        let mut reduced_lab = MotionLab::new(true);
        reduced_lab.open_agent_setup(t0, true);
        assert_eq!(
            reduced_lab
                .agent_setup
                .popover_visuals(t0, reduced_lab.shell_mode, true),
            OverlayTransitionVisuals::instant(true)
        );
        assert!(!reduced_lab.should_request_display_frame(t0, true));
    }

    #[test]
    fn popover_geometry_anchors_across_slots_clamps_to_viewport_and_scrolls_on_short_screens() {
        let wide_geom = compute_shell_geometry(1280.0, ShellMotionMode::Fluid, 1.0, false);
        let wide_toolbar = compute_composer_toolbar_layout(wide_geom.composer_w, 3);
        let row_left_wide = wide_geom.chat_center_x - wide_geom.composer_w * 0.5
            + SHELL_COMPOSER_TOOLBAR_PAD_X_PX
            + wide_toolbar.estimated_model_pill_w_px();
        // Icon-only 30px squares + 12px connectors => 42px slot stride across slots & `+`.
        for anchor_x in [12.0, 54.0, 96.0, 138.0, 620.0] {
            let pop = compute_agent_setup_popover_geometry_for_anchor(
                1280.0, 900.0, wide_geom, anchor_x,
            );
            assert_eq!(pop.width_px, 440.0);
            let abs_left = row_left_wide + pop.offset_x_px;
            assert!(abs_left >= AGENT_SETUP_VIEWPORT_MARGIN_PX - 1e-3);
            assert!(abs_left + pop.width_px <= 1280.0 - AGENT_SETUP_VIEWPORT_MARGIN_PX + 1e-3);
            assert!(!pop.compact_layout);
            assert!(!pop.trigger_compact);
            assert!(pop.max_body_h_px >= 400.0);
        }

        let narrow_geom = compute_shell_geometry(400.0, ShellMotionMode::Fluid, 0.0, false);
        let narrow_toolbar = compute_composer_toolbar_layout(narrow_geom.composer_w, 3);
        let row_left_narrow = narrow_geom.chat_center_x - narrow_geom.composer_w * 0.5
            + SHELL_COMPOSER_TOOLBAR_PAD_X_PX
            + narrow_toolbar.estimated_model_pill_w_px();
        for anchor_x in [0.0, 42.0, 140.0, 320.0] {
            let pop = compute_agent_setup_popover_geometry_for_anchor(
                400.0, 480.0, narrow_geom, anchor_x,
            );
            assert!(pop.width_px <= 400.0 - 2.0 * AGENT_SETUP_VIEWPORT_MARGIN_PX);
            let abs_left = row_left_narrow + pop.offset_x_px;
            assert!(abs_left >= AGENT_SETUP_VIEWPORT_MARGIN_PX - 1e-3);
            assert!(abs_left + pop.width_px <= 400.0 - AGENT_SETUP_VIEWPORT_MARGIN_PX + 1e-3);
            assert!(pop.trigger_compact);
            assert!(pop.max_popover_h_px < 360.0);
            assert!(pop.max_body_h_px < pop.max_popover_h_px);
        }
    }

    #[test]
    fn inline_icon_only_agents_use_30px_tiles_12px_flowing_lines_and_tooltip_names() {
        assert_eq!(AGENT_ICON_TILE_SIZE_PX, 30.0);
        assert_eq!(CHAIN_CONNECTOR_WIDTH_PX, 12.0);
        assert_eq!(SHELL_COMPOSER_ADD_BTN_PX, 30.0);

        // 12px short horizontal flowing connector still travels monotonically left-to-right.
        let early = sample_connector_dot(
            0.15,
            0,
            0,
            ChainFlowMode::IdleFluid,
            0.0,
            0.0,
            CHAIN_CONNECTOR_WIDTH_PX,
        );
        let late = sample_connector_dot(
            0.75,
            0,
            0,
            ChainFlowMode::IdleFluid,
            0.0,
            0.0,
            CHAIN_CONNECTOR_WIDTH_PX,
        );
        assert!(late.x_px > early.x_px);
        assert!(early.opacity > 0.0 && late.opacity > 0.0);

        // Tooltip preserves full agent role & model identity even though icons render provider-only.
        let state = AgentSetupLabState::default();
        for (member, expected_role) in state
            .chain
            .iter()
            .zip(["Orchestrator", "Researcher", "Worker"])
        {
            let tip = agent_chip_tooltip(&member.config);
            assert!(tip.contains(expected_role), "tooltip missing role: {tip}");
            assert!(
                tip.contains(&member.config.model.display_name),
                "tooltip missing model: {tip}"
            );
        }
    }

    #[test]
    fn mid_flight_mode_switch_snaps_and_popovers_are_mutually_exclusive() {
        let mut lab = MotionLab::new(true);
        let t0 = Instant::now();

        // Start multiple Fluid tracks inside Agent Setup.
        assert!(lab.open_agent_setup_for_member(2, t0, false));
        lab.agent_setup.toggle_nested(
            AgentSetupNestedSurface::ModelDropdown,
            t0,
            lab.shell_mode,
            false,
        );
        lab.agent_setup
            .set_effort(EffortLevel::High, t0, lab.shell_mode, false);
        lab.agent_setup
            .toggle_ultracode(t0, lab.shell_mode, false);
        lab.agent_setup
            .toggle_advanced(t0, lab.shell_mode, false);

        let t_mid = t0 + Duration::from_millis(45);
        assert!(lab.should_request_display_frame(t_mid, false));

        // Switching Fluid -> Crisp snaps every track immediately with zero idle frames.
        lab.set_shell_mode(ShellMotionMode::Crisp, t_mid, false);
        assert!(!lab.should_request_display_frame(t_mid, false));
        assert_eq!(
            lab.agent_setup.effort_position(t_mid, lab.shell_mode, false),
            2.0
        );
        assert_eq!(
            lab.agent_setup
                .ultracode_progress(t_mid, lab.shell_mode, false),
            1.0
        );
        assert_eq!(
            lab.agent_setup
                .advanced_progress(t_mid, lab.shell_mode, false),
            1.0
        );

        // Opening model popover closes agent setup, and opening agent setup closes model popover.
        assert!(lab.is_agent_setup_open());
        lab.open_model_popover(t_mid, false);
        assert!(lab.is_model_popover_open());
        assert!(!lab.is_agent_setup_open());
        assert!(lab.open_agent_setup_for_member(2, t_mid, false));
        assert!(lab.is_agent_setup_open());
        assert!(!lab.is_model_popover_open());

        // Switching shell sessions closes the popover while preserving saved chain configs & drafts.
        lab.agent_setup.set_name("Diff Auditor");
        let _ = lab.switch_shell_session(1, Some("session-0 draft".into()), t_mid, false);
        assert!(!lab.is_agent_setup_open());
        assert_eq!(lab.agent_setup.member(2).unwrap().config.name, "Diff Auditor");
        let _ = lab.switch_shell_session(0, None, t_mid, false);
        assert_eq!(lab.active_session_draft(), "session-0 draft");

        // Switching shell sessions while AddingNew cancels the pending addition cleanly.
        lab.open_agent_setup_add_new(t_mid, false);
        lab.agent_setup.set_name("Uncommitted");
        let _ = lab.switch_shell_session(1, None, t_mid, false);
        assert!(!lab.is_agent_setup_open());
        assert_eq!(lab.agent_setup.chain.len(), 3);
    }

    #[test]
    fn role_and_model_dropdown_keyboard_wrap_and_custom_provider_fallback() {
        let mut state = AgentSetupLabState::default();
        let t0 = Instant::now();
        state.open(t0, ShellMotionMode::Crisp, false); // opens Orchestrator (preset idx 0)

        // Role dropdown wraps cleanly across all 10 presets.
        state.set_nested(
            AgentSetupNestedSurface::RoleDropdown,
            t0,
            ShellMotionMode::Crisp,
            false,
        );
        assert_eq!(state.highlighted_role_idx, 0);
        assert!(state.move_role_highlight(-1));
        assert_eq!(state.highlighted_role_idx, 9);
        assert!(state.confirm_role_highlight(t0, ShellMotionMode::Crisp, false));
        assert_eq!(state.active_config().name, "Bug 2nd Opinion");
        assert_eq!(state.active_config().effort, EffortLevel::XHigh);
        assert_eq!(state.nested, AgentSetupNestedSurface::None);

        // Model dropdown uses active provider filter when custom ID has no recognizable prefix.
        state.set_nested(
            AgentSetupNestedSurface::ModelDropdown,
            t0,
            ShellMotionMode::Crisp,
            false,
        );
        state.set_model_provider_filter(ModelProviderFilter::Only(Provider::Google));
        state.set_model_search_query("my-custom-internal-v1");
        let filtered = state.filtered_models();
        assert_eq!(filtered.len(), 1);
        assert_eq!(
            filtered[0],
            ModelPickerEntry::CustomId {
                id: "my-custom-internal-v1".to_string(),
                provider: Provider::Google,
            }
        );
        assert!(state.confirm_model_highlight(t0, ShellMotionMode::Crisp, false));
        assert!(state.active_config().is_custom_model);
        assert_eq!(state.active_config().model.provider, Provider::Google);
        assert_eq!(
            state.active_config().model.cli_model_id,
            "my-custom-internal-v1"
        );
    }
}
