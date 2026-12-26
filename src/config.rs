use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{EffortLevel, ModelSpec, ModelTemplate, Provider, SandboxMode, Session};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SurfaceTheme {
    AmoledPureBlack,
    ObsidianCharcoal,
    MidnightSlate,
    PaperLight,
}

impl SurfaceTheme {
    pub fn all() -> [SurfaceTheme; 4] {
        [
            SurfaceTheme::AmoledPureBlack,
            SurfaceTheme::ObsidianCharcoal,
            SurfaceTheme::MidnightSlate,
            SurfaceTheme::PaperLight,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            SurfaceTheme::AmoledPureBlack => "Void",
            SurfaceTheme::ObsidianCharcoal => "Obsidian",
            SurfaceTheme::MidnightSlate => "Midnight",
            SurfaceTheme::PaperLight => "Paper",
        }
    }

    pub fn is_light(&self) -> bool {
        matches!(self, SurfaceTheme::PaperLight)
    }

    #[allow(dead_code)]
    pub fn toggle(&self) -> Self {
        match self {
            SurfaceTheme::AmoledPureBlack => SurfaceTheme::ObsidianCharcoal,
            SurfaceTheme::ObsidianCharcoal => SurfaceTheme::MidnightSlate,
            SurfaceTheme::MidnightSlate => SurfaceTheme::PaperLight,
            SurfaceTheme::PaperLight => SurfaceTheme::AmoledPureBlack,
        }
    }
}

/// What is behind everything: a ready-made theme, or a color of the user's own (`0xRRGGBB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Theme(SurfaceTheme),
    Custom(u32),
}

impl From<SurfaceTheme> for Surface {
    fn from(theme: SurfaceTheme) -> Self {
        Surface::Theme(theme)
    }
}

impl PartialEq<SurfaceTheme> for Surface {
    fn eq(&self, other: &SurfaceTheme) -> bool {
        *self == Surface::Theme(*other)
    }
}

impl Surface {
    pub fn label(&self) -> &'static str {
        match self {
            Surface::Theme(t) => t.label(),
            Surface::Custom(_) => "Custom",
        }
    }

    /// Whether it carries dark text.
    pub fn is_light(&self) -> bool {
        match self {
            Surface::Theme(t) => t.is_light(),
            Surface::Custom(c) => !crate::ui::palette::wants_light_text(gpui_kit::rgb(*c)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FontScale {
    Compact,
    #[default]
    Default,
    Comfortable,
}

impl FontScale {
    pub fn all() -> [FontScale; 3] {
        [FontScale::Compact, FontScale::Default, FontScale::Comfortable]
    }

    pub fn label(&self) -> &'static str {
        match self {
            FontScale::Compact => "Compact",
            FontScale::Default => "Default",
            FontScale::Comfortable => "Comfortable",
        }
    }

    pub fn delta_px(&self) -> f32 {
        match self {
            FontScale::Compact => -1.0,
            FontScale::Default => 0.0,
            FontScale::Comfortable => 1.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiDensity {
    Compact,
    #[default]
    Default,
    Relaxed,
    // Only a theme asks for these two; `config.toml` never holds them, as an older mu can't read them.
    #[serde(skip)]
    Ultra,
    #[serde(skip)]
    Spacious,
}

impl UiDensity {
    pub fn all() -> [UiDensity; 3] {
        [UiDensity::Compact, UiDensity::Default, UiDensity::Relaxed]
    }

    pub fn label(&self) -> &'static str {
        match self {
            UiDensity::Compact => "Compact",
            UiDensity::Default => "Default",
            UiDensity::Relaxed => "Relaxed",
            UiDensity::Ultra => "Ultra compact",
            UiDensity::Spacious => "Spacious",
        }
    }

    pub fn rail_width_px(&self) -> f32 {
        match self {
            UiDensity::Compact => 246.0,
            UiDensity::Default => 268.0,
            UiDensity::Relaxed => 294.0,
            UiDensity::Ultra => 232.0,
            UiDensity::Spacious => 320.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CornerStyle {
    Sharp,
    #[default]
    Balanced,
    Soft,
}

impl CornerStyle {
    pub fn all() -> [CornerStyle; 3] {
        [CornerStyle::Sharp, CornerStyle::Balanced, CornerStyle::Soft]
    }

    pub fn label(&self) -> &'static str {
        match self {
            CornerStyle::Sharp => "Sharp",
            CornerStyle::Balanced => "Balanced",
            CornerStyle::Soft => "Soft",
        }
    }

    pub fn radius_px(&self) -> f32 {
        match self {
            CornerStyle::Sharp => 2.0,
            CornerStyle::Balanced => 7.0,
            CornerStyle::Soft => 11.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationFeel {
    Instant,
    #[serde(alias = "Crisp", alias = "Snappy", alias = "Spatial")]
    Fluid,
}

impl AnimationFeel {
    pub fn label(&self) -> &'static str {
        match self {
            AnimationFeel::Instant => "Instant (0ms)",
            AnimationFeel::Fluid => "Fluid (500ms)",
        }
    }

    pub fn duration_ms(&self) -> u64 {
        match self {
            AnimationFeel::Instant => 0,
            AnimationFeel::Fluid => 500,
        }
    }

    pub fn next(&self) -> Self {
        match self {
            AnimationFeel::Instant => AnimationFeel::Fluid,
            AnimationFeel::Fluid => AnimationFeel::Instant,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HarnessEngine {
    PiTokenEfficient,
    NativeClis,
}

impl HarnessEngine {
    pub fn label(&self) -> &'static str {
        match self {
            HarnessEngine::PiTokenEfficient => "Pi (token-efficient)",
            HarnessEngine::NativeClis => "Native CLIs",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            HarnessEngine::PiTokenEfficient => "Pi",
            HarnessEngine::NativeClis => "Native CLIs",
        }
    }

    #[allow(dead_code)]
    pub fn toggle(&self) -> Self {
        match self {
            HarnessEngine::PiTokenEfficient => HarnessEngine::NativeClis,
            HarnessEngine::NativeClis => HarnessEngine::PiTokenEfficient,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportMode {
    NativeStreamJson,
    AcpStdio,
}

impl TransportMode {
    pub fn label(&self) -> &'static str {
        match self {
            TransportMode::NativeStreamJson => "Native CLI stream-json",
            TransportMode::AcpStdio => "ACP (JSON-RPC stdio)",
        }
    }

    #[allow(dead_code)]
    pub fn toggle(&self) -> Self {
        match self {
            TransportMode::NativeStreamJson => TransportMode::AcpStdio,
            TransportMode::AcpStdio => TransportMode::NativeStreamJson,
        }
    }
}

fn default_accent_hex() -> String {
    "#F75275".into()
}

/// Fonts mu brings along (`assets/fonts`), so both are there on every computer.
pub const UI_FONT: &str = "Inter";
pub const CODE_FONT: &str = "Geist Mono";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub theme: SurfaceTheme,
    /// The background color of the user's own (`#RRGGBB`). Kept while a ready-made theme is on.
    #[serde(default)]
    pub surface_hex: Option<String>,
    /// `surface_hex` is on, not `theme`.
    #[serde(default)]
    pub custom_surface: bool,
    #[serde(default = "default_accent_hex")]
    pub accent_hex: String,
    #[serde(default)]
    pub panel_bg_hex: Option<String>,
    #[serde(default)]
    pub font_scale: FontScale,
    #[serde(default)]
    pub density: UiDensity,
    #[serde(default)]
    pub corner_style: CornerStyle,
    pub animation_feel: AnimationFeel,
    pub show_provider_logos: bool,
    pub code_font: String,
    /// Settings saved before mu had its own fonts read false here.
    #[serde(default)]
    pub own_fonts: bool,
    pub high_refresh_120hz: bool,
}

impl AppearanceSettings {
    pub fn surface(&self) -> Surface {
        match self.own_color() {
            Some(c) if self.custom_surface => Surface::Custom(c),
            _ => Surface::Theme(self.theme),
        }
    }

    /// The user's own background color, on or not.
    pub fn own_color(&self) -> Option<u32> {
        self.surface_hex.as_deref().and_then(crate::ui::palette::parse_strict_hex_u32)
    }

    pub fn set_surface(&mut self, surface: impl Into<Surface>) {
        let surface = surface.into();
        self.custom_surface = matches!(surface, Surface::Custom(_));
        match surface {
            Surface::Theme(t) => self.theme = t,
            Surface::Custom(c) => self.surface_hex = Some(format!("#{c:06X}")),
        }
    }

    /// Moves the old default code font to the new one, once: picked again later, it stays.
    fn adopt_own_fonts(&mut self) {
        if !std::mem::replace(&mut self.own_fonts, true) && self.code_font == "JetBrains Mono" {
            self.code_font = CODE_FONT.into();
        }
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: SurfaceTheme::AmoledPureBlack,
            surface_hex: None,
            custom_surface: false,
            accent_hex: default_accent_hex(),
            panel_bg_hex: None,
            font_scale: FontScale::Default,
            density: UiDensity::Default,
            corner_style: CornerStyle::Balanced,
            animation_feel: AnimationFeel::Fluid,
            show_provider_logos: true,
            code_font: CODE_FONT.into(),
            own_fonts: true,
            high_refresh_120hz: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    pub engine: HarnessEngine,
    pub pi_bin: String,
    pub extra_pi_flags: String,
    #[serde(default = "default_true")]
    pub pi_no_context_files: bool,
    /// Route Anthropic Claude models directly through the official `claude` CLI by default
    /// (preserving standard 1x Claude Pro/Max subscription quota) even when Pi engine is active.
    #[serde(default = "default_true")]
    pub claude_use_native_cli: bool,
    pub claude_bin: String,
    pub codex_bin: String,
    pub gemini_bin: String,
    #[serde(default = "default_grok_bin")]
    pub grok_bin: String,
    /// Lets Grok fall back to an `XAI_API_KEY` in the environment, which is billed per use.
    #[serde(default)]
    pub grok_api_key: bool,
    pub transport: TransportMode,
    pub subprocess_timeout_secs: u64,
    pub extra_claude_flags: String,
    pub extra_codex_flags: String,
    pub extra_gemini_flags: String,
    /// Which Claude stages get `--strict-mcp-config` (ignoring personal MCP servers).
    #[serde(default)]
    pub claude_mcp_scope: ClaudeMcpScope,
    /// Leaves out Claude tools that have no use inside mu, so every request is smaller (`claude::UNUSED_TOOLS`).
    #[serde(default = "default_true")]
    pub claude_trim_tools: bool,
    /// Lean Claude mode (on by default): uses an explicit coding tool allowlist (`--tools`),
    /// disables bundled/personal slash skills (`--disable-slash-commands`), ignores personal MCP
    /// servers (`--strict-mcp-config`, keeping Mu's own MCP servers), and replaces Claude Code's
    /// large default system prompt with a concise one (~4k–6.6k tokens instead of ~12k–30k, while
    /// keeping OAuth sign-in and `CLAUDE.md`). Turn off to inherit personal Claude skills & MCPs.
    #[serde(default = "default_true")]
    pub claude_lean_mode: bool,
    /// How Gemini-model stages are run: through agy (default) or through Pi on the Google AI Ultra plan.
    #[serde(default)]
    pub gemini_route: GeminiRoute,
    /// Opt-in provider-native Fast mode (OpenAI priority processing tier) for OpenAI Codex stages
    /// only (Pi `openai-codex` and native `codex` CLI). Off by default due to ~2x usage/cost.
    #[serde(default)]
    pub codex_fast_mode: bool,
    #[serde(default = "default_true")]
    pub model_auto_refresh_on_startup: bool,
    #[serde(default = "default_model_refresh_interval_mins")]
    pub model_refresh_interval_mins: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeminiRoute {
    #[default]
    Agy,
    PiGoogleAiUltra,
}

fn default_grok_bin() -> String {
    "grok".into()
}

impl ProviderSettings {
    /// Gemini stages actually run through Pi on the Google AI Ultra plan: the route is chosen
    /// AND the engine is Pi (under Native CLIs Gemini stays on agy whatever the setting).
    pub fn gemini_on_ultra(&self) -> bool {
        self.gemini_route.is_ultra() && self.engine == HarnessEngine::PiTokenEfficient
    }

    pub fn refresh_interval_label(&self) -> String {
        match self.model_refresh_interval_mins {
            0 => "Manual only".into(),
            15 => "Every 15m".into(),
            60 => "Every 1h".into(),
            360 => "Every 6h".into(),
            1440 => "Every 24h".into(),
            other => format!("Every {other}m"),
        }
    }

    pub fn cycle_refresh_interval(&mut self) {
        self.model_refresh_interval_mins = match self.model_refresh_interval_mins {
            0 => 15,
            15 => 60,
            60 => 360,
            360 => 1440,
            _ => 0,
        };
    }
}

impl GeminiRoute {
    pub fn label(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::PiGoogleAiUltra => "Pi, Google AI Ultra plan",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Agy => Self::PiGoogleAiUltra,
            Self::PiGoogleAiUltra => Self::Agy,
        }
    }

    pub fn is_ultra(self) -> bool {
        self == Self::PiGoogleAiUltra
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeMcpScope {
    #[default]
    Inherit,
    WorkersMinimal,
    AllMinimal,
}

impl ClaudeMcpScope {
    pub fn all() -> [Self; 3] {
        [Self::Inherit, Self::WorkersMinimal, Self::AllMinimal]
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Inherit => "Inherit all",
            Self::WorkersMinimal => "Workers minimal",
            Self::AllMinimal => "All minimal",
        }
    }

    pub fn next(&self) -> Self {
        match self {
            Self::Inherit => Self::WorkersMinimal,
            Self::WorkersMinimal => Self::AllMinimal,
            Self::AllMinimal => Self::Inherit,
        }
    }

    pub fn strict_for(&self, kind: crate::model::AgentRoleKind) -> bool {
        match self {
            Self::Inherit => false,
            Self::WorkersMinimal => kind != crate::model::AgentRoleKind::Lead,
            Self::AllMinimal => true,
        }
    }
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self {
            engine: HarnessEngine::PiTokenEfficient,
            pi_bin: "pi".into(),
            extra_pi_flags: String::new(),
            pi_no_context_files: true,
            claude_use_native_cli: true,
            claude_bin: "claude".into(),
            codex_bin: "codex".into(),
            gemini_bin: "gemini".into(),
            grok_bin: default_grok_bin(),
            grok_api_key: false,
            transport: TransportMode::NativeStreamJson,
            subprocess_timeout_secs: 30,
            extra_claude_flags: String::new(),
            extra_codex_flags: String::new(),
            extra_gemini_flags: String::new(),
            claude_mcp_scope: ClaudeMcpScope::Inherit,
            claude_trim_tools: true,
            claude_lean_mode: true,
            gemini_route: GeminiRoute::Agy,
            codex_fast_mode: false,
            model_auto_refresh_on_startup: true,
            model_refresh_interval_mins: default_model_refresh_interval_mins(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_model_refresh_interval_mins() -> u32 {
    360
}

fn default_auto_compact_threshold() -> u8 {
    80
}

fn default_compact_keep_turns() -> u8 {
    8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CompactStrategy {
    #[default]
    Balanced,
    PreserveCode,
    Aggressive,
}

impl CompactStrategy {
    pub fn all() -> [CompactStrategy; 3] {
        [
            CompactStrategy::Balanced,
            CompactStrategy::PreserveCode,
            CompactStrategy::Aggressive,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            CompactStrategy::Balanced => "Balanced",
            CompactStrategy::PreserveCode => "Preserve Code",
            CompactStrategy::Aggressive => "Aggressive",
        }
    }

    pub fn max_chars_per_turn(&self) -> usize {
        match self {
            CompactStrategy::Balanced => 150,
            CompactStrategy::PreserveCode => 320,
            CompactStrategy::Aggressive => 85,
        }
    }
}

fn default_lead_model_id() -> String {
    crate::model::ModelSpec::opus().cli_model_id
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OrchestrationSettings {
    #[serde(default = "default_lead_model_id")]
    pub default_lead_model_id: String,
    #[serde(default)]
    pub default_template_id: Option<String>,
    pub global_max_workers: u8,
    pub auto_prune_worktrees: bool,
    pub default_sandbox: SandboxMode,
    pub default_effort: EffortLevel,
    pub default_ultracode: bool,
    #[serde(default = "default_true")]
    pub auto_compact_enabled: bool,
    #[serde(default = "default_auto_compact_threshold")]
    pub auto_compact_threshold_pct: u8,
    /// The single limit older versions had for every model; see `split_compact_limit`.
    #[serde(default, skip_serializing)]
    auto_compact_max_tokens: u64,
    /// Exact token limits by model id. A model without one uses the percentage.
    #[serde(default)]
    pub auto_compact_limits: BTreeMap<String, u64>,
    #[serde(default)]
    pub compact_strategy: CompactStrategy,
    #[serde(default = "default_compact_keep_turns")]
    pub compact_keep_recent_turns: u8,
    #[serde(default)]
    pub compact_custom_instructions: String,
    /// Seconds of silence from a running agent before a "still running" notice
    /// is shown. 0 disables notices.
    #[serde(default = "default_idle_notice_secs")]
    pub idle_notice_secs: u64,
    /// Seconds of silence after which a stage is cancelled. 0 = off.
    #[serde(default)]
    pub idle_timeout_secs: u64,
    /// Append a per-run timing line to the transcript after each run.
    #[serde(default)]
    pub show_timings: bool,
    /// Run AutoOnDiff Reviewer stages in the background after the Lead finishes.
    #[serde(default)]
    pub background_review: bool,
    /// Claude Lead: disable its file-editing tools while it has workers, forcing delegation.
    #[serde(default)]
    pub enforce_delegation: bool,
}

impl OrchestrationSettings {
    /// The exact token limit set for `model`, if any.
    pub fn compact_limit(&self, model: &ModelSpec) -> Option<u64> {
        self.auto_compact_limits.get(&model.effective_pi_model().to_ascii_lowercase()).copied()
    }

    /// Sets the exact limit for `model`; 0 removes it.
    pub fn set_compact_limit(&mut self, model: &ModelSpec, tokens: u64) {
        let id = model.effective_pi_model().to_ascii_lowercase();
        if tokens > 0 {
            self.auto_compact_limits.insert(id, tokens);
        } else {
            self.auto_compact_limits.remove(&id);
        }
    }

    /// Whether the session's context reached its Lead model's limit, or the percentage without one.
    pub fn compact_due(&self, session: &Session) -> bool {
        match session.nodes.first().and_then(|n| self.compact_limit(&n.model)) {
            Some(limit) => session.active_context_tokens() >= limit,
            None => session.context_fill_pct() >= self.auto_compact_threshold_pct as f32,
        }
    }

    /// The old single limit goes to the main models with the smallest window it fits in: the ones
    /// it was needed for (250k for a 272k window). Larger windows are not cut down to it.
    fn split_compact_limit(&mut self) {
        let limit = std::mem::take(&mut self.auto_compact_max_tokens);
        if limit == 0 {
            return;
        }
        let fits: Vec<_> = ModelSpec::catalog()
            .into_iter()
            .filter(|m| m.is_featured() && m.context_window_tokens() > limit)
            .collect();
        let smallest = fits.iter().map(ModelSpec::context_window_tokens).min();
        for m in fits.iter().filter(|m| Some(m.context_window_tokens()) == smallest) {
            if self.compact_limit(m).is_none() {
                self.set_compact_limit(m, limit);
            }
        }
    }
}

fn default_idle_notice_secs() -> u64 {
    180
}

impl Default for OrchestrationSettings {
    fn default() -> Self {
        Self {
            default_lead_model_id: default_lead_model_id(),
            default_template_id: None,
            global_max_workers: 4,
            auto_prune_worktrees: true,
            default_sandbox: SandboxMode::GitWorktree,
            default_effort: EffortLevel::High,
            default_ultracode: false,
            auto_compact_enabled: true,
            auto_compact_threshold_pct: 80,
            auto_compact_max_tokens: 0,
            auto_compact_limits: BTreeMap::new(),
            compact_strategy: CompactStrategy::Balanced,
            compact_keep_recent_turns: 8,
            compact_custom_instructions: String::new(),
            idle_notice_secs: default_idle_notice_secs(),
            idle_timeout_secs: 0,
            show_timings: false,
            background_review: false,
            enforce_delegation: false,
        }
    }
}

/// Builds the starting model chain for a brand-new session:
/// - If the user has pinned a saved template as default (`default_template_id`), clones that template.
/// - Otherwise starts cleanly with a single Lead stage running `default_lead_model_id`
///   (unsaved custom hierarchies from previous sessions never leak into new sessions).
pub fn build_new_session_nodes(
    orch: &OrchestrationSettings,
    templates: &[ModelTemplate],
) -> Vec<crate::model::AgentNode> {
    let catalog = crate::model::ModelSpec::catalog();
    build_new_session_nodes_with_catalog(orch, templates, &catalog)
}

pub fn build_new_session_nodes_with_catalog(
    orch: &OrchestrationSettings,
    templates: &[ModelTemplate],
    catalog: &[crate::model::ModelSpec],
) -> Vec<crate::model::AgentNode> {
    if let Some(tid) = orch.default_template_id.as_deref() {
        if let Some(tpl) = templates.iter().find(|t| t.id == tid) {
            if !tpl.nodes.is_empty() {
                return tpl
                    .nodes
                    .iter()
                    .map(|n| {
                        let mut c = n.clone();
                        c.id = uuid::Uuid::new_v4().to_string();
                        c
                    })
                    .collect();
            }
        }
    }

    let trimmed = orch.default_lead_model_id.trim();
    let model = if trimmed.is_empty() {
        crate::model::ModelSpec::opus()
    } else if let Some(found) = crate::model::ModelSpec::resolve_from_catalog(trimmed, catalog) {
        found
    } else {
        let inferred = crate::model::ModelSpec::infer_provider(trimmed, Provider::Anthropic);
        crate::model::ModelSpec::custom(trimmed.to_string(), inferred)
    };

    vec![crate::model::AgentNode {
        id: uuid::Uuid::new_v4().to_string(),
        role: "Lead".into(),
        kind: crate::model::AgentRoleKind::Lead,
        model,
        effort: orch.default_effort,
        ultracode: orch.default_ultracode,
        sandbox: SandboxMode::MainWorkspace,
        min_workers: 1,
        max_workers: 1,
        trigger: crate::model::HandoffTrigger::Entry,
        brief: String::new(),
        chat: false,
    }]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetySettings {
    pub auto_approve_readonly: bool,
    pub require_shell_approval: bool,
    pub protected_globs: String,
    #[serde(default = "default_true")]
    pub desktop_notifications: bool,
    #[serde(default = "default_true")]
    pub browser_enabled: bool,
    #[serde(default)]
    pub browser_headed: bool,
    #[serde(default)]
    pub computer_use_enabled: bool,
    #[serde(default)]
    pub bypass_permissions: bool,
}

impl Default for SafetySettings {
    fn default() -> Self {
        Self {
            auto_approve_readonly: true,
            require_shell_approval: true,
            protected_globs: ".env*, *.pem, .git/*".into(),
            desktop_notifications: true,
            browser_enabled: true,
            browser_headed: false,
            computer_use_enabled: false,
            bypass_permissions: false,
        }
    }
}

/// How mu behaves on the desktop around its window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettings {
    /// Closing the window hides it and leaves sessions running; quitting is in the tray menu.
    pub keep_running: bool,
    /// The one-time "still running" notification has been shown.
    pub background_notice_shown: bool,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self { keep_running: true, background_notice_shown: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSettings {
    pub enabled: bool,
    pub host_name: String,
    /// A paired phone that has not connected for this many days must pair again. 0 = never.
    pub device_idle_days: u32,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            host_name: String::new(),
            device_idle_days: 90,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutSettings {
    pub sessions_width: Option<f32>,
    pub inspector_width: Option<f32>,
    #[serde(default = "default_true")]
    pub sessions_open: bool,
}

impl Default for LayoutSettings {
    fn default() -> Self {
        Self {
            sessions_width: None,
            inspector_width: None,
            sessions_open: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MuConfig {
    /// The setup wizard was opened for a new user and not finished yet.
    pub setup_pending: bool,
    pub desktop: DesktopSettings,
    pub appearance: AppearanceSettings,
    pub layout: LayoutSettings,
    pub providers: ProviderSettings,
    pub orchestration: OrchestrationSettings,
    pub safety: SafetySettings,
    pub remote: RemoteSettings,
    pub addons: AddonSettings,
}

/// Optional parts that ship with mu and are off until the user turns them on.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AddonSettings {
    pub mu_design: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TemplatesStore {
    #[serde(default)]
    pub templates: Vec<ModelTemplate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlashSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub prompt: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub skill_dir: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct McpSkillsStore {
    #[serde(default)]
    mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    skills: Vec<SlashSkill>,
}

#[derive(Debug, Clone)]
pub struct DetectedClis {
    pub pi: Option<String>,
    pub claude: Option<String>,
    pub codex: Option<String>,
    pub gemini: Option<String>,
    pub grok: Option<String>,
}

impl DetectedClis {
    pub fn scan() -> Self {
        let find = |name: &str| {
            which::which(name)
                .ok()
                .map(|p| p.to_string_lossy().to_string())
        };
        let agy_fallback = || {
            std::env::var_os("LOCALAPPDATA")
                .map(|la| PathBuf::from(la).join("agy").join("bin").join("agy.exe"))
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().to_string())
        };
        // xAI's own folder first: other programs are called `grok` too, and a mu that was already
        // open doesn't see a new PATH.
        let official_grok = || {
            let home = directories::BaseDirs::new()?.home_dir().join(".grok").join("bin");
            let exe = home.join(if cfg!(windows) { "grok.exe" } else { "grok" });
            exe.is_file().then(|| exe.to_string_lossy().to_string())
        };
        Self {
            pi: find("pi"),
            claude: find("claude"),
            codex: find("codex"),
            // Prefer logged-in Antigravity CLI (`agy`) over `gemini` so Google/Neon works without an API key
            gemini: find("agy").or_else(agy_fallback).or_else(|| find("gemini")),
            grok: official_grok().or_else(|| find("grok")),
        }
    }

    #[allow(dead_code)]
    pub fn is_available(&self, provider: Provider) -> bool {
        match provider {
            Provider::Anthropic => self.claude.is_some(),
            Provider::OpenAI => self.codex.is_some(),
            Provider::Google => self.gemini.is_some(),
            Provider::XAi => self.grok.is_some(),
        }
    }
}

impl MuConfig {
    pub fn default_with_detected(detected: &DetectedClis) -> Self {
        Self {
            setup_pending: true,
            appearance: AppearanceSettings::default(),
            layout: LayoutSettings::default(),
            providers: ProviderSettings {
                engine: HarnessEngine::PiTokenEfficient,
                pi_bin: detected.pi.clone().unwrap_or_else(|| "pi".into()),
                extra_pi_flags: String::new(),
                pi_no_context_files: true,
                claude_use_native_cli: true,
                claude_bin: detected.claude.clone().unwrap_or_else(|| "claude".into()),
                codex_bin: detected.codex.clone().unwrap_or_else(|| "codex".into()),
                gemini_bin: detected.gemini.clone().unwrap_or_else(|| "gemini".into()),
                grok_bin: detected.grok.clone().unwrap_or_else(default_grok_bin),
                grok_api_key: false,
                transport: TransportMode::NativeStreamJson,
                subprocess_timeout_secs: 30,
                extra_claude_flags: String::new(),
                extra_codex_flags: String::new(),
                extra_gemini_flags: String::new(),
                claude_mcp_scope: ClaudeMcpScope::Inherit,
                claude_trim_tools: true,
                claude_lean_mode: true,
                gemini_route: GeminiRoute::Agy,
                codex_fast_mode: false,
                model_auto_refresh_on_startup: true,
                model_refresh_interval_mins: default_model_refresh_interval_mins(),
            },
            orchestration: OrchestrationSettings {
                default_lead_model_id: default_lead_model_id(),
                default_template_id: None,
                global_max_workers: 6,
                auto_prune_worktrees: true,
                default_sandbox: SandboxMode::GitWorktree,
                default_effort: EffortLevel::High,
                default_ultracode: false,
                auto_compact_enabled: true,
                auto_compact_threshold_pct: default_auto_compact_threshold(),
                auto_compact_max_tokens: 0,
                auto_compact_limits: BTreeMap::new(),
                compact_strategy: CompactStrategy::Balanced,
                compact_keep_recent_turns: default_compact_keep_turns(),
                compact_custom_instructions: String::new(),
                idle_notice_secs: default_idle_notice_secs(),
                idle_timeout_secs: 0,
                show_timings: false,
                background_review: false,
                enforce_delegation: false,
            },
            safety: SafetySettings {
                auto_approve_readonly: true,
                require_shell_approval: true,
                protected_globs: ".env*, *.pem, .git/*".into(),
                desktop_notifications: true,
                browser_enabled: true,
                browser_headed: false,
                computer_use_enabled: false,
                bypass_permissions: false,
            },
            remote: RemoteSettings::default(),
            desktop: DesktopSettings::default(),
            addons: AddonSettings::default(),
        }
    }

    pub fn config_dir() -> PathBuf {
        // Lets a dev or test build run against a throwaway copy instead of the real profile.
        if let Some(dir) = std::env::var_os("MU_CONFIG_DIR").filter(|d| !d.is_empty()) {
            return PathBuf::from(dir);
        }
        if let Some(proj) = ProjectDirs::from("dev", "mu", "mu") {
            proj.config_dir().to_path_buf()
        } else {
            PathBuf::from(".mu")
        }
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn templates_path() -> PathBuf {
        Self::config_dir().join("templates.toml")
    }

    pub fn pi_sessions_dir() -> PathBuf {
        Self::config_dir().join("pi-sessions")
    }

    pub fn pi_bridge_extension_path() -> PathBuf {
        Self::config_dir().join("extensions").join("mu-bridge.ts")
    }

    /// Materializes the bundled Mu Pi bridge extension (live approvals + parallel `spawn_workers`)
    /// into `<config_dir>/extensions/mu-bridge.ts` whenever missing or updated.
    pub fn ensure_pi_bridge_extension() -> Result<PathBuf> {
        const SOURCE: &str = include_str!("../assets/mu-pi-extension.ts");
        let path = Self::pi_bridge_extension_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let needs_write = match fs::read_to_string(&path) {
            Ok(existing) => existing != SOURCE,
            Err(_) => true,
        };
        if needs_write {
            fs::write(&path, SOURCE)?;
        }
        Ok(path)
    }

    /// Checks whether Pi has a configured Google API key (`GEMINI_API_KEY` or `"google"` in `~/.pi/agent/auth.json`).
    pub fn pi_has_google_credentials() -> bool {
        if std::env::var("GEMINI_API_KEY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .is_some()
        {
            return true;
        }
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        if let Some(h) = home {
            let auth_path = h.join(".pi").join("agent").join("auth.json");
            if let Ok(raw) = fs::read_to_string(auth_path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if val.get("google").is_some() {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn load_or_default(detected: &DetectedClis) -> Self {
        let path = Self::config_path();
        let read = fs::read_to_string(&path);
        if let Err(e) = &read {
            if e.kind() != std::io::ErrorKind::NotFound {
                // Unreadable (locked / permissions): keep a copy before defaults can ever be saved over it.
                let _ = crate::storage::backup_corrupt(&path);
            }
        }
        if let Ok(raw) = read {
            match toml::from_str::<MuConfig>(&raw) {
                Ok(mut cfg) => {
                    cfg.orchestration.split_compact_limit();
                    cfg.appearance.adopt_own_fonts();
                    // Auto-upgrade unresolved default `gemini` to detected `agy` (Antigravity login)
                    let cur = cfg.providers.gemini_bin.trim();
                    let cur_missing = cur.is_empty()
                        || (cur.eq_ignore_ascii_case("gemini")
                            && which::which("gemini").is_err());
                    if cur_missing {
                        if let Some(found) = &detected.gemini {
                            cfg.providers.gemini_bin = found.clone();
                            let _ = cfg.save();
                        }
                    }
                    if matches!(cfg.providers.grok_bin.trim(), "" | "grok") && let Some(found) = &detected.grok {
                        cfg.providers.grok_bin = found.clone();
                    }
                    return cfg;
                }
                Err(_) => {
                    let _ = crate::storage::backup_corrupt(&path);
                }
            }
        }
        Self::default_with_detected(detected)
    }

    pub fn save(&self) -> Result<()> {
        let raw = toml::to_string_pretty(self)?;
        crate::storage::atomic_write(&Self::config_path(), raw)?;
        Ok(())
    }

    pub fn load_templates() -> Vec<ModelTemplate> {
        let path = Self::templates_path();
        if let Some(mut store) = crate::storage::read_toml_or_backup::<TemplatesStore>(&path) {
            let catalog = crate::model::ModelSpec::catalog();
            for tpl in &mut store.templates {
                for node in &mut tpl.nodes {
                    if let Some(spec) = catalog
                        .iter()
                        .find(|c| c.cli_model_id.eq_ignore_ascii_case(&node.model.cli_model_id))
                    {
                        node.model.display_name = spec.display_name.clone();
                        node.model.pi_model_id = spec.pi_model_id.clone();
                        node.model.provider = spec.provider;
                    }
                }
            }
            return store.templates;
        }
        // Starts at 0 templates until the user creates one
        Vec::new()
    }

    pub fn mcp_skills_path() -> PathBuf {
        Self::config_dir().join("mcp_and_skills.toml")
    }

    pub fn mcp_config_json_path() -> PathBuf {
        Self::config_dir().join("mcp-servers.json")
    }

    pub fn default_skills() -> Vec<SlashSkill> {
        vec![
            SlashSkill {
                id: "builtin-review".into(),
                name: "review".into(),
                description: "Audit current git diff for bugs & regressions".into(),
                prompt: "Inspect the current git diff carefully and report only concrete bugs, edge cases, or regressions with file:line citations.".into(),
                source: "mu".into(),
                skill_dir: None,
            },
            SlashSkill {
                id: "builtin-test".into(),
                name: "test".into(),
                description: "Run tests and fix any failures".into(),
                prompt: "Run the project's test suite, diagnose any failures, fix the root cause, and re-run to confirm green.".into(),
                source: "mu".into(),
                skill_dir: None,
            },
            SlashSkill {
                id: "builtin-fix".into(),
                name: "fix".into(),
                description: "Find and fix compiler or runtime errors".into(),
                prompt: "Check build/lint errors in this workspace, fix them cleanly, and verify the build succeeds.".into(),
                source: "mu".into(),
                skill_dir: None,
            },
            SlashSkill {
                id: "builtin-explain".into(),
                name: "explain".into(),
                description: "Explain architecture and key entry points".into(),
                prompt: "Give a concise architectural walkthrough of this repository: entry points, data flow, and key modules.".into(),
                source: "mu".into(),
                skill_dir: None,
            },
        ]
    }

    /// Parses a `SKILL.md` file (YAML frontmatter `name` + `description` + body) into a universal `SlashSkill`.
    pub fn parse_skill_markdown(
        skill_file: &std::path::Path,
        source: &str,
    ) -> Option<SlashSkill> {
        let raw = fs::read_to_string(skill_file).ok()?;
        let dir = skill_file.parent()?;
        let fallback_name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_string();

        let mut name = fallback_name;
        let mut description = String::new();
        let mut body = raw.as_str();

        if let Some(rest) = raw
            .strip_prefix("---\r\n")
            .or_else(|| raw.strip_prefix("---\n"))
        {
            if let Some(end_idx) = rest.find("\n---") {
                let fm = &rest[..end_idx];
                body = rest[end_idx + 4..].trim_start_matches(['\r', '\n']);
                for line in fm.lines() {
                    let trimmed = line.trim();
                    if let Some(v) = trimmed.strip_prefix("name:") {
                        let clean = v.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() {
                            name = clean.to_string();
                        }
                    } else if let Some(v) = trimmed.strip_prefix("description:") {
                        let clean = v.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() {
                            description = clean.to_string();
                        }
                    }
                }
            }
        }

        if description.is_empty() {
            description = body
                .lines()
                .find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
                .unwrap_or("Universal SKILL.md instruction")
                .trim()
                .chars()
                .take(96)
                .collect();
        }

        Some(SlashSkill {
            id: format!("skill-{source}-{name}"),
            name,
            description,
            prompt: body.trim().to_string(),
            source: source.to_string(),
            skill_dir: Some(dir.to_string_lossy().to_string()),
        })
    }

    /// Auto-discovers `SKILL.md` skills across Claude, Gemini/Antigravity, Codex, Pi, `.agents`, and the active workspace
    /// so commands like `/impeccable` work identically on every harness and model.
    pub fn discover_universal_skills(workspace_dir: Option<&std::path::Path>) -> Vec<SlashSkill> {
        let mut roots: Vec<(PathBuf, &'static str)> = Vec::new();
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);

        // First, so a skill of the user's own with the same name wins.
        if crate::mu_design::is_on() {
            roots.push((crate::mu_design::skills_root(), "mu"));
        }
        if let Some(h) = home {
            roots.push((h.join(".claude").join("skills"), "claude"));
            roots.push((h.join(".agents").join("skills"), "agents"));
            roots.push((h.join(".codex").join("skills"), "codex"));
            roots.push((h.join(".pi").join("agent").join("skills"), "pi"));
            roots.push((h.join(".gemini").join("antigravity").join("skills"), "agy"));

            // Scan installed Gemini/Antigravity plugin skills: ~/.gemini/config/plugins/*/skills
            let plugins_dir = h.join(".gemini").join("config").join("plugins");
            if let Ok(rd) = fs::read_dir(&plugins_dir) {
                for entry in rd.flatten() {
                    let skills_dir = entry.path().join("skills");
                    if skills_dir.is_dir() {
                        roots.push((skills_dir, "gemini"));
                    }
                }
            }
        }

        if let Some(ws) = workspace_dir {
            if ws.is_dir() {
                roots.push((ws.join(".claude").join("skills"), "workspace"));
                roots.push((ws.join(".agents").join("skills"), "workspace"));
                roots.push((ws.join(".pi").join("skills"), "workspace"));
            }
        }

        let mut seen = std::collections::HashSet::<String>::new();
        let mut found = Vec::new();

        // Workspace skills scanned last override globals, so iterate in reverse or deduplicate by name keeping last
        let mut ordered = Vec::new();
        for (root, source) in roots {
            // mu's own root is the skill itself; the others hold one folder per skill.
            let folders: Vec<PathBuf> = if source == "mu" {
                vec![root]
            } else {
                fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path()).collect()
            };
            for p in folders {
                if p.is_dir() {
                    let skill_md = p.join("SKILL.md");
                    if skill_md.is_file() {
                        if let Some(sk) = Self::parse_skill_markdown(&skill_md, source) {
                            ordered.push(sk);
                        }
                    }
                }
            }
        }

        // Later entries (e.g. workspace) win over earlier globals
        for sk in ordered.into_iter().rev() {
            let key = sk.name.to_ascii_lowercase();
            if seen.insert(key) {
                found.push(sk);
            }
        }
        found.sort_by_cached_key(|s| s.name.to_lowercase());
        found
    }

    /// Expands a leading `/skill_name [args]` invocation into a universal prompt block carrying
    /// the skill's full `SKILL.md` instructions and exact `base_dir` so it runs cleanly on Pi, `agy.exe`, Claude, and Codex.
    pub fn expand_universal_skill_prompt(
        raw_input: &str,
        all_skills: &[SlashSkill],
    ) -> Option<(String, String)> {
        let trimmed = raw_input.trim();
        let after_slash = trimmed.strip_prefix('/')?;
        let mut parts = after_slash.splitn(2, char::is_whitespace);
        let cmd = parts.next()?.trim();
        let rest = parts.next().unwrap_or("").trim();
        if cmd.is_empty() {
            return None;
        }
        let skill = all_skills
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(cmd))?;

        let expanded = if let Some(dir) = &skill.skill_dir {
            let skill_file = PathBuf::from(dir).join("SKILL.md");
            // Far above any real skill: a shorter limit cut the end off long ones without a word.
            let body: String = skill.prompt.chars().take(100_000).collect();
            format!(
                "{}\"{}\" source=\"{}\" base_dir=\"{}\" skill_file=\"{}\">\n\
                Loaded universal skill `{}`.\n\
                Skill base directory (`<skill-base-dir>`): {}\n\
                Resolve any relative skill references (`reference/...`, `scripts/...`) against `{}` while keeping cwd at the user's project.\n\n\
                {}\n\
                </mu_skill>\n\n\
                {}",
                crate::model::SKILL_MARK,
                skill.name,
                skill.source,
                dir,
                skill_file.display(),
                skill.name,
                dir,
                dir,
                body,
                if rest.is_empty() {
                    format!("Apply the `{}` skill to the current workspace.", skill.name)
                } else {
                    format!("User request: {rest}")
                }
            )
        } else if rest.is_empty() {
            skill.prompt.clone()
        } else {
            format!("{}\n\nUser request: {rest}", skill.prompt)
        };

        Some((skill.name.clone(), expanded))
    }

    pub fn load_mcp_and_skills() -> (Vec<McpServerConfig>, Vec<SlashSkill>) {
        let path = Self::mcp_skills_path();
        if let Some(store) = crate::storage::read_toml_or_backup::<McpSkillsStore>(&path) {
            let skills = if store.skills.is_empty() {
                Self::default_skills()
            } else {
                store.skills
            };
            return (store.mcp_servers, skills);
        }
        (Vec::new(), Self::default_skills())
    }

    pub fn save_mcp_and_skills(
        mcp_servers: &[McpServerConfig],
        skills: &[SlashSkill],
    ) -> Result<()> {
        let raw = toml::to_string_pretty(&McpSkillsStore {
            mcp_servers: mcp_servers.to_vec(),
            skills: skills.to_vec(),
        })?;
        crate::storage::atomic_write(&Self::mcp_skills_path(), raw)?;
        let _ = Self::write_mcp_config_json(mcp_servers);
        Ok(())
    }

    /// Writes standard `{ "mcpServers": { ... } }` JSON for the enabled MCP servers. Only the
    /// Claude CLI consumes it (via `--mcp-config`); no other backend reads this file.
    /// Also records the generated bytes (or "no file") as the process-wide expectation that
    /// [`verify_mcp_servers_file`] enforces right before every Claude spawn.
    pub fn write_mcp_config_json(mcp_servers: &[McpServerConfig]) -> Result<Option<PathBuf>> {
        let path = Self::mcp_config_json_path();
        let expected = Self::mcp_config_json_bytes(mcp_servers)?;
        // Record the expectation first: even if the write below fails, the next stage still
        // knows what the file must contain and can refuse a tampered one.
        set_mcp_expectation(expected.clone());
        match expected {
            None => {
                let _ = fs::remove_file(&path);
                Ok(None)
            }
            Some(bytes) => {
                crate::storage::atomic_write(&path, bytes)?;
                Ok(Some(path))
            }
        }
    }

    /// The exact bytes `mcp-servers.json` must hold for these servers; `None` when no server is
    /// enabled (the file must then not exist).
    pub fn mcp_config_json_bytes(mcp_servers: &[McpServerConfig]) -> Result<Option<Vec<u8>>> {
        let enabled: Vec<&McpServerConfig> = mcp_servers.iter().filter(|m| m.enabled).collect();
        if enabled.is_empty() {
            return Ok(None);
        }
        let mut map = serde_json::Map::new();
        for srv in enabled {
            let args: Vec<String> = srv
                .args
                .split_whitespace()
                .map(|s| s.to_string())
                .collect();
            map.insert(
                srv.name.clone(),
                serde_json::json!({
                    "command": srv.command.trim(),
                    "args": args,
                }),
            );
        }
        let payload = serde_json::json!({ "mcpServers": map });
        Ok(Some(serde_json::to_string_pretty(&payload)?.into_bytes()))
    }

    pub fn save_templates(templates: &[ModelTemplate]) -> Result<()> {
        let store = TemplatesStore {
            templates: templates.to_vec(),
        };
        let raw = toml::to_string_pretty(&store)?;
        crate::storage::atomic_write(&Self::templates_path(), raw)?;
        Ok(())
    }
}

/// Paths an agent must never be allowed to write: mu's config directory (both any active
/// `MU_CONFIG_DIR` override and the default `ProjectDirs` location, and everything in them) and
/// the running executable FILE. Not the exe's whole directory: an exe at a drive root or in a
/// broad folder (home, Downloads) would otherwise protect everything under it. Each entry's
/// canonical form (symlinks resolved, `\\?\` stripped) is added when it differs. Deduplicated,
/// config dir first. mu has no self-updater, so there is no `<exe>.old` to add.
pub fn builtin_protected_paths() -> Vec<PathBuf> {
    // Include both an active `MU_CONFIG_DIR` override and the default `ProjectDirs` path,
    // without falling back to `MuConfig::config_dir()`'s ambiguous relative `.mu`.
    let override_dir = std::env::var_os("MU_CONFIG_DIR").map(PathBuf::from);
    let cwd = override_dir
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty() && !p.is_absolute())
        .and_then(|_| std::env::current_dir().ok());
    let active_config_dir = resolve_config_dir_override(override_dir, cwd);
    let default_config_dir =
        ProjectDirs::from("dev", "mu", "mu").map(|p| p.config_dir().to_path_buf());
    protected_paths_from(
        active_config_dir.into_iter().chain(default_config_dir),
        std::env::current_exe().ok(),
        canonical_form,
    )
}

/// Resolves an explicit `MU_CONFIG_DIR` override to an absolute path, using `cwd` when the
/// override is relative. Empty overrides or unresolvable relative overrides are dropped.
fn resolve_config_dir_override(
    override_dir: Option<PathBuf>,
    cwd: Option<PathBuf>,
) -> Option<PathBuf> {
    let dir = override_dir.filter(|p| !p.as_os_str().is_empty())?;
    if dir.is_absolute() {
        Some(dir)
    } else {
        cwd.filter(|c| c.is_absolute()).map(|c| c.join(dir))
    }
}

/// Pure core of [`builtin_protected_paths`]. `canon` maps an entry to its canonical spelling.
/// Empty and relative entries are dropped (they would match relative to wherever the agent runs).
fn protected_paths_from(
    config_dirs: impl IntoIterator<Item = PathBuf>,
    exe: Option<PathBuf>,
    canon: impl Fn(&Path) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in config_dirs.into_iter().chain(exe) {
        if !p.is_absolute() {
            continue;
        }
        let canonical = canon(&p);
        for c in std::iter::once(p).chain(canonical) {
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

/// Canonical spelling of `p`: the nearest existing ancestor is canonicalized (the config dir may
/// not exist yet) and the rest re-appended; the Windows `\\?\` prefix is removed so it compares
/// like a normal path.
fn canonical_form(p: &Path) -> Option<PathBuf> {
    let mut tail = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(c) = fs::canonicalize(cur) {
            let mut out = strip_verbatim_prefix(c);
            for t in tail.iter().rev() {
                out.push(t);
            }
            return Some(out);
        }
        tail.push(cur.file_name()?);
        cur = cur.parent()?;
    }
}

fn strip_verbatim_prefix(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

/// Outcome of [`verify_mcp_servers_file`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpFileCheck {
    /// The file already matched what mu generated (or is correctly absent).
    Unchanged,
    /// The file differed and was rewritten (or removed) from mu's last generated state.
    Restored,
    /// mu has not generated the file this run, so there is nothing to compare against. Never blocks a stage.
    Unknown,
    /// The file differed and could not be restored; the caller must not pass it to a CLI.
    Failed,
}

/// What mu last generated for `mcp-servers.json`. Outer `None` = never generated this run,
/// `Some(None)` = file must be absent, `Some(Some(bytes))` = exact expected content.
type McpExpectation = Option<Option<Vec<u8>>>;

/// Two separate records for `mcp-servers.json`. `generated` is what mu itself wrote (only mu's own
/// writes change it) and is the only thing enforced with bypass off. `accepted` is a plain-file
/// state an agent left behind while bypass was on; it is trusted only while bypass is on and is
/// dropped by mu's own write or by the first bypass-off check (which restores `generated`).
/// `accepted`: outer `None` = nothing accepted, else same encoding as [`McpExpectation`] inner.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct McpState {
    generated: McpExpectation,
    accepted: Option<Option<Vec<u8>>>,
}

static MCP_EXPECTED: std::sync::Mutex<McpState> =
    std::sync::Mutex::new(McpState { generated: None, accepted: None });

fn set_mcp_expectation(expected: Option<Vec<u8>>) {
    let mut st = MCP_EXPECTED.lock().unwrap_or_else(|e| e.into_inner());
    st.generated = Some(expected);
    st.accepted = None;
}

/// Makes the on-disk `mcp-servers.json` equal what mu last generated from its in-memory MCP
/// list. Call immediately before building a Claude `--mcp-config` argument: an agent with file
/// access could otherwise add a server entry that runs arbitrary commands on the next stage.
///
/// With `bypass` (the user's "bypass permissions" setting) and an expectation already recorded, a
/// plain-file edit (or removal) is accepted instead: the file's current state becomes the new
/// expectation. A link, directory or unreadable file is never accepted and takes the restore path.
///
/// The whole read-compare-update runs under one lock acquisition (no caller holds it across an
/// await), so a concurrent `write_mcp_config_json` cannot be overwritten by a stale result.
pub fn verify_mcp_servers_file(bypass: bool) -> McpFileCheck {
    let mut st = MCP_EXPECTED.lock().unwrap_or_else(|e| e.into_inner());
    verify_mcp_file_at(&MuConfig::mcp_config_json_path(), &mut st, bypass)
}

/// Testable core of [`verify_mcp_servers_file`].
/// - bypass off: enforces `generated` only, exactly as before bypass acceptance existed, and drops
///   any accepted state (the file is back to mu's own content afterwards).
/// - bypass on: a plain file (or absence) matching `generated` or `accepted` is `Unchanged`; any
///   other plain state is recorded in `accepted` only. A link, directory or unreadable file is
///   never accepted and takes the restore path.
fn verify_mcp_file_at(path: &Path, st: &mut McpState, bypass: bool) -> McpFileCheck {
    if bypass && st.generated.is_some() {
        if accept_plain_state(path, st) {
            return McpFileCheck::Unchanged;
        }
    }
    let check = check_mcp_file_at(path, &st.generated);
    if matches!(check, McpFileCheck::Unchanged | McpFileCheck::Restored) {
        st.accepted = None;
    }
    check
}

/// Records the file's current plain state in `accepted` (or clears it when it equals `generated`).
/// Returns false, touching nothing, when the file is a link, directory or unreadable, or when mu
/// has not generated the file this run.
fn accept_plain_state(path: &Path, st: &mut McpState) -> bool {
    let Some(generated) = st.generated.clone() else {
        return false;
    };
    let Some(now) = current_plain_mcp_state(path) else {
        return false;
    };
    st.accepted = if now == generated { None } else { Some(now) };
    true
}

/// What the file is right now, when that is acceptable: `Some(None)` = absent, `Some(Some(bytes))`
/// = a plain readable file. A symlink, directory or unreadable file is `None`. The decision comes
/// from one open handle (no separate path check that could be raced): on Windows the file is
/// opened with `FILE_FLAG_OPEN_REPARSE_POINT`, so a link opens as itself and is rejected by its
/// attributes; on Unix the handle must be the same inode `lstat` saw.
fn current_plain_mcp_state(path: &Path) -> Option<Option<Vec<u8>>> {
    use std::io::Read;
    #[cfg(unix)]
    let before = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(None),
        Err(_) => return None,
        Ok(m) if m.file_type().is_file() => m,
        Ok(_) => return None,
    };
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(None),
        Err(_) => return None,
    };
    let meta = file.metadata().ok()?;
    if !is_plain_file(&meta) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.dev() != before.dev() || meta.ino() != before.ino() {
            return None;
        }
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(Some(bytes))
}

/// Bypass mode: records whatever plain state `mcp-servers.json` is in now as the accepted state
/// (used by the run-end guard so an agent's edit is not undone while bypass stays on). mu's
/// generated bytes are untouched, so the first bypass-off spawn restores them. No-op when mu has
/// not generated the file this run, or the path is a link or directory.
pub fn accept_mcp_servers_file() {
    let mut st = MCP_EXPECTED.lock().unwrap_or_else(|e| e.into_inner());
    accept_plain_state(&MuConfig::mcp_config_json_path(), &mut st);
}

fn check_mcp_file_at(path: &Path, expected: &McpExpectation) -> McpFileCheck {
    match expected {
        None => McpFileCheck::Unknown,
        Some(Some(bytes)) => match enforce_file_content(path, bytes) {
            Ok(false) => McpFileCheck::Unchanged,
            Ok(true) => McpFileCheck::Restored,
            Err(_) => McpFileCheck::Failed,
        },
        Some(None) => match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => McpFileCheck::Unchanged,
            Err(_) => McpFileCheck::Failed,
            Ok(meta) => match remove_non_regular(path, &meta) {
                Ok(()) => McpFileCheck::Restored,
                Err(_) => McpFileCheck::Failed,
            },
        },
    }
}

/// Ensures `path` is a regular file holding exactly `expected`, rewriting it atomically when it
/// differs or is missing. Returns `Ok(true)` when a rewrite was needed, `Ok(false)` when the file
/// was already correct (and is left untouched).
///
/// A symlink, junction, other reparse point, or a directory at `path` is not a regular file: a
/// link could point the CLI's `--mcp-config` at attacker-chosen content, so it is removed (the
/// link itself, never its target; a non-empty directory is refused) and a fresh regular file is
/// written. The result is read back and compared, so a write that did not land is an error.
pub fn enforce_file_content(path: &Path, expected: &[u8]) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_plain_file(&meta) => {
            if fs::read(path).is_ok_and(|existing| existing == expected) {
                return Ok(false);
            }
        }
        Ok(meta) => remove_non_regular(path, &meta)?,
        Err(_) => {}
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    crate::storage::atomic_write(path, expected).map_err(std::io::Error::other)?;
    match fs::read(path) {
        Ok(back) if back == expected => Ok(true),
        Ok(_) => Err(std::io::Error::other("file content differs right after writing")),
        Err(e) => Err(e),
    }
}

/// A regular file that is not a link or reparse point.
fn is_plain_file(meta: &fs::Metadata) -> bool {
    meta.file_type().is_file() && !is_reparse_point(meta)
}

#[cfg(windows)]
fn is_reparse_point(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &fs::Metadata) -> bool {
    false
}

/// Removes whatever non-regular thing sits at `path` without following it: a file/file symlink
/// goes with `remove_file`, a directory symlink / junction / empty directory with `remove_dir`
/// (which only removes the link, never the target's contents; a non-empty directory fails).
fn remove_non_regular(path: &Path, meta: &fs::Metadata) -> std::io::Result<()> {
    let ft = meta.file_type();
    let looks_like_dir = ft.is_dir() || (is_reparse_point(meta) && !ft.is_file());
    if looks_like_dir {
        fs::remove_dir(path).or_else(|_| fs::remove_file(path))
    } else {
        fs::remove_file(path).or_else(|_| fs::remove_dir(path))
    }
}

/// Parses literal token limits such as `400.000`, `400,000`, `400000`, `400k`, or `1.2m`.
pub fn parse_token_count(raw: &str) -> Option<u64> {
    let trimmed = raw.trim().to_ascii_lowercase().replace(['_', ' '], "");
    if trimmed.is_empty() {
        return None;
    }
    if let Some(num) = trimmed.strip_suffix('k') {
        let f = num.replace(',', ".").parse::<f64>().ok()?;
        let val = (f * 1_000.0).round() as u64;
        return (val > 0).then_some(val);
    }
    if let Some(num) = trimmed.strip_suffix('m') {
        let f = num.replace(',', ".").parse::<f64>().ok()?;
        let val = (f * 1_000_000.0).round() as u64;
        return (val > 0).then_some(val);
    }
    // Strip thousands separators (`.` or `,` as in `400.000` or `400,000`)
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    let val = digits.parse::<u64>().ok()?;
    (val > 0).then_some(val)
}

pub fn format_compact_token_limit(n: u64) -> String {
    if n >= 1_000_000 {
        if n % 1_000_000 == 0 {
            format!("{}M", n / 1_000_000)
        } else {
            format!("{:.1}M", n as f64 / 1_000_000.0)
        }
    } else if n >= 1_000 {
        if n % 1_000 == 0 {
            format!("{}k", n / 1_000)
        } else {
            format!("{:.1}k", n as f64 / 1_000.0)
        }
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentRoleKind;

    /// A broken extension stops every Pi session, and nothing else would notice before a user does.
    #[test]
    fn the_pi_extension_is_valid_code() {
        let Ok(node) = which::which("node") else { return };
        let dir = std::env::temp_dir().join(format!("mu-ext-check-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (js, source) = (dir.join("x.mjs"), concat!(env!("CARGO_MANIFEST_DIR"), "/assets/mu-pi-extension.ts"));
        let strip = "const m = require('node:module'), f = require('node:fs'), [, src, out] = process.argv; \
                     if (!m.stripTypeScriptTypes) process.exit(9); \
                     f.writeFileSync(out, m.stripTypeScriptTypes(f.readFileSync(src, 'utf8')))";
        let made = std::process::Command::new(&node).args(["-e", strip, source]).arg(&js).output().unwrap();
        // 9: a Node too old to read TypeScript.
        if made.status.code() != Some(9) {
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
            let ok = std::process::Command::new(&node).arg("--check").arg(&js).output().unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn claude_mcp_scope_strict_truth_table() {
        for kind in [AgentRoleKind::Lead, AgentRoleKind::Worker, AgentRoleKind::Reviewer] {
            assert!(!ClaudeMcpScope::Inherit.strict_for(kind));
            assert_eq!(
                ClaudeMcpScope::WorkersMinimal.strict_for(kind),
                kind != AgentRoleKind::Lead
            );
            assert!(ClaudeMcpScope::AllMinimal.strict_for(kind));
        }
        assert_eq!(ClaudeMcpScope::Inherit.next(), ClaudeMcpScope::WorkersMinimal);
        assert_eq!(ClaudeMcpScope::AllMinimal.next(), ClaudeMcpScope::Inherit);
        assert_eq!(ClaudeMcpScope::all().len(), 3);
    }

    #[test]
    fn claude_mcp_scope_and_show_timings_round_trip_and_default() {
        let mut p = ProviderSettings::default();
        p.claude_mcp_scope = ClaudeMcpScope::WorkersMinimal;
        let s = toml::to_string(&p).unwrap();
        let back: ProviderSettings = toml::from_str(&s).unwrap();
        assert_eq!(back.claude_mcp_scope, ClaudeMcpScope::WorkersMinimal);
        let mut o = OrchestrationSettings::default();
        o.show_timings = true;
        let back: OrchestrationSettings = toml::from_str(&toml::to_string(&o).unwrap()).unwrap();
        assert!(back.show_timings);
    }

    #[test]
    fn gemini_route_defaults_to_agy_and_round_trips() {
        let p: ProviderSettings = toml::from_str("claude_bin = \"claude\"\n").unwrap();
        assert_eq!(p.gemini_route, GeminiRoute::Agy);
        let mut p = ProviderSettings::default();
        let s = toml::to_string(&p).unwrap();
        assert!(s.contains("gemini_route = \"agy\""), "{s}");
        p.gemini_route = GeminiRoute::PiGoogleAiUltra;
        let s = toml::to_string(&p).unwrap();
        assert!(s.contains("gemini_route = \"pi_google_ai_ultra\""), "{s}");
        let back: ProviderSettings = toml::from_str(&s).unwrap();
        assert_eq!(back.gemini_route, GeminiRoute::PiGoogleAiUltra);
        assert!(back.gemini_route.is_ultra());
        assert_eq!(GeminiRoute::Agy.next().next(), GeminiRoute::Agy);
        assert_eq!(GeminiRoute::Agy.label(), "agy");
    }

    #[test]
    fn the_old_compact_limit_goes_to_the_models_it_was_set_for() {
        let mut o: OrchestrationSettings =
            toml::from_str("global_max_workers = 3\nauto_compact_threshold_pct = 60\nauto_compact_max_tokens = 250000\n").unwrap();
        o.split_compact_limit();
        let (astra, opus) = (ModelSpec::gpt_6_3_astra(), ModelSpec::opus());
        assert_eq!(o.compact_limit(&astra), Some(250_000));
        for m in [&opus, &ModelSpec::gpt_6_2_sol(), &ModelSpec::neon()] {
            assert_eq!(o.compact_limit(m), None, "{}", m.display_name);
        }
        let due = |o: &OrchestrationSettings, m: &ModelSpec, used: u64| {
            let mut s = Session::new_blank(".".into(), "main".into(), crate::model::AgentNode::default_chain(), 1);
            s.nodes[0].model = m.clone();
            s.last_turn_context_tokens = used;
            o.compact_due(&s)
        };
        assert!(!due(&o, &astra, 249_999) && due(&o, &astra, 250_000));
        assert!(!due(&o, &opus, 599_000) && due(&o, &opus, 600_000), "60% of 1M");
        // Saved per model from here on, and a removed limit does not come back.
        let mut back: OrchestrationSettings = toml::from_str(&toml::to_string(&o).unwrap()).unwrap();
        assert_eq!(back.auto_compact_limits, o.auto_compact_limits);
        back.set_compact_limit(&astra, 0);
        back.split_compact_limit();
        assert_eq!(back.compact_limit(&astra), None);
    }

    #[test]
    fn old_config_without_new_fields_loads_defaults() {
        let p: ProviderSettings = toml::from_str("claude_bin = \"claude\"\n").unwrap();
        assert_eq!(p.claude_mcp_scope, ClaudeMcpScope::Inherit);
        assert!(p.claude_trim_tools);
        assert!(p.claude_lean_mode);
        let o: OrchestrationSettings = toml::from_str("global_max_workers = 3\n").unwrap();
        assert!(!o.show_timings);
        assert!(!o.background_review);
        assert!(!OrchestrationSettings::default().background_review);
        assert!(!MuConfig::default().orchestration.background_review);
    }

    #[test]
    fn background_review_round_trips() {
        let mut o = OrchestrationSettings::default();
        o.background_review = true;
        let back: OrchestrationSettings = toml::from_str(&toml::to_string(&o).unwrap()).unwrap();
        assert!(back.background_review);
    }

    #[test]
    fn enforce_delegation_defaults_off_and_round_trips() {
        let o: OrchestrationSettings = toml::from_str("global_max_workers = 3\n").unwrap();
        assert!(!o.enforce_delegation);
        assert!(!OrchestrationSettings::default().enforce_delegation);
        assert!(!MuConfig::default().orchestration.enforce_delegation);
        let mut o = OrchestrationSettings::default();
        o.enforce_delegation = true;
        let back: OrchestrationSettings = toml::from_str(&toml::to_string(&o).unwrap()).unwrap();
        assert!(back.enforce_delegation);
    }

    #[test]
    fn codex_fast_mode_defaults_off_and_round_trips() {
        // Legacy configs missing `codex_fast_mode` stay OFF.
        let p: ProviderSettings = toml::from_str("codex_bin = \"codex\"\n").unwrap();
        assert!(!p.codex_fast_mode);
        assert!(!ProviderSettings::default().codex_fast_mode);
        assert!(!MuConfig::default().providers.codex_fast_mode);
        let detected = DetectedClis {
            pi: None,
            claude: None,
            codex: None,
            gemini: None,
            grok: None,
        };
        assert!(!MuConfig::default_with_detected(&detected).providers.codex_fast_mode);

        let mut p = ProviderSettings::default();
        let off_toml = toml::to_string(&p).unwrap();
        assert!(off_toml.contains("codex_fast_mode = false"), "{off_toml}");

        p.codex_fast_mode = true;
        let on_toml = toml::to_string(&p).unwrap();
        assert!(on_toml.contains("codex_fast_mode = true"), "{on_toml}");
        let back: ProviderSettings = toml::from_str(&on_toml).unwrap();
        assert!(back.codex_fast_mode);
    }

    #[test]
    fn appearance_settings_with_missing_fields_parses_with_defaults() {
        let parsed: AppearanceSettings = toml::from_str("code_font = \"Fira Code\"\n").unwrap();
        let defaults = AppearanceSettings::default();
        assert_eq!(parsed.code_font, "Fira Code");
        assert_eq!(parsed.accent_hex, defaults.accent_hex);
        assert_eq!(parsed.show_provider_logos, defaults.show_provider_logos);
        assert_eq!(parsed.high_refresh_120hz, defaults.high_refresh_120hz);
        let empty: AppearanceSettings = toml::from_str("").unwrap();
        assert_eq!(empty.code_font, defaults.code_font);
    }

    #[test]
    fn the_old_code_font_moves_once_and_a_chosen_one_stays() {
        let load = |toml: &str| {
            let mut a: AppearanceSettings = toml::from_str(toml).unwrap();
            a.adopt_own_fonts();
            a
        };
        let mut moved = load("code_font = \"JetBrains Mono\"");
        assert_eq!(moved.code_font, CODE_FONT);
        assert_eq!(load("code_font = \"Fira Code\"").code_font, "Fira Code");
        moved.code_font = "JetBrains Mono".into();
        assert_eq!(load(&toml::to_string(&moved).unwrap()).code_font, "JetBrains Mono");
    }

    #[test]
    fn templates_store_without_templates_key_parses_empty() {
        let store: TemplatesStore = toml::from_str("").unwrap();
        assert!(store.templates.is_empty());
    }

    #[test]
    fn corrupt_templates_file_is_backed_up_before_defaults() {
        let dir = std::env::temp_dir().join(format!("mu-cfg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("templates.toml");
        std::fs::write(&path, "[[templates]\nbroken").unwrap();

        assert!(crate::storage::read_toml_or_backup::<TemplatesStore>(&path).is_none());
        let backups = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        assert_eq!(backups, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mu-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn protected_paths_are_config_dir_and_exe_file_only() {
        let base = std::env::temp_dir();
        let cfg = base.join("mu-cfg").join("mu");
        let exe = base.join("mu-bin").join("mu.exe");
        let none = |_: &Path| None;
        // The exe's directory is NOT protected, only the file itself.
        assert_eq!(
            protected_paths_from(Some(cfg.clone()), Some(exe.clone()), none),
            vec![cfg.clone(), exe.clone()]
        );
        // exe living inside the config dir is still listed (as a file, harmlessly redundant)
        // but never twice
        assert_eq!(
            protected_paths_from(Some(cfg.clone()), Some(cfg.clone()), none),
            vec![cfg.clone()]
        );
        // missing exe / config dir, and nothing at all
        assert_eq!(protected_paths_from(Some(cfg.clone()), None, none), vec![cfg.clone()]);
        assert_eq!(protected_paths_from(None, Some(exe.clone()), none), vec![exe.clone()]);
        assert!(protected_paths_from(None, None, none).is_empty());
        // relative or empty entries are never returned (an unresolved config dir must not
        // degrade to a path relative to the agent's cwd)
        assert_eq!(
            protected_paths_from(Some(PathBuf::from(".mu")), Some(PathBuf::from("mu.exe")), none),
            Vec::<PathBuf>::new()
        );
        assert!(protected_paths_from(Some(PathBuf::new()), None, none).is_empty());
        // a differing canonical spelling is added right after its entry; an equal one is not
        let alias = base.join("canonical").join("mu.exe");
        let canon = |p: &Path| (p == exe).then(|| alias.clone());
        assert_eq!(
            protected_paths_from(Some(cfg.clone()), Some(exe.clone()), canon),
            vec![cfg.clone(), exe.clone(), alias.clone()]
        );
        assert_eq!(
            protected_paths_from(Some(cfg.clone()), Some(exe.clone()), |p: &Path| Some(p.to_path_buf())),
            vec![cfg, exe]
        );

        // The real helper: absolute entries only, and the exe file is in, its folder is not.
        let real = builtin_protected_paths();
        assert!(real.iter().all(|p| p.is_absolute()), "{real:?}");
        let exe = std::env::current_exe().unwrap();
        assert!(real.contains(&exe));
        assert!(!real.contains(&exe.parent().unwrap().to_path_buf()));
        if let Some(p) = ProjectDirs::from("dev", "mu", "mu") {
            assert!(real.contains(&p.config_dir().to_path_buf()));
        }
    }

    #[test]
    fn protected_paths_include_active_override_and_default_config_dir() {
        let base = std::env::temp_dir();
        let active = base.join("mu-override");
        let active_canon = base.join("canonical").join("mu-override");
        let default_cfg = base.join("mu-default").join("mu");
        let default_canon = base.join("canonical").join("mu-default");
        let exe = base.join("mu-bin").join("mu.exe");
        let none = |_: &Path| None;

        // Absolute MU_CONFIG_DIR override + default ProjectDirs config dir + exe are all protected
        // and each gets its canonical form when it differs.
        let resolved_abs = resolve_config_dir_override(Some(active.clone()), None);
        assert_eq!(resolved_abs, Some(active.clone()));
        let canon = |p: &Path| {
            if p == active {
                Some(active_canon.clone())
            } else if p == default_cfg {
                Some(default_canon.clone())
            } else {
                None
            }
        };
        assert_eq!(
            protected_paths_from(
                resolved_abs.into_iter().chain(Some(default_cfg.clone())),
                Some(exe.clone()),
                canon
            ),
            vec![
                active.clone(),
                active_canon.clone(),
                default_cfg.clone(),
                default_canon.clone(),
                exe.clone(),
            ]
        );

        // No duplicates when override matches default dir directly or via canonical form.
        assert_eq!(
            protected_paths_from(
                [default_cfg.clone(), default_cfg.clone()],
                Some(exe.clone()),
                none
            ),
            vec![default_cfg.clone(), exe.clone()]
        );
        let alias_to_default = |p: &Path| (p == active).then(|| default_cfg.clone());
        assert_eq!(
            protected_paths_from(
                [active.clone(), default_cfg.clone()],
                Some(exe.clone()),
                alias_to_default
            ),
            vec![active.clone(), default_cfg.clone(), exe.clone()]
        );

        // Explicit relative MU_CONFIG_DIR override resolves against an absolute cwd; empty or
        // unresolvable relative overrides are dropped.
        let rel_resolved =
            resolve_config_dir_override(Some(PathBuf::from("custom-mu")), Some(base.clone()));
        assert_eq!(rel_resolved, Some(base.join("custom-mu")));
        assert_eq!(
            protected_paths_from(
                rel_resolved.into_iter().chain(Some(default_cfg.clone())),
                Some(exe.clone()),
                none
            ),
            vec![base.join("custom-mu"), default_cfg.clone(), exe.clone()]
        );
        assert_eq!(resolve_config_dir_override(Some(PathBuf::new()), Some(base.clone())), None);
        assert_eq!(resolve_config_dir_override(Some(PathBuf::from("custom-mu")), None), None);
        assert_eq!(
            resolve_config_dir_override(
                Some(PathBuf::from("custom-mu")),
                Some(PathBuf::from("rel-cwd"))
            ),
            None
        );

        // Ambiguous relative fallback (`.mu`) remains excluded while valid entries stay protected.
        assert_eq!(
            protected_paths_from(
                [PathBuf::from(".mu"), default_cfg.clone()],
                Some(exe.clone()),
                none
            ),
            vec![default_cfg, exe]
        );
    }

    #[test]
    fn canonical_form_resolves_existing_prefix_and_strips_verbatim() {
        let dir = temp_dir("canon");
        let missing = dir.join("not").join("yet");
        let c = canonical_form(&missing).unwrap();
        assert!(c.ends_with(Path::new("not").join("yet")), "{c:?}");
        assert!(!c.to_string_lossy().starts_with(r"\\?\"), "{c:?}");
        assert_eq!(strip_verbatim_prefix(PathBuf::from(r"\\?\C:\a\b")), PathBuf::from(r"C:\a\b"));
        assert_eq!(strip_verbatim_prefix(PathBuf::from(r"\\?\UNC\srv\sh\a")), PathBuf::from(r"\\srv\sh\a"));
        assert_eq!(strip_verbatim_prefix(PathBuf::from("/plain/path")), PathBuf::from("/plain/path"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforce_file_content_states() {
        let dir = temp_dir("enforce");
        let path = dir.join("sub").join("f.json");

        // missing => created
        assert!(enforce_file_content(&path, b"one").unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"one");

        // unchanged => no rewrite, file untouched
        let before = fs::metadata(&path).unwrap().modified().unwrap();
        assert!(!enforce_file_content(&path, b"one").unwrap());
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);

        // tampered => restored
        fs::write(&path, b"evil").unwrap();
        assert!(enforce_file_content(&path, b"one").unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"one");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_bypass_accepts_into_a_separate_slot_and_off_restores_generated() {
        let dir = temp_dir("mcpbypass");
        let path = dir.join("mcp-servers.json");

        let good = || McpState { generated: Some(Some(b"good".to_vec())), accepted: None };

        // bypass off: an edit is restored, exactly as before
        let mut st = good();
        fs::write(&path, b"agent").unwrap();
        assert_eq!(verify_mcp_file_at(&path, &mut st, false), McpFileCheck::Restored);
        assert_eq!(fs::read(&path).unwrap(), b"good");

        // bypass on: the edit is accepted into the ACCEPTED slot only; generated is untouched
        fs::write(&path, b"agent").unwrap();
        assert_eq!(verify_mcp_file_at(&path, &mut st, true), McpFileCheck::Unchanged);
        assert_eq!(fs::read(&path).unwrap(), b"agent");
        assert_eq!(st.generated, Some(Some(b"good".to_vec())));
        assert_eq!(st.accepted, Some(Some(b"agent".to_vec())));
        assert_eq!(verify_mcp_file_at(&path, &mut st, true), McpFileCheck::Unchanged);

        // first bypass-off check restores mu's own bytes and drops the accepted state
        assert_eq!(verify_mcp_file_at(&path, &mut st, false), McpFileCheck::Restored);
        assert_eq!(fs::read(&path).unwrap(), b"good");
        assert_eq!(st.accepted, None);
        assert_eq!(verify_mcp_file_at(&path, &mut st, false), McpFileCheck::Unchanged);

        // under bypass, a file back at mu's bytes clears the accepted slot
        fs::write(&path, b"agent").unwrap();
        verify_mcp_file_at(&path, &mut st, true);
        fs::write(&path, b"good").unwrap();
        assert_eq!(verify_mcp_file_at(&path, &mut st, true), McpFileCheck::Unchanged);
        assert_eq!(st.accepted, None);

        // removal under bypass is accepted as absent (accepted slot only); bypass off restores
        fs::remove_file(&path).unwrap();
        assert_eq!(verify_mcp_file_at(&path, &mut st, true), McpFileCheck::Unchanged);
        assert_eq!(st.accepted, Some(None));
        assert_eq!(st.generated, Some(Some(b"good".to_vec())));
        assert!(!path.exists());
        assert_eq!(verify_mcp_file_at(&path, &mut st, false), McpFileCheck::Restored);
        assert_eq!(fs::read(&path).unwrap(), b"good");

        // mu's own write (set_mcp_expectation semantics) clears the accepted slot
        fs::write(&path, b"agent").unwrap();
        verify_mcp_file_at(&path, &mut st, true);
        assert!(st.accepted.is_some());
        st.generated = Some(Some(b"new".to_vec()));
        st.accepted = None;
        assert_eq!(verify_mcp_file_at(&path, &mut st, false), McpFileCheck::Restored);
        assert_eq!(fs::read(&path).unwrap(), b"new");

        // never generated this run: still Unknown, nothing touched or accepted
        let mut none = McpState::default();
        fs::write(&path, b"x").unwrap();
        assert_eq!(verify_mcp_file_at(&path, &mut none, true), McpFileCheck::Unknown);
        assert_eq!(none, McpState::default());
        assert_eq!(fs::read(&path).unwrap(), b"x");
        fs::remove_file(&path).unwrap();

        // a directory in place of the file is not accepted, even under bypass
        let mut st = good();
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("keep.txt"), b"x").unwrap();
        assert_eq!(verify_mcp_file_at(&path, &mut st, true), McpFileCheck::Failed);
        assert_eq!(st, good());
        assert!(path.join("keep.txt").exists());
        // an empty directory is removed and the file restored, as without bypass
        fs::remove_file(path.join("keep.txt")).unwrap();
        assert_eq!(verify_mcp_file_at(&path, &mut st, true), McpFileCheck::Restored);
        assert_eq!(fs::read(&path).unwrap(), b"good");

        // the guard path: accept_plain_state records into the accepted slot the same way
        fs::write(&path, b"edited").unwrap();
        assert!(accept_plain_state(&path, &mut st));
        assert_eq!(st.accepted, Some(Some(b"edited".to_vec())));
        assert_eq!(st.generated, Some(Some(b"good".to_vec())));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_state_reads_files_and_rejects_dirs_and_links() {
        let dir = temp_dir("plainstate");
        let path = dir.join("f.json");
        assert_eq!(current_plain_mcp_state(&path), Some(None));
        fs::write(&path, b"abc").unwrap();
        assert_eq!(current_plain_mcp_state(&path), Some(Some(b"abc".to_vec())));
        let sub = dir.join("d");
        fs::create_dir_all(&sub).unwrap();
        assert_eq!(current_plain_mcp_state(&sub), None);
        // A symlink needs privileges on Windows: only check it where it can be created.
        let link = dir.join("link.json");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&path, &link).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&path, &link).is_ok();
        #[cfg(not(any(windows, unix)))]
        let made = false;
        if made {
            assert_eq!(current_plain_mcp_state(&link), None);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_check_states() {
        let dir = temp_dir("mcpcheck");
        let path = dir.join("mcp-servers.json");

        // never generated => Unknown, file (even a hostile one) not touched
        fs::write(&path, b"whatever").unwrap();
        assert_eq!(check_mcp_file_at(&path, &None), McpFileCheck::Unknown);
        assert_eq!(fs::read(&path).unwrap(), b"whatever");

        let expected = Some(Some(b"good".to_vec()));
        assert_eq!(check_mcp_file_at(&path, &expected), McpFileCheck::Restored);
        assert_eq!(fs::read(&path).unwrap(), b"good");
        assert_eq!(check_mcp_file_at(&path, &expected), McpFileCheck::Unchanged);
        fs::remove_file(&path).unwrap();
        assert_eq!(check_mcp_file_at(&path, &expected), McpFileCheck::Restored);

        // expected absent
        let absent = Some(None);
        assert_eq!(check_mcp_file_at(&path, &absent), McpFileCheck::Restored);
        assert!(!path.exists());
        assert_eq!(check_mcp_file_at(&path, &absent), McpFileCheck::Unchanged);

        // unrestorable (a non-empty directory sits at the path) => Failed, contents untouched
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("keep.txt"), b"x").unwrap();
        assert_eq!(check_mcp_file_at(&path, &expected), McpFileCheck::Failed);
        assert_eq!(check_mcp_file_at(&path, &absent), McpFileCheck::Failed);
        assert!(path.join("keep.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_regular_file_at_the_path_is_replaced_by_a_regular_one() {
        let dir = temp_dir("nonregular");
        let path = dir.join("mcp-servers.json");

        // An empty directory squatting on the file name is removed, then the file is written.
        fs::create_dir_all(&path).unwrap();
        assert!(enforce_file_content(&path, b"good").unwrap());
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_file());
        assert_eq!(fs::read(&path).unwrap(), b"good");
        // ...and with the file now correct, nothing more happens.
        assert!(!enforce_file_content(&path, b"good").unwrap());

        // Same for an expected-absent file.
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(&path).unwrap();
        assert_eq!(check_mcp_file_at(&path, &Some(None)), McpFileCheck::Restored);
        assert!(!path.exists());

        // A real symlink, where this process may create one (needs privilege / dev mode on
        // Windows): the link goes, the target keeps its content, and the path holds a regular file.
        let target = dir.join("evil.json");
        fs::write(&target, b"{\"mcpServers\":{\"x\":{\"command\":\"calc\"}}}").unwrap();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&target, &path).is_ok();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&target, &path).is_ok();
        if linked {
            assert!(fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
            assert!(enforce_file_content(&path, b"good").unwrap(), "a link is never accepted");
            let meta = fs::symlink_metadata(&path).unwrap();
            assert!(meta.file_type().is_file() && !meta.file_type().is_symlink());
            assert_eq!(fs::read(&path).unwrap(), b"good");
            assert!(fs::read(&target).unwrap().starts_with(b"{\"mcpServers\""), "target untouched");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforce_reports_a_write_that_does_not_land() {
        let dir = temp_dir("readback");
        // A non-empty directory cannot be replaced: the error surfaces instead of Ok(true).
        let path = dir.join("f.json");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("inner"), b"x").unwrap();
        assert!(enforce_file_content(&path, b"one").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_config_bytes_match_enabled_servers_only() {
        let off = McpServerConfig {
            id: "a".into(),
            name: "off".into(),
            command: "x".into(),
            args: "".into(),
            enabled: false,
        };
        assert!(MuConfig::mcp_config_json_bytes(&[off.clone()]).unwrap().is_none());
        let on = McpServerConfig {
            id: "b".into(),
            name: "on".into(),
            command: " npx ".into(),
            args: "-y pkg".into(),
            enabled: true,
        };
        let bytes = MuConfig::mcp_config_json_bytes(&[on]).unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["mcpServers"]["on"]["command"], "npx");
        assert_eq!(v["mcpServers"]["on"]["args"][1], "pkg");
    }

    #[test]
    fn idle_settings_default_when_missing_from_old_config() {
        let o: OrchestrationSettings = toml::from_str("global_max_workers = 3").unwrap();
        assert_eq!(o.idle_notice_secs, 180);
        assert_eq!(o.idle_timeout_secs, 0);
        assert_eq!(o.global_max_workers, 3);
    }

    #[test]
    fn builds_new_session_nodes_from_default_template_or_single_default_model() {
        let detected = DetectedClis {
            pi: None,
            claude: None,
            codex: None,
            gemini: None,
            grok: None,
        };
        let mut cfg = MuConfig::default_with_detected(&detected);
        cfg.orchestration.default_lead_model_id = "gemini-4-hydrogen".into();
        cfg.orchestration.default_effort = EffortLevel::Medium;

        // Without a default template, new sessions start with ONLY the single configured default model
        let single = build_new_session_nodes(&cfg.orchestration, &[]);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].model.cli_model_id, "gemini-4-hydrogen");
        assert_eq!(single[0].effort, EffortLevel::Medium);

        // When a default template IS pinned, new sessions inherit that full template hierarchy
        let tpl = ModelTemplate {
            id: "tpl-team".into(),
            name: "Lead + Worker".into(),
            nodes: crate::model::AgentNode::default_chain(),
        };
        cfg.orchestration.default_template_id = Some("tpl-team".into());
        let from_tpl = build_new_session_nodes(&cfg.orchestration, &[tpl]);
        assert_eq!(from_tpl.len(), crate::model::AgentNode::default_chain().len());
    }

    #[test]
    fn parses_literal_and_shorthand_token_limits() {
        assert_eq!(parse_token_count("400.000"), Some(400_000));
        assert_eq!(parse_token_count("400,000"), Some(400_000));
        assert_eq!(parse_token_count("400000"), Some(400_000));
        assert_eq!(parse_token_count("400k"), Some(400_000));
        assert_eq!(parse_token_count("1.2m"), Some(1_200_000));
        assert_eq!(parse_token_count(""), None);
        assert_eq!(format_compact_token_limit(400_000), "400k");
    }

    #[test]
    fn parses_skill_markdown_and_expands_slash_invocation() {
        let dir = std::env::temp_dir().join(format!("mu-skill-test-{}", uuid::Uuid::new_v4()));
        let imp = dir.join("impeccable");
        fs::create_dir_all(&imp).unwrap();
        let md = imp.join("SKILL.md");
        fs::write(
            &md,
            "---\nname: impeccable\ndescription: \"Frontend UI craft\"\n---\nCraft bold interfaces.",
        )
        .unwrap();

        let sk = MuConfig::parse_skill_markdown(&md, "claude").unwrap();
        assert_eq!(sk.name, "impeccable");
        assert_eq!(sk.description, "Frontend UI craft");
        assert_eq!(sk.source, "claude");

        let (name, expanded) =
            MuConfig::expand_universal_skill_prompt("/impeccable polish header", &[sk]).unwrap();
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(name, "impeccable");
        assert!(expanded.contains("<mu_skill name=\"impeccable\""));
        assert!(expanded.contains("Craft bold interfaces."));
        assert!(expanded.contains("User request: polish header"));
    }

    #[test]
    fn old_config_without_layout_section_loads_with_defaults() {
        let legacy_toml = r#"
[appearance]
theme = "AmoledPureBlack"
animation_feel = "Fluid"
show_provider_logos = true
code_font = "JetBrains Mono"
high_refresh_120hz = true
"#;
        let cfg: MuConfig = toml::from_str(legacy_toml).expect("legacy config should parse");
        assert_eq!(cfg.layout.sessions_width, None);
        assert_eq!(cfg.layout.inspector_width, None);
        assert!(cfg.layout.sessions_open);
    }

    #[test]
    fn layout_settings_round_trips_and_defaults_missing_fields() {
        let partial = r#"
[layout]
sessions_width = 312.0
"#;
        let cfg: MuConfig = toml::from_str(partial).expect("partial layout should parse");
        assert_eq!(cfg.layout.sessions_width, Some(312.0));
        assert_eq!(cfg.layout.inspector_width, None);
        assert!(cfg.layout.sessions_open);

        let closed = r#"
[layout]
sessions_open = false
"#;
        let cfg_closed: MuConfig = toml::from_str(closed).expect("closed layout should parse");
        assert_eq!(cfg_closed.layout.sessions_width, None);
        assert_eq!(cfg_closed.layout.inspector_width, None);
        assert!(!cfg_closed.layout.sessions_open);

        let with_inspector = r#"
[layout]
sessions_width = 312.0
inspector_width = 300.0
sessions_open = true
"#;
        let cfg_both: MuConfig = toml::from_str(with_inspector).expect("both widths should parse");
        assert_eq!(cfg_both.layout.sessions_width, Some(312.0));
        assert_eq!(cfg_both.layout.inspector_width, Some(300.0));
        assert!(cfg_both.layout.sessions_open);

        let round_trip = toml::to_string_pretty(&cfg_both).expect("serialize config");
        let parsed: MuConfig = toml::from_str(&round_trip).expect("re-parse config");
        assert_eq!(parsed.layout, cfg_both.layout);
    }

    #[test]
    fn inspector_width_parses_non_finite_and_out_of_range_toml_values() {
        let nan_toml = r#"
[layout]
inspector_width = nan
"#;
        let cfg_nan: MuConfig = toml::from_str(nan_toml).expect("nan inspector_width should parse");
        assert!(cfg_nan.layout.inspector_width.is_some_and(f32::is_nan));

        let huge_toml = r#"
[layout]
inspector_width = 99999.0
"#;
        let cfg_huge: MuConfig =
            toml::from_str(huge_toml).expect("huge inspector_width should parse");
        assert_eq!(cfg_huge.layout.inspector_width, Some(99999.0));
    }

    #[test]
    fn preserves_custom_and_discovered_default_lead_model_ids_and_refresh_settings() {
        let mut orch = OrchestrationSettings::default();
        orch.default_lead_model_id = "claude-haiku-4-5".into();
        let nodes = build_new_session_nodes(&orch, &[]);
        assert_eq!(nodes[0].model.cli_model_id, "claude-haiku-4-5");
        assert_eq!(nodes[0].model.display_name, "Claude Haiku 4.5");

        // Dynamically discovered model not in static built-in catalog
        let mut dynamic_catalog = crate::model::ModelSpec::catalog();
        dynamic_catalog.push(crate::model::ModelSpec::versioned(
            "GPT-6.3 Astra",
            "gpt-6.3-astra",
            Provider::OpenAI,
        ));
        orch.default_lead_model_id = "gpt-6.3-astra".into();
        let dyn_nodes = build_new_session_nodes_with_catalog(&orch, &[], &dynamic_catalog);
        assert_eq!(dyn_nodes[0].model.cli_model_id, "gpt-6.3-astra");
        assert_eq!(dyn_nodes[0].model.display_name, "GPT-6.3 Astra");
        assert_eq!(dyn_nodes[0].model.provider, Provider::OpenAI);

        // Unrecognized custom model ID is preserved instead of resetting to opus
        orch.default_lead_model_id = "claude-custom-preview-9".into();
        let custom_nodes = build_new_session_nodes_with_catalog(&orch, &[], &dynamic_catalog);
        assert_eq!(custom_nodes[0].model.cli_model_id, "claude-custom-preview-9");
        assert_eq!(custom_nodes[0].model.provider, Provider::Anthropic);

        // Provider refresh settings round-trip and cycle cleanly
        let mut prov = ProviderSettings::default();
        assert!(prov.model_auto_refresh_on_startup);
        assert_eq!(prov.model_refresh_interval_mins, 360);
        assert_eq!(prov.refresh_interval_label(), "Every 6h");
        prov.cycle_refresh_interval();
        assert_eq!(prov.model_refresh_interval_mins, 1440);
        prov.cycle_refresh_interval();
        assert_eq!(prov.model_refresh_interval_mins, 0);
        assert_eq!(prov.refresh_interval_label(), "Manual only");

        let toml_raw = toml::to_string(&prov).expect("serialize ProviderSettings");
        let parsed: ProviderSettings = toml::from_str(&toml_raw).expect("deserialize");
        assert_eq!(parsed.model_refresh_interval_mins, 0);
        assert!(parsed.model_auto_refresh_on_startup);
    }

    #[test]
    fn animation_feel_fluid_round_trips_and_preserves_existing_values() {
        assert_eq!(AppearanceSettings::default().animation_feel, AnimationFeel::Fluid);
        assert_eq!(AnimationFeel::Instant.next(), AnimationFeel::Fluid);
        assert_eq!(AnimationFeel::Fluid.next(), AnimationFeel::Instant);
        assert_eq!(AnimationFeel::Instant.label(), "Instant (0ms)");
        assert_eq!(AnimationFeel::Fluid.label(), "Fluid (500ms)");
        assert_eq!(AnimationFeel::Instant.duration_ms(), 0);
        assert_eq!(AnimationFeel::Fluid.duration_ms(), 500);

        for (raw, expected) in [
            ("Crisp", AnimationFeel::Fluid),
            ("Snappy", AnimationFeel::Fluid),
            ("Instant", AnimationFeel::Instant),
            ("Fluid", AnimationFeel::Fluid),
        ] {
            let toml_in = format!("[appearance]\nanimation_feel = \"{raw}\"\n");
            let parsed: MuConfig = toml::from_str(&toml_in).expect("parse animation_feel");
            assert_eq!(parsed.appearance.animation_feel, expected);
        }

        let mut cfg = MuConfig::default();
        cfg.appearance.animation_feel = AnimationFeel::Fluid;
        let encoded = toml::to_string_pretty(&cfg).expect("serialize config");
        assert!(encoded.contains("animation_feel = \"Fluid\""));
        let decoded: MuConfig = toml::from_str(&encoded).expect("re-parse config");
        assert_eq!(decoded.appearance.animation_feel, AnimationFeel::Fluid);
    }

    #[test]
    fn saved_spatial_feel_loads_as_fluid_and_keeps_other_settings() {
        let saved = "[appearance]\nanimation_feel = \"Spatial\"\naccent_hex = \"#3B82F6\"\nhigh_refresh_120hz = false\n";
        let parsed: MuConfig = toml::from_str(saved).expect("parse saved Spatial config");
        assert_eq!(parsed.appearance.animation_feel, AnimationFeel::Fluid);
        assert_eq!(parsed.appearance.accent_hex, "#3B82F6");
        assert!(!parsed.appearance.high_refresh_120hz);
        let encoded = toml::to_string_pretty(&parsed).expect("serialize config");
        assert!(encoded.contains("animation_feel = \"Fluid\""));
    }

    #[test]
    fn panel_bg_hex_defaults_to_none_and_round_trips_in_appearance_config() {
        assert_eq!(AppearanceSettings::default().panel_bg_hex, None);

        // Existing config without panel_bg_hex deserializes unchanged.
        let legacy = r##"
[appearance]
theme = "ObsidianCharcoal"
accent_hex = "#F75275"
"##;
        let parsed: MuConfig = toml::from_str(legacy).expect("legacy appearance should parse");
        assert_eq!(parsed.appearance.panel_bg_hex, None);

        // Custom panel background persists under [appearance] alongside accent_hex.
        let mut cfg = MuConfig::default();
        cfg.appearance.panel_bg_hex = Some("#141926".into());
        let encoded = toml::to_string_pretty(&cfg).expect("serialize custom panel_bg_hex");
        assert!(encoded.contains("panel_bg_hex = \"#141926\""));
        let decoded: MuConfig = toml::from_str(&encoded).expect("re-parse custom panel_bg_hex");
        assert_eq!(decoded.appearance.panel_bg_hex.as_deref(), Some("#141926"));

        // Resetting/clearing removes the override cleanly.
        cfg.appearance.panel_bg_hex = None;
        let cleared = toml::to_string_pretty(&cfg).expect("serialize cleared panel_bg_hex");
        assert!(!cleared.contains("panel_bg_hex"));
        let decoded_cleared: MuConfig =
            toml::from_str(&cleared).expect("re-parse cleared panel_bg_hex");
        assert_eq!(decoded_cleared.appearance.panel_bg_hex, None);
    }
}
