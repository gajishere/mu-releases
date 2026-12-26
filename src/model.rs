use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    Anthropic,
    OpenAI,
    Google,
    XAi,
}

impl Provider {
    pub fn all() -> [Provider; 4] {
        [Provider::Anthropic, Provider::OpenAI, Provider::Google, Provider::XAi]
    }

    pub fn label(&self) -> &'static str {
        match self {
            Provider::Anthropic => "Anthropic",
            Provider::OpenAI => "OpenAI",
            Provider::Google => "Google",
            Provider::XAi => "xAI",
        }
    }

    pub fn cli_label(&self) -> &'static str {
        match self {
            Provider::Anthropic => "claude",
            Provider::OpenAI => "codex",
            Provider::Google => "gemini",
            Provider::XAi => "grok",
        }
    }

    /// Infer provider from a model ID or display name when recognizable.
    pub fn infer_from_model_id(raw: &str) -> Option<Self> {
        let low = raw.trim().to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        // "openrouter/x-ai/grok-…" is Pi's, not the Grok program's.
        if low.starts_with("grok") {
            return Some(Provider::XAi);
        }
        if low.contains("claude")
            || low.contains("opus")
            || low.contains("sonnet")
            || low.contains("haiku")
            || low.contains("fable")
        {
            return Some(Provider::Anthropic);
        }
        if low.contains("gemini")
            || low.contains("neon")
            || low.contains("carbon")
            || low.contains("hydrogen")
            || low.contains("helium")
        {
            return Some(Provider::Google);
        }
        if low.contains("gpt")
            || low.contains("codex")
            || low.contains("astra")
            || low.contains("sol")
            || low.contains("terra")
            || low.contains("luna")
            || low.starts_with("o1")
            || low.starts_with("o3")
            || low.starts_with("o4")
        {
            return Some(Provider::OpenAI);
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    pub display_name: String,
    pub cli_model_id: String,
    #[serde(default)]
    pub pi_model_id: String,
    pub provider: Provider,
}

impl ModelSpec {
    // "opus", "fable", "sonnet" and "haiku" are Claude Code's names for its newest of each family.
    // When it moves one to a new version, the name and Pi id here must follow.
    pub fn opus() -> Self {
        Self {
            display_name: "Claude Opus 5.6".into(),
            cli_model_id: "opus".into(),
            pi_model_id: "claude-opus-5-6".into(),
            provider: Provider::Anthropic,
        }
    }

    pub fn fable_5_2() -> Self {
        Self {
            display_name: "Claude Fable 5.2".into(),
            cli_model_id: "fable".into(),
            pi_model_id: "claude-fable-5-2".into(),
            provider: Provider::Anthropic,
        }
    }

    pub fn sonnet() -> Self {
        Self {
            display_name: "Claude Sonnet 5.6".into(),
            cli_model_id: "sonnet".into(),
            pi_model_id: "claude-sonnet-5-6".into(),
            provider: Provider::Anthropic,
        }
    }

    pub fn haiku_5_5() -> Self {
        Self {
            display_name: "Claude Haiku 5.5".into(),
            cli_model_id: "haiku".into(),
            pi_model_id: "claude-haiku-5-5".into(),
            provider: Provider::Anthropic,
        }
    }

    pub fn opus_5_5() -> Self {
        Self::versioned("Claude Opus 5.5", "claude-opus-5-5", Provider::Anthropic)
    }

    pub fn sonnet_5_5() -> Self {
        Self::versioned("Claude Sonnet 5.5", "claude-sonnet-5-5", Provider::Anthropic)
    }

    pub fn opus_5() -> Self {
        Self::versioned("Claude Opus 5", "claude-opus-5", Provider::Anthropic)
    }

    pub fn sonnet_5() -> Self {
        Self::versioned("Claude Sonnet 5", "claude-sonnet-5", Provider::Anthropic)
    }

    pub fn fable_5_1() -> Self {
        Self::versioned("Claude Fable 5.1", "claude-fable-5-1", Provider::Anthropic)
    }

    pub fn fable_5() -> Self {
        Self::versioned("Claude Fable 5", "claude-fable-5", Provider::Anthropic)
    }

    pub fn opus_4_8() -> Self {
        Self::versioned("Claude Opus 4.8", "claude-opus-4-8", Provider::Anthropic)
    }

    pub fn opus_4_7() -> Self {
        Self::versioned("Claude Opus 4.7", "claude-opus-4-7", Provider::Anthropic)
    }

    pub fn opus_4_6() -> Self {
        Self::versioned("Claude Opus 4.6", "claude-opus-4-6", Provider::Anthropic)
    }

    pub fn sonnet_4_6() -> Self {
        Self::versioned("Claude Sonnet 4.6", "claude-sonnet-4-6", Provider::Anthropic)
    }

    pub fn opus_4_5() -> Self {
        Self::versioned("Claude Opus 4.5", "claude-opus-4-5", Provider::Anthropic)
    }

    pub fn haiku_4_5() -> Self {
        Self::versioned("Claude Haiku 4.5", "claude-haiku-4-5", Provider::Anthropic)
    }

    pub fn neon() -> Self {
        Self::versioned("Gemini 4 Neon", "gemini-4-neon", Provider::Google)
    }

    pub fn carbon() -> Self {
        Self::versioned("Gemini 4 Carbon", "gemini-4-carbon", Provider::Google)
    }

    pub fn hydrogen() -> Self {
        Self::versioned("Gemini 4 Hydrogen", "gemini-4-hydrogen", Provider::Google)
    }

    pub fn gemini_3_5_flash_lite() -> Self {
        Self::versioned(
            "Gemini 3.5 Flash-Lite",
            "gemini-3.5-flash-lite",
            Provider::Google,
        )
    }

    pub fn gemini_2_0_flash() -> Self {
        Self::versioned("Gemini 2.0 Flash", "gemini-2.0-flash", Provider::Google)
    }

    pub fn gemini_2_0_flash_lite() -> Self {
        Self::versioned(
            "Gemini 2.0 Flash-Lite",
            "gemini-2.0-flash-lite",
            Provider::Google,
        )
    }

    pub fn gpt_6_2_sol() -> Self {
        Self::versioned("GPT-6.2 Sol", "gpt-6.2-sol", Provider::OpenAI)
    }

    pub fn gpt_6_3_astra() -> Self {
        Self {
            display_name: "GPT-6.3 Astra".into(),
            cli_model_id: "gpt-6.3-astra".into(),
            pi_model_id: "gpt-6.3-astra".into(),
            provider: Provider::OpenAI,
        }
    }

    pub fn gpt_6_2_astra() -> Self {
        Self::versioned("GPT-6.2 Astra", "gpt-6.2-astra", Provider::OpenAI)
    }

    pub fn gpt_6_1_sol() -> Self {
        Self::versioned("GPT-6.1 Sol", "gpt-6.1-sol", Provider::OpenAI)
    }

    pub fn gpt_6_1_terra() -> Self {
        Self::versioned("GPT-6.1 Terra", "gpt-6.1-terra", Provider::OpenAI)
    }

    pub fn gpt_6_sol() -> Self {
        Self::versioned("GPT-6 Sol", "gpt-6-sol", Provider::OpenAI)
    }

    pub fn gpt_6_astra() -> Self {
        Self::versioned("GPT-6 Astra", "gpt-6-astra", Provider::OpenAI)
    }

    pub fn gpt_6_luna() -> Self {
        Self::versioned("GPT-6 Luna", "gpt-6-luna", Provider::OpenAI)
    }

    pub fn gpt_5_6_sol() -> Self {
        Self::versioned("GPT-5.6 Sol", "gpt-5.6-sol", Provider::OpenAI)
    }

    pub fn gpt_5_6_terra() -> Self {
        Self::versioned("GPT-5.6 Terra", "gpt-5.6-terra", Provider::OpenAI)
    }

    pub fn gpt_5_6_luna() -> Self {
        Self::versioned("GPT-5.6 Luna", "gpt-5.6-luna", Provider::OpenAI)
    }

    pub fn versioned(display_name: &str, id: &str, provider: Provider) -> Self {
        Self {
            display_name: display_name.into(),
            cli_model_id: id.into(),
            pi_model_id: id.into(),
            provider,
        }
    }

    pub fn custom(model_id: String, provider: Provider) -> Self {
        let trimmed = model_id.trim().to_string();
        Self {
            display_name: trimmed.clone(),
            cli_model_id: trimmed.clone(),
            pi_model_id: trimmed,
            provider,
        }
    }

    /// Infers the provider for a model ID string, falling back to `fallback` when ambiguous.
    pub fn infer_provider(model_id: &str, fallback: Provider) -> Provider {
        let low = model_id.trim().to_ascii_lowercase();
        if low.starts_with("claude")
            || matches!(low.as_str(), "opus" | "sonnet" | "haiku" | "fable")
            || low.contains("opus")
            || low.contains("sonnet")
            || low.contains("haiku")
            || low.contains("fable")
        {
            Provider::Anthropic
        } else if low.starts_with("gemini")
            || low.contains("neon")
            || low.contains("carbon")
            || low.contains("hydrogen")
            || low.contains("helium")
        {
            Provider::Google
        } else if low.starts_with("gpt")
            || low.starts_with("o1")
            || low.starts_with("o3")
            || low.starts_with("o4")
            || low.contains("codex")
        {
            Provider::OpenAI
        } else if low.starts_with("grok") {
            Provider::XAi
        } else {
            fallback
        }
    }

    /// Turns a raw model ID (e.g. `claude-haiku-4-5`, `gpt-6.3-astra`, `gemini-2.0-flash`)
    /// into a clean human-friendly display name.
    pub fn friendly_name_from_id(id: &str) -> String {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let low = trimmed.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("claude-") {
            let parts: Vec<&str> = rest.split('-').collect();
            if parts.len() >= 2 {
                let family = match parts[0] {
                    "opus" => "Opus",
                    "sonnet" => "Sonnet",
                    "haiku" => "Haiku",
                    "fable" => "Fable",
                    other => other,
                };
                if parts.len() >= 3
                    && parts[1].chars().all(|c| c.is_ascii_digit())
                    && parts[2].chars().all(|c| c.is_ascii_digit())
                    && parts[2].len() <= 2
                {
                    let mut out = format!("Claude {family} {}.{}", parts[1], parts[2]);
                    if parts.len() > 3 {
                        out.push(' ');
                        out.push_str(&parts[3..].join("-"));
                    }
                    return out;
                }
                if parts[1].chars().all(|c| c.is_ascii_digit()) {
                    let mut out = format!("Claude {family} {}", parts[1]);
                    if parts.len() > 2 {
                        out.push(' ');
                        out.push_str(&parts[2..].join("-"));
                    }
                    return out;
                }
            }
        }
        if let Some(rest) = low.strip_prefix("gpt-") {
            let mut parts = rest.split('-');
            if let Some(ver) = parts.next() {
                let tail: Vec<String> = parts
                    .map(|p| {
                        let mut ch = p.chars();
                        match ch.next() {
                            Some(first) => format!("{}{}", first.to_ascii_uppercase(), ch.as_str()),
                            None => String::new(),
                        }
                    })
                    .filter(|s| !s.is_empty())
                    .collect();
                if tail.is_empty() {
                    return format!("GPT-{ver}");
                }
                return format!("GPT-{ver} {}", tail.join(" "));
            }
        }
        if let Some(rest) = low.strip_prefix("grok-") {
            return format!("Grok {}", rest.replace('-', " "));
        }
        if let Some(rest) = low.strip_prefix("gemini-") {
            let parts: Vec<String> = rest
                .split('-')
                .map(|p| {
                    if p == "lite" {
                        "Lite".to_string()
                    } else if p.chars().all(|c| c.is_ascii_digit() || c == '.') {
                        p.to_string()
                    } else {
                        let mut ch = p.chars();
                        match ch.next() {
                            Some(first) => format!("{}{}", first.to_ascii_uppercase(), ch.as_str()),
                            None => String::new(),
                        }
                    }
                })
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                return format!("Gemini {}", parts.join(" "));
            }
        }
        trimmed.to_string()
    }

    pub fn effective_pi_model(&self) -> &str {
        if self.pi_model_id.is_empty() {
            &self.cli_model_id
        } else {
            &self.pi_model_id
        }
    }

    pub fn matches_id(&self, id: &str) -> bool {
        let needle = id.trim();
        !needle.is_empty()
            && (self.cli_model_id.eq_ignore_ascii_case(needle)
                || (!self.pi_model_id.is_empty()
                    && self.pi_model_id.eq_ignore_ascii_case(needle))
                || self.display_name.eq_ignore_ascii_case(needle))
    }

    /// Returns `true` for current-generation / featured models shown in the primary picker row.
    /// Older and secondary models remain 1-click selectable in the expanded "Older & All" list.
    pub fn is_featured(&self) -> bool {
        matches!(
            self.cli_model_id.as_str(),
            "opus"
                | "fable"
                | "sonnet"
                | "haiku"
                | "claude-opus-5-6"
                | "claude-fable-5-2"
                | "claude-sonnet-5-6"
                | "claude-haiku-5-5"
                | "gpt-6.3-astra"
                | "gpt-6.2-sol"
                | "gpt-6.2-astra"
                | "gemini-4-neon"
                | "gemini-4-carbon"
                | "gemini-4-hydrogen"
                | "grok-4.6"
        )
    }

    /// Returns `true` for older/legacy built-in models that stay tucked behind the
    /// `"All models (N)"` toggle until expanded. Any model newly discovered from an
    /// updated provider CLI is NOT an older built-in and therefore surfaces automatically
    /// in the primary model list.
    pub fn is_older_builtin(&self) -> bool {
        Self::catalog()
            .iter()
            .filter(|m| !m.is_featured())
            .any(|m| {
                m.provider == self.provider
                    && (m.matches_id(&self.cli_model_id)
                        || (!self.pi_model_id.is_empty() && m.matches_id(&self.pi_model_id)))
            })
    }

    /// Built-in curated catalog covering latest flagship models (including Claude Haiku)
    /// and older supported models across Anthropic, OpenAI, and Google so users can pick
    /// any of them without typing raw model IDs.
    pub fn catalog() -> Vec<ModelSpec> {
        vec![
            // Anthropic — latest generation
            Self::opus(),
            Self::fable_5_2(),
            Self::sonnet(),
            Self::haiku_5_5(),
            // Anthropic — older supported models
            Self::opus_5_5(),
            Self::sonnet_5_5(),
            Self::opus_5(),
            Self::sonnet_5(),
            Self::fable_5_1(),
            Self::fable_5(),
            Self::opus_4_8(),
            Self::opus_4_7(),
            Self::opus_4_6(),
            Self::sonnet_4_6(),
            Self::opus_4_5(),
            Self::haiku_4_5(),
            // OpenAI — latest generation
            Self::gpt_6_2_sol(),
            Self::gpt_6_3_astra(),
            Self::gpt_6_2_astra(),
            // OpenAI — older & sibling supported models
            Self::gpt_6_1_sol(),
            Self::gpt_6_1_terra(),
            Self::gpt_6_sol(),
            Self::gpt_6_astra(),
            Self::gpt_6_luna(),
            Self::gpt_5_6_sol(),
            Self::gpt_5_6_terra(),
            Self::gpt_5_6_luna(),
            // Google — latest generation
            Self::neon(),
            Self::carbon(),
            Self::hydrogen(),
            // Google — older supported models
            Self::gemini_3_5_flash_lite(),
            Self::gemini_2_0_flash(),
            Self::gemini_2_0_flash_lite(),
            // xAI
            Self::versioned("Grok 4.6", "grok-4.6", Provider::XAi),
            Self::versioned("Grok 4.5", "grok-4.5", Provider::XAi),
        ]
    }

    pub fn resolve_from_catalog(id: &str, catalog: &[ModelSpec]) -> Option<ModelSpec> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return None;
        }
        catalog.iter().find(|m| m.matches_id(trimmed)).cloned()
    }

    pub fn context_window_tokens(&self) -> u64 {
        let id = self.effective_pi_model().to_ascii_lowercase();
        match self.provider {
            Provider::Google => 1_000_000,
            Provider::XAi => 500_000,
            Provider::OpenAI => {
                if id.contains("6.2-sol") || id.contains("6.1-") {
                    500_000
                } else {
                    272_000
                }
            }
            Provider::Anthropic => {
                if id.contains("4-5") {
                    200_000
                } else {
                    1_000_000
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
}

impl TokenUsage {
    pub fn total(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }

    pub fn add(&mut self, other: TokenUsage) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
    }

    pub fn compact_label(&self) -> Option<String> {
        let tot = self.total();
        if tot == 0 {
            return None;
        }
        if tot >= 1_000 {
            Some(format!("{:.1}k tok", tot as f64 / 1000.0))
        } else {
            Some(format!("{} tok", tot))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffortLevel {
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl EffortLevel {
    pub fn all() -> [EffortLevel; 5] {
        [
            EffortLevel::Low,
            EffortLevel::Medium,
            EffortLevel::High,
            EffortLevel::XHigh,
            EffortLevel::Max,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            EffortLevel::Low => "Low",
            EffortLevel::Medium => "Med",
            EffortLevel::High => "High",
            EffortLevel::XHigh => "XHigh",
            EffortLevel::Max => "Max",
        }
    }

    pub fn cli_value(&self) -> &'static str {
        match self {
            EffortLevel::Low => "low",
            EffortLevel::Medium => "medium",
            EffortLevel::High => "high",
            EffortLevel::XHigh => "xhigh",
            EffortLevel::Max => "max",
        }
    }

    pub fn next(&self) -> EffortLevel {
        match self {
            EffortLevel::Low => EffortLevel::Medium,
            EffortLevel::Medium => EffortLevel::High,
            EffortLevel::High => EffortLevel::XHigh,
            EffortLevel::XHigh => EffortLevel::Max,
            EffortLevel::Max => EffortLevel::Low,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxMode {
    MainWorkspace,
    GitWorktree,
    ReadOnly,
}

impl SandboxMode {
    pub fn label(&self) -> &'static str {
        match self {
            SandboxMode::MainWorkspace => "main",
            SandboxMode::GitWorktree => "worktree",
            SandboxMode::ReadOnly => "read-only",
        }
    }

    pub fn next(&self) -> SandboxMode {
        match self {
            SandboxMode::MainWorkspace => SandboxMode::GitWorktree,
            SandboxMode::GitWorktree => SandboxMode::ReadOnly,
            SandboxMode::ReadOnly => SandboxMode::MainWorkspace,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandoffTrigger {
    Entry,
    OnDelegate,
    AutoOnDiff,
    Manual,
}

impl HandoffTrigger {
    pub fn label(&self) -> &'static str {
        match self {
            HandoffTrigger::Entry => "entry",
            HandoffTrigger::OnDelegate => "on delegate",
            HandoffTrigger::AutoOnDiff => "auto on diff",
            HandoffTrigger::Manual => "manual",
        }
    }

    pub fn next(&self) -> HandoffTrigger {
        match self {
            HandoffTrigger::Entry => HandoffTrigger::OnDelegate,
            HandoffTrigger::OnDelegate => HandoffTrigger::AutoOnDiff,
            HandoffTrigger::AutoOnDiff => HandoffTrigger::Manual,
            HandoffTrigger::Manual => HandoffTrigger::OnDelegate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentRoleKind {
    Lead,
    Worker,
    Reviewer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleCategory {
    Decide,
    Think,
    Look,
    Do,
    Check,
}

impl RoleCategory {
    pub fn label(&self) -> &'static str {
        match self {
            RoleCategory::Decide => "Decide",
            RoleCategory::Think => "Think",
            RoleCategory::Look => "Look",
            RoleCategory::Do => "Do",
            RoleCategory::Check => "Check",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RolePreset {
    pub id: &'static str,
    pub category: RoleCategory,
    pub role: &'static str,
    pub brief: &'static str,
    pub kind: AgentRoleKind,
    pub model: ModelSpec,
    pub effort: EffortLevel,
    pub sandbox: SandboxMode,
    pub min_workers: u8,
    pub max_workers: u8,
    pub trigger: HandoffTrigger,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentNode {
    pub id: String,
    #[serde(deserialize_with = "de_role_name")]
    pub role: String,
    pub kind: AgentRoleKind,
    pub model: ModelSpec,
    pub effort: EffortLevel,
    pub ultracode: bool,
    pub sandbox: SandboxMode,
    pub min_workers: u8,
    pub max_workers: u8,
    pub trigger: HandoffTrigger,
    /// Optional role specialization brief passed to the orchestrator and spawned subagents
    /// (e.g. "scout: fast 'where is X' lookup" or "verifier, live in the browser").
    #[serde(default, deserialize_with = "de_role_brief")]
    pub brief: String,
    /// Set by the run of a chat (never stored): the stage gets web search and the calculator only.
    #[serde(skip)]
    pub chat: bool,
}

/// What a session's turns may do. Stored as two bools on `Session` (`plan_mode` is also part of
/// the phone protocol).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionMode {
    #[default]
    Build,
    /// Read-only: the Lead alone proposes a plan.
    Plan,
    /// Read-only: the Lead sends several researchers out, then Mu saves the report.
    Research,
    /// One model without a project, files or commands. A kind of session, not a step of the toggle.
    Chat,
}

impl SessionMode {
    pub fn label(self) -> &'static str {
        match self {
            SessionMode::Build => "Build",
            SessionMode::Plan => "Plan",
            SessionMode::Research => "Research",
            SessionMode::Chat => "Chat",
        }
    }

    /// The mode the composer's toggle switches to next.
    pub fn next(self) -> Self {
        match self {
            SessionMode::Build => SessionMode::Plan,
            SessionMode::Plan => SessionMode::Research,
            SessionMode::Research => SessionMode::Build,
            SessionMode::Chat => SessionMode::Chat,
        }
    }
}

/// One researcher's job in a research plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchAngle {
    #[serde(default)]
    pub title: String,
    pub task: String,
    #[serde(default)]
    pub role: Option<String>,
}

impl ResearchAngle {
    pub fn is_blank(&self) -> bool {
        self.title.trim().is_empty() && self.task.trim().is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchPlan {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub angles: Vec<ResearchAngle>,
}

impl ResearchPlan {
    /// A row with only a name or only a task uses it for both; an empty row goes.
    pub fn tidy(&mut self) {
        self.angles.retain(|a| !a.is_blank());
        for a in &mut self.angles {
            if a.task.trim().is_empty() {
                a.task = a.title.trim().to_string();
            } else if a.title.trim().is_empty() {
                a.title = crate::research::short_title(&a.task);
            }
        }
    }
}

/// How much one research run may spend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchDepth {
    Quick,
    #[default]
    Standard,
    Deep,
}

impl ResearchDepth {
    pub const ALL: [Self; 3] = [Self::Quick, Self::Standard, Self::Deep];

    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "Quick",
            Self::Standard => "Standard",
            Self::Deep => "Deep",
        }
    }

    /// Fewest and most angles to split a question into.
    pub fn angles(self) -> (usize, usize) {
        match self {
            Self::Quick => (2, 3),
            Self::Standard => (3, 5),
            Self::Deep => (5, 8),
        }
    }

    /// Rounds of researchers, the first one included.
    pub fn rounds(self) -> usize {
        match self {
            Self::Quick => 1,
            Self::Standard => 2,
            Self::Deep => 4,
        }
    }

    /// Key claims a fresh agent compares with their sources.
    pub fn claims(self) -> usize {
        match self {
            Self::Quick => 0,
            Self::Standard => 6,
            Self::Deep => 12,
        }
    }
}

/// Where researchers may look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchScope {
    #[default]
    All,
    Web,
    Project,
}

impl ResearchScope {
    pub const ALL: [Self; 3] = [Self::All, Self::Web, Self::Project];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Web and project",
            Self::Web => "Web only",
            Self::Project => "Project only",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchOptions {
    #[serde(default)]
    pub depth: ResearchDepth,
    #[serde(default)]
    pub scope: ResearchScope,
    /// Web sources only from these domains; empty = any.
    #[serde(default)]
    pub sites: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Opens,
    Missing,
    /// It could not be told: no answer, or a site that turns automated visits away.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkCheck {
    pub url: String,
    pub state: LinkState,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimVerdict {
    Supported,
    Partly,
    Unsupported,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimCheck {
    pub claim: String,
    /// A web address, or `file:line` for code.
    #[serde(default)]
    pub source: String,
    pub verdict: ClaimVerdict,
    #[serde(default)]
    pub note: String,
}

/// How a report held up: Mu opened its links, a fresh agent read the pages behind its key claims.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCheck {
    #[serde(default)]
    pub links: Vec<LinkCheck>,
    #[serde(default)]
    pub claims: Vec<ClaimCheck>,
    /// Why the last attempt at the claims failed. Claims next to it are from the attempt before.
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub running: bool,
}

/// What one run of a Research session does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ResearchStep {
    /// The Lead decides by itself how to fan out (`/research!`).
    #[default]
    Free,
    /// A question about the finished report: the Lead alone, no researchers.
    Answer,
    /// The Lead only proposes a plan. Holds the plan it changes (empty for the first one).
    Plan(Vec<ResearchAngle>),
    /// The approved plan: Mu sends exactly these out, without asking the Lead again.
    Run(Vec<ResearchAngle>),
    /// Checks the sources of a finished report again; the Lead is not involved.
    Check { markdown: String, path: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchPhase {
    /// The Lead is writing the plan.
    #[default]
    Planning,
    /// The Lead answered without a plan (usually with a question).
    NeedsInput,
    /// The plan waits for the user.
    Ready,
    /// Start was pressed; the next run sends the plan out.
    Starting,
    /// `/research!`: the next run fans out without a plan.
    Direct,
    /// "Check sources" was pressed; the next run checks the finished report.
    Checking,
    Running,
    Done,
    Stopped,
    Failed,
}

/// One researcher Mu sent out, kept after its live row is gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResearcherRecord {
    pub id: String,
    pub title: String,
    pub task: String,
    pub model_name: String,
    pub status: WorkerRunStatus,
    pub duration_ms: u64,
    pub source_count: usize,
    /// What it reported back, saved here because the chat only holds the Lead's turns.
    #[serde(default)]
    pub findings: String,
    /// When it was first seen working, for the ticking time on its row.
    #[serde(skip)]
    pub since: Option<std::time::Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchReport {
    pub markdown: String,
    /// None when it could not be written to disk.
    #[serde(default)]
    pub path: Option<String>,
    /// Transcript length when it arrived: what comes after are follow-ups.
    #[serde(default)]
    pub entries_len: usize,
    #[serde(default)]
    pub check: Option<SourceCheck>,
    /// The check that is running now; `check` stays until this one has a result.
    #[serde(default)]
    pub checking: Option<SourceCheck>,
}

impl ResearchReport {
    /// A failed attempt never wipes out what an earlier one found.
    pub fn take_check(&mut self, new: SourceCheck) {
        if new.running {
            self.checking = Some(new);
            return;
        }
        self.checking = None;
        match self.check.as_mut().filter(|old| !old.claims.is_empty() && new.problem.is_some()) {
            Some(old) => {
                if !new.links.is_empty() {
                    old.links = new.links;
                }
                old.problem = new.problem;
            }
            None => self.check = Some(new),
        }
    }
}

/// The research of a session: question, plan, researchers and report.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResearchState {
    pub question: String,
    /// Transcript index of the prompt that asked it.
    #[serde(default)]
    pub started_at: usize,
    #[serde(default)]
    pub phase: ResearchPhase,
    /// Asked with `/research!`: never stop to have a plan approved.
    #[serde(default)]
    pub skip_plan: bool,
    #[serde(default)]
    pub options: ResearchOptions,
    #[serde(default)]
    pub plan: ResearchPlan,
    #[serde(default)]
    pub researchers: Vec<ResearcherRecord>,
    #[serde(default)]
    pub report: Option<ResearchReport>,
}

impl ResearchState {
    pub fn new(question: impl Into<String>) -> Self {
        Self { question: question.into(), ..Self::default() }
    }

    /// What the next run does, moving the phase along.
    pub fn next_step(&mut self) -> ResearchStep {
        use ResearchPhase::*;
        if self.phase == Checking
            && let Some(rep) = &self.report
        {
            self.phase = Done;
            return ResearchStep::Check { markdown: rep.markdown.clone(), path: rep.path.clone() };
        }
        match self.phase {
            Starting => {
                self.phase = Running;
                self.plan.tidy();
                self.researchers.clear();
                self.report = None;
                ResearchStep::Run(self.plan.angles.clone())
            }
            Direct => {
                self.phase = Running;
                ResearchStep::Free
            }
            _ if self.report.is_some() => {
                self.phase = Done;
                ResearchStep::Answer
            }
            _ if self.skip_plan => {
                self.phase = Running;
                ResearchStep::Free
            }
            // Researchers only go out on Start, so any other message is about the plan.
            _ => {
                self.phase = Planning;
                ResearchStep::Plan(self.plan.angles.clone())
            }
        }
    }

    /// A plan from the Lead replaces the one on screen.
    pub fn take_plan(&mut self, plan: ResearchPlan) {
        self.plan = plan;
        self.phase = ResearchPhase::Ready;
    }

    /// Settles the phase once a run is over.
    pub fn run_ended(&mut self, cancelled: bool, errored: bool) {
        use ResearchPhase::*;
        self.phase = match self.phase {
            // A plan that was there before a stopped or failed change is still good to start.
            Planning if (cancelled || errored) && !self.plan.angles.is_empty() => Ready,
            Planning if errored && !cancelled => Failed,
            Planning if !cancelled => NeedsInput,
            Running | Done | Checking if self.report.is_some() => Done,
            Planning | Starting | Direct | Running if cancelled => Stopped,
            // Asked to skip the plan, the Lead still had a question first.
            Running if self.skip_plan && !errored && self.researchers.is_empty() => NeedsInput,
            Running | Starting | Direct | Checking => Failed,
            p => p,
        };
        for r in &mut self.researchers {
            if matches!(r.status, WorkerRunStatus::Queued | WorkerRunStatus::Running) {
                r.status = WorkerRunStatus::Failed;
            }
        }
        if let Some(rep) = self.report.as_mut()
            && let Some(c) = rep.checking.take()
        {
            let problem = Some(crate::research::CHECK_STOPPED.into());
            rep.take_check(SourceCheck { running: false, problem, ..c });
        }
    }

    pub fn can_start(&self) -> bool {
        use ResearchPhase::*;
        matches!(self.phase, Ready | Stopped | Failed)
            && self.plan.angles.iter().any(|a| !a.is_blank())
    }

    /// The transcript was cut before entry `pos`. False when the question itself is gone.
    pub fn rewound_to(&mut self, pos: usize) -> bool {
        if self.report.as_ref().is_some_and(|r| r.entries_len > pos) {
            self.report = None;
            self.researchers.clear();
            self.phase = if self.plan.angles.is_empty() {
                ResearchPhase::Stopped
            } else {
                ResearchPhase::Ready
            };
        }
        // `Direct` is a new question that has not been sent yet.
        self.started_at < pos || self.phase == ResearchPhase::Direct
    }

    /// Folds one wave's live rows in. `count` finds the sources in a finished row's text.
    pub fn record_workers(&mut self, workers: &[ActiveWorkerSnapshot], title: impl Fn(&str) -> String, count: impl Fn(&str) -> usize) {
        // The agent that checks the report is not one of its researchers.
        for w in workers.iter().filter(|w| !crate::research::is_check_task(&w.task)) {
            let pos = self.researchers.iter().position(|r| r.id == w.id && r.task == w.task);
            let old = pos.map(|i| self.researchers[i].status);
            let finished = matches!(w.status, WorkerRunStatus::Done | WorkerRunStatus::Failed);
            if finished && old == Some(w.status) {
                continue;
            }
            let rec = ResearcherRecord {
                id: w.id.clone(),
                title: self
                    .plan
                    .angles
                    .iter()
                    .find(|a| a.task == w.task)
                    .map_or_else(|| title(&w.task), |a| a.title.clone()),
                task: w.task.clone(),
                model_name: w.model_name.clone(),
                status: w.status,
                duration_ms: w.duration_ms,
                source_count: if finished { count(&w.full_output) } else { 0 },
                findings: w.full_output.clone(),
                since: pos
                    .and_then(|i| self.researchers[i].since)
                    .or_else(|| (w.status == WorkerRunStatus::Running).then(std::time::Instant::now)),
            };
            match pos {
                Some(i) => self.researchers[i] = rec,
                None => self.researchers.push(rec),
            }
        }
    }
}

pub const PROJECT_LEAD_ROLE: &str = "Project Lead";
pub const PROJECT_LEAD_BRIEF: &str = "project lead: holds the user context, splits work, commits and deploys; plans, researches and reviews itself whenever no specialist role is set up for that job";
pub const WORKER_BRIEF: &str = "worker: the project lead's hands; implements exactly the brief in an isolated worktree and reports back instead of deciding";
const LEGACY_LEAD_ROLE: &str = "Orchestrator";
const LEGACY_LEAD_BRIEF: &str = "orchestrator: holds the user context, splits work, commits and deploys";
const LEGACY_WORKER_BRIEF: &str = "worker: all code implementation in isolated worktrees";

/// Saved setups name the entry role "Orchestrator" (its name before 0.2): read it as the Project
/// Lead. Custom names are kept as they are.
fn de_role_name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let role = String::deserialize(d)?;
    Ok(if role == LEGACY_LEAD_ROLE { PROJECT_LEAD_ROLE.into() } else { role })
}

/// Built-in briefs saved before 0.2 become today's; a brief the user wrote is kept.
fn de_role_brief<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let brief = String::deserialize(d)?;
    Ok(match brief.as_str() {
        LEGACY_LEAD_BRIEF => PROJECT_LEAD_BRIEF.into(),
        LEGACY_WORKER_BRIEF => WORKER_BRIEF.into(),
        _ => brief,
    })
}

/// Who covers each job a delegating Lead could hand off, worked out by Mu from the roles it can
/// delegate to, so the Lead never has to guess whether a specialist exists. An empty list means
/// the job is the Lead's own.
#[derive(Debug, Default, PartialEq)]
pub struct LeadDuties {
    pub edit: Vec<String>,
    pub plan: Vec<String>,
    pub research: Vec<String>,
    /// Reviewers that run by themselves on every change (trigger "auto on diff").
    pub auto_review: Vec<String>,
    /// Reviewers the Lead calls on (trigger "on delegate").
    pub review: Vec<String>,
    pub verify: Vec<String>,
}

impl LeadDuties {
    /// Sorts each delegatable stage into the job it covers. Only the role's name and its brief's
    /// leading label (the words before the first ':', as in "scout: fast lookups") are read: the
    /// rest of a brief is free prose ("implements the plan") that must not change the job.
    /// Second-opinion and plan-checking reviewers cover none of the five jobs: they are extra
    /// voices the Lead may call, so they must not stop it from planning or reviewing itself.
    pub fn from_stages<'a>(stages: impl IntoIterator<Item = &'a AgentNode>) -> Self {
        let mut d = LeadDuties::default();
        for n in stages {
            if !n.is_delegatable() {
                continue;
            }
            let label = n.brief.split_once(':').map_or("", |(head, _)| head);
            let text = format!("{} {}", n.role, label).to_ascii_lowercase();
            // Word starts, not substrings: "plan" must match "planner" but not "explanation".
            let tokens: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric()).collect();
            let has = |words: &[&str]| words.iter().any(|w| tokens.iter().any(|t| t.starts_with(w)));
            let role = n.role.clone();
            match n.kind {
                AgentRoleKind::Lead => {}
                AgentRoleKind::Worker if has(&["plan"]) => d.plan.push(role),
                AgentRoleKind::Worker
                    if n.sandbox == SandboxMode::ReadOnly
                        || has(&["scout", "research", "survey", "lookup", "explor", "investigat"]) =>
                {
                    d.research.push(role)
                }
                AgentRoleKind::Worker => d.edit.push(role),
                AgentRoleKind::Reviewer if has(&["plan", "opinion"]) => {}
                AgentRoleKind::Reviewer if has(&["browser", "visual", "verif", "screenshot"]) => {
                    d.verify.push(role)
                }
                AgentRoleKind::Reviewer if n.trigger == HandoffTrigger::AutoOnDiff => {
                    d.auto_review.push(role)
                }
                AgentRoleKind::Reviewer => d.review.push(role),
            }
        }
        d
    }

    /// The roles meant for how things look (named so, or labelled so in their brief), makers first.
    pub fn visual_roles<'a>(stages: impl IntoIterator<Item = &'a AgentNode>) -> Vec<&'a AgentNode> {
        let mut out: Vec<&AgentNode> = stages
            .into_iter()
            .filter(|n| {
                let label = n.brief.split_once(':').map_or("", |(head, _)| head);
                let text = format!("{} {label}", n.role).to_ascii_lowercase();
                n.is_delegatable()
                    && text
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|w| matches!(w, "ui" | "ux") || ["visual", "design", "frontend"].iter().any(|v| w.starts_with(v)))
            })
            .collect();
        out.sort_by_key(|n| n.kind != AgentRoleKind::Worker);
        out
    }

    /// No reviewer of any kind: checking the workers' changes is the Lead's job.
    pub fn lead_reviews(&self) -> bool {
        self.auto_review.is_empty() && self.review.is_empty()
    }

    /// The "who does what" block for the Lead's instructions.
    pub fn render(&self) -> String {
        let names = |v: &[String]| v.iter().map(|r| format!("`{r}`")).collect::<Vec<_>>().join(", ");
        let line = |job: &str, who: &[String], own: &str| {
            if who.is_empty() {
                format!("- {job}: YOURS. {own}")
            } else {
                format!("- {job}: delegate to {}. Do not do it yourself.", names(who))
            }
        };
        let review = if self.auto_review.is_empty() {
            line(
                "Reviewing changes",
                &self.review,
                "Before you report back or commit, read the diff of every change a worker made and send fixes back to that worker.",
            )
        } else {
            let extra = if self.review.is_empty() {
                String::new()
            } else {
                format!(" For a deeper look you can also delegate a review to {}.", names(&self.review))
            };
            format!(
                "- Reviewing changes: {} reviews every change automatically after your turn. Do not review it yourself.{extra}",
                names(&self.auto_review)
            )
        };
        [
            "WHO DOES WHAT IN THIS SETUP (worked out by Mu from the configured roles; follow it exactly):".to_string(),
            line("Code edits", &self.edit, "No worker can edit files here, so make the edits yourself."),
            line("Planning", &self.plan, "Plan the work yourself before delegating it."),
            line("Research and codebase surveys", &self.research, "Do the lookups and reading yourself."),
            review,
            line("Live UI and browser checks", &self.verify, "Do them yourself when the task needs one."),
            "A job with a role above goes to that role even when you could do it faster yourself. A job marked YOURS is yours: do it, and never hand it to a role that was not set up for it (a code-editing worker does not plan, research or review). Quick single-file reads to answer a direct question are fine either way.".to_string(),
        ]
        .join("\n")
    }
}

impl AgentNode {
    /// A downstream stage the Lead can hand work to: anything triggered by delegation or by a
    /// diff, and every Worker. Manual-only reviewers are run by the user, not the Lead.
    pub fn is_delegatable(&self) -> bool {
        self.kind != AgentRoleKind::Lead
            && (matches!(self.trigger, HandoffTrigger::OnDelegate | HandoffTrigger::AutoOnDiff)
                || self.kind == AgentRoleKind::Worker)
    }

    pub fn role_presets() -> Vec<RolePreset> {
        vec![
            RolePreset {
                id: "orchestrator",
                category: RoleCategory::Decide,
                role: PROJECT_LEAD_ROLE,
                brief: PROJECT_LEAD_BRIEF,
                kind: AgentRoleKind::Lead,
                model: ModelSpec::opus(),
                effort: EffortLevel::High,
                sandbox: SandboxMode::MainWorkspace,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::Entry,
            },
            RolePreset {
                id: "planner",
                category: RoleCategory::Think,
                role: "Planner",
                brief: "planner: designs concrete step-by-step plans before code edits",
                kind: AgentRoleKind::Worker,
                model: ModelSpec::opus(),
                effort: EffortLevel::High,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::OnDelegate,
            },
            RolePreset {
                id: "plan-second-opinion",
                category: RoleCategory::Think,
                role: "Plan 2nd Opinion",
                brief: "second opinion on a Claude plan (migration, architecture)",
                kind: AgentRoleKind::Reviewer,
                model: ModelSpec::gpt_6_2_sol(),
                effort: EffortLevel::High,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::OnDelegate,
            },
            RolePreset {
                id: "scout",
                category: RoleCategory::Look,
                role: "Scout",
                brief: "scout: fast \"where is X\" file, symbol, and callsite lookup",
                kind: AgentRoleKind::Worker,
                model: ModelSpec::hydrogen(),
                effort: EffortLevel::Low,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 3,
                trigger: HandoffTrigger::OnDelegate,
            },
            RolePreset {
                id: "researcher",
                category: RoleCategory::Look,
                role: "Researcher",
                brief: "researcher and surveyor: web, whole-repo reads, blast radius",
                kind: AgentRoleKind::Worker,
                model: ModelSpec::carbon(),
                effort: EffortLevel::Medium,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 2,
                trigger: HandoffTrigger::OnDelegate,
            },
            RolePreset {
                id: "worker",
                category: RoleCategory::Do,
                role: "Worker",
                brief: WORKER_BRIEF,
                kind: AgentRoleKind::Worker,
                model: ModelSpec::neon(),
                effort: EffortLevel::High,
                sandbox: SandboxMode::GitWorktree,
                min_workers: 1,
                max_workers: 3,
                trigger: HandoffTrigger::OnDelegate,
            },
            RolePreset {
                id: "diff-reviewer",
                category: RoleCategory::Check,
                role: "Diff Reviewer",
                brief: "reviewer of Gemini diffs: audits bugs, regressions, and edge cases",
                kind: AgentRoleKind::Reviewer,
                model: ModelSpec::opus(),
                effort: EffortLevel::High,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::AutoOnDiff,
            },
            RolePreset {
                id: "visual-checker",
                category: RoleCategory::Check,
                role: "Visual Checker",
                brief: "visual checker of Gemini UI: inspects layout, hierarchy, and visual bugs",
                kind: AgentRoleKind::Reviewer,
                model: ModelSpec::sonnet(),
                effort: EffortLevel::High,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::OnDelegate,
            },
            RolePreset {
                id: "browser-verifier",
                category: RoleCategory::Check,
                role: "Browser Verifier",
                brief: "verifier, live in the browser: exercises flows, checks console and screenshots",
                kind: AgentRoleKind::Reviewer,
                model: ModelSpec::sonnet(),
                effort: EffortLevel::Medium,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::OnDelegate,
            },
            RolePreset {
                id: "bug-second-opinion",
                category: RoleCategory::Check,
                role: "Bug 2nd Opinion",
                brief: "second opinion on a bug Gemini failed to fix twice",
                kind: AgentRoleKind::Reviewer,
                model: ModelSpec::gpt_6_2_sol(),
                effort: EffortLevel::XHigh,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::OnDelegate,
            },
        ]
    }

    pub fn from_preset(preset: &RolePreset) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            role: preset.role.into(),
            kind: preset.kind,
            model: preset.model.clone(),
            effort: preset.effort,
            ultracode: false,
            sandbox: preset.sandbox,
            min_workers: preset.min_workers,
            max_workers: preset.max_workers,
            trigger: preset.trigger,
            brief: preset.brief.into(),
            chat: false,
        }
    }

    pub fn apply_preset(&mut self, preset: &RolePreset, keep_entry_trigger: bool) {
        self.role = preset.role.into();
        self.kind = preset.kind;
        self.model = preset.model.clone();
        self.effort = preset.effort;
        self.sandbox = preset.sandbox;
        self.min_workers = preset.min_workers;
        self.max_workers = preset.max_workers;
        self.trigger = if keep_entry_trigger {
            HandoffTrigger::Entry
        } else {
            preset.trigger
        };
        self.brief = preset.brief.into();
    }

    #[allow(dead_code)]
    pub fn default_chain() -> Vec<AgentNode> {
        vec![
            AgentNode {
                id: Uuid::new_v4().to_string(),
                role: "Lead".into(),
                kind: AgentRoleKind::Lead,
                model: ModelSpec::opus(),
                effort: EffortLevel::High,
                ultracode: false,
                sandbox: SandboxMode::MainWorkspace,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::Entry,
                brief: String::new(),
                chat: false,
            },
            AgentNode {
                id: Uuid::new_v4().to_string(),
                role: "Worker".into(),
                kind: AgentRoleKind::Worker,
                model: ModelSpec::sonnet(),
                effort: EffortLevel::Medium,
                ultracode: false,
                sandbox: SandboxMode::GitWorktree,
                min_workers: 1,
                max_workers: 3,
                trigger: HandoffTrigger::OnDelegate,
                brief: String::new(),
                chat: false,
            },
            AgentNode {
                id: Uuid::new_v4().to_string(),
                role: "Reviewer".into(),
                kind: AgentRoleKind::Reviewer,
                model: ModelSpec::gpt_6_2_sol(),
                effort: EffortLevel::High,
                ultracode: false,
                sandbox: SandboxMode::ReadOnly,
                min_workers: 1,
                max_workers: 1,
                trigger: HandoffTrigger::AutoOnDiff,
                brief: String::new(),
                chat: false,
            },
        ]
    }

    pub fn new_subagent() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            role: "Subagent".into(),
            kind: AgentRoleKind::Worker,
            model: ModelSpec::sonnet(),
            effort: EffortLevel::Medium,
            ultracode: false,
            sandbox: SandboxMode::GitWorktree,
            min_workers: 1,
            max_workers: 2,
            trigger: HandoffTrigger::OnDelegate,
            brief: String::new(),
            chat: false,
        }
    }

    pub fn worker_range_badge(&self) -> Option<String> {
        if self.min_workers == 1 && self.max_workers == 1 {
            None
        } else if self.min_workers == self.max_workers {
            Some(format!("x{}", self.min_workers))
        } else {
            Some(format!("x{}-{}", self.min_workers, self.max_workers))
        }
    }

    pub fn step_min_workers(&mut self, delta: i8) {
        let next = (self.min_workers as i8 + delta).clamp(1, 8) as u8;
        self.min_workers = next;
        if self.min_workers > self.max_workers {
            self.max_workers = self.min_workers;
        }
    }

    pub fn step_max_workers(&mut self, delta: i8) {
        let next = (self.max_workers as i8 + delta).clamp(1, 8) as u8;
        self.max_workers = next;
        if self.max_workers < self.min_workers {
            self.min_workers = self.max_workers;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelTemplate {
    pub id: String,
    pub name: String,
    pub nodes: Vec<AgentNode>,
}

impl ModelTemplate {
    /// Built-in role-specialized multi-model setups (Decide · Think · Look · Do · Check).
    /// Shown as 1-click starter setups alongside the user's own saved templates.
    pub fn builtin_presets() -> Vec<ModelTemplate> {
        let presets = AgentNode::role_presets();
        let pick = |id: &str| -> AgentNode {
            presets
                .iter()
                .find(|p| p.id == id)
                .map(AgentNode::from_preset)
                .unwrap_or_else(AgentNode::new_subagent)
        };

        let mut fast_orch = pick("orchestrator");
        fast_orch.model = ModelSpec::sonnet();
        fast_orch.effort = EffortLevel::Medium;

        let mut dual_reviewer = pick("diff-reviewer");
        dual_reviewer.model = ModelSpec::gpt_6_2_sol();

        vec![
            ModelTemplate {
                id: "builtin-lead-and-hands".into(),
                name: "Project Lead + Worker (simplest)".into(),
                nodes: vec![pick("orchestrator"), pick("worker")],
            },
            ModelTemplate {
                id: "builtin-full-squad".into(),
                name: "Full Squad (Decide·Think·Look·Do·Check)".into(),
                nodes: presets.iter().map(AgentNode::from_preset).collect(),
            },
            ModelTemplate {
                id: "builtin-gemini-build-claude-check".into(),
                name: "Gemini Build + Claude Check".into(),
                nodes: vec![
                    pick("orchestrator"),
                    pick("scout"),
                    pick("researcher"),
                    pick("worker"),
                    pick("diff-reviewer"),
                    pick("visual-checker"),
                    pick("browser-verifier"),
                    pick("bug-second-opinion"),
                ],
            },
            ModelTemplate {
                id: "builtin-plan-dual-opinion".into(),
                name: "Plan + Dual Opinion + Ship".into(),
                nodes: vec![
                    pick("orchestrator"),
                    pick("planner"),
                    pick("plan-second-opinion"),
                    pick("researcher"),
                    pick("worker"),
                    dual_reviewer,
                ],
            },
            ModelTemplate {
                id: "builtin-fast-look-do-verify".into(),
                name: "Fast Look + Do + Verify".into(),
                nodes: vec![
                    fast_orch,
                    pick("scout"),
                    pick("worker"),
                    pick("browser-verifier"),
                ],
            },
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionStatus {
    Idle,
    Running,
    NeedsApproval,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecklistStatus {
    Pending,
    InProgress,
    Done,
    Failed,
}

impl ChecklistStatus {
    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "done" | "completed" | "complete" | "finished" | "success" => Self::Done,
            "in_progress" | "in-progress" | "running" | "active" | "working" => Self::InProgress,
            "failed" | "error" | "blocked" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

/// A run that ended (or an app restart) leaves no step actually in progress.
pub fn settle_checklist(items: &mut [ChecklistItem]) {
    for it in items {
        if it.status == ChecklistStatus::InProgress {
            it.status = ChecklistStatus::Pending;
        }
    }
}

#[cfg(test)]
mod checklist_settle_tests {
    use super::*;

    #[test]
    fn in_progress_becomes_pending_and_others_stay() {
        let mk = |status| ChecklistItem { title: "t".into(), status };
        let mut v = vec![mk(ChecklistStatus::InProgress), mk(ChecklistStatus::Done), mk(ChecklistStatus::Failed)];
        settle_checklist(&mut v);
        assert_eq!(v[0].status, ChecklistStatus::Pending);
        assert_eq!(v[1].status, ChecklistStatus::Done);
        assert_eq!(v[2].status, ChecklistStatus::Failed);
    }
}

/// A separate job an agent suggested (`suggest_task`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideTask {
    pub id: String,
    pub title: String,
    pub why: String,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub title: String,
    pub status: ChecklistStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkerRunStatus {
    Queued,
    Running,
    Done,
    Failed,
}

impl WorkerRunStatus {
    pub fn label(&self) -> &'static str {
        match self {
            WorkerRunStatus::Queued => "queued",
            WorkerRunStatus::Running => "running",
            WorkerRunStatus::Done => "done",
            WorkerRunStatus::Failed => "failed",
        }
    }
}

/// One completed tool call of a worker (display only).
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WorkerAction {
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub arg: String,
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub ms: u64,
}

/// What a running worker is currently waiting on.
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum WorkerWait {
    #[default]
    Starting,
    Model,
    Tool,
    /// Waiting for the user to answer one of the worker's policy questions.
    Approval,
    Idle,
}

/// Marker inside the node id of a delegated worker's own transcript turn.
const DELEGATED_WORKER_TAG: &str = "~dw";

/// Node id for the transcript turn of worker `idx` in delegation wave `wave` of lead node `lead`.
/// Unique per wave, unlike the Subagents-panel ids, which restart on every delegation.
pub fn delegated_worker_id(lead: &str, wave: usize, idx: usize) -> String {
    format!("{lead}{DELEGATED_WORKER_TAG}{wave}-{idx}")
}

/// Whether a node id names a delegated worker's transcript turn (display only: such turns
/// must never feed the lead's prompt, the token totals or the context gauge).
pub fn is_delegated_worker_id(id: &str) -> bool {
    delegated_worker_index(id).is_some()
}

/// The worker's index within its wave, if `id` is a delegated worker turn id.
pub fn delegated_worker_index(id: &str) -> Option<usize> {
    let (_, tail) = id.rsplit_once(DELEGATED_WORKER_TAG)?;
    let (wave, idx) = tail.split_once('-')?;
    wave.parse::<usize>().ok()?;
    idx.parse::<usize>().ok()
}

/// Whether an entry is a delegated worker's transcript turn.
pub fn is_delegated_turn(e: &FlightEntry) -> bool {
    matches!(e, FlightEntry::AgentTurn { id, .. } if is_delegated_worker_id(id))
}

/// Worker usage is already counted through the lead, so only non-delegated nodes add to totals.
pub fn should_count_tokens(node_id: &str) -> bool {
    !is_delegated_worker_id(node_id)
}

/// Marks the error note of a failed delegated worker (it fails its own bubble, not the run).
pub const WORKER_ERROR_PREFIX: &str = "Subagent failed: ";

/// Entries that are shown to the phone: everything except delegated worker turns and the
/// failure notes of failed workers.
pub fn remote_visible_entries(entries: &[FlightEntry]) -> impl DoubleEndedIterator<Item = &FlightEntry> {
    entries.iter().filter(|e| {
        !is_delegated_turn(e)
            && !matches!(e, FlightEntry::SystemNote { is_error: true, text } if text.starts_with(WORKER_ERROR_PREFIX))
    })
}

/// Settle delegated turns still marked `streaming` (run ended, cancelled, or crash on load).
/// Returns how many were settled.
pub fn settle_streaming_delegated(entries: &mut [FlightEntry]) -> usize {
    let mut n = 0;
    for e in entries.iter_mut() {
        if let FlightEntry::AgentTurn {
            id,
            streaming,
            thinking,
            thinking_started_at,
            duration_label,
            ..
        } = e
        {
            if *streaming && is_delegated_worker_id(id) {
                *streaming = false;
                *thinking = false;
                *thinking_started_at = None;
                if duration_label.trim().is_empty() {
                    *duration_label = "stopped".into();
                }
                n += 1;
            }
        }
    }
    n
}

/// Cap for one delegated bubble's body in the chat, and its marker.
pub const DELEGATED_BODY_CAP: usize = 48 * 1024;
pub const DELEGATED_TOOL_CAP: usize = 100;
pub const DELEGATED_TRUNCATED_MARK: &str =
    "\n\n... output truncated in chat; full output in the Subagents panel";

/// Whether the cap was already hit (the marker is always the tail: nothing is appended after it).
pub fn delegated_body_truncated(body: &str) -> bool {
    body.ends_with(DELEGATED_TRUNCATED_MARK)
}

/// Append `delta` to a delegated body, honoring the cap (marker added once).
pub fn append_capped_delegated(body: &mut String, delta: &str) {
    if delegated_body_truncated(body) {
        return;
    }
    if body.len() + delta.len() <= DELEGATED_BODY_CAP {
        body.push_str(delta);
        return;
    }
    let room = DELEGATED_BODY_CAP.saturating_sub(body.len());
    let mut cut = room.min(delta.len());
    while cut > 0 && !delta.is_char_boundary(cut) {
        cut -= 1;
    }
    body.push_str(&delta[..cut]);
    body.push_str(DELEGATED_TRUNCATED_MARK);
}

#[cfg(test)]
mod delegated_worker_id_tests {
    use super::*;

    fn turn(id: &str, streaming: bool) -> FlightEntry {
        FlightEntry::AgentTurn {
            id: id.into(),
            role: "r".into(),
            kind: AgentRoleKind::Worker,
            model: ModelSpec::catalog()[0].clone(),
            effort: EffortLevel::Medium,
            ultracode: false,
            worker_badge: None,
            body: "hello".into(),
            duration_label: String::new(),
            tokens: TokenUsage::default(),
            tokens_per_sec: None,
            tools: Vec::new(),
            streaming,
            thinking: false,
            thinking_ms: 0,
            thinking_started_at: None,
            thought_text: String::new(),
            details_expanded: false,
            parsed_segments: Vec::new(),
            parsed_body_len: 0,
        }
    }

    #[test]
    fn helpers_skip_delegated_turns() {
        assert!(should_count_tokens("lead-t1"));
        assert!(!should_count_tokens("lead-t1~dw1-0"));
        let mut es = vec![turn("lead-t1", false), turn("lead-t1~dw1-0", true), turn("lead-t1-m1", true)];
        es.pop();
        assert_eq!(remote_visible_entries(&es).count(), 1);
        es.push(FlightEntry::SystemNote { text: format!("{WORKER_ERROR_PREFIX}boom"), is_error: true });
        es.push(FlightEntry::SystemNote { text: "run failed".into(), is_error: true });
        assert_eq!(remote_visible_entries(&es).count(), 2);
        es.truncate(2);
        assert_eq!(settle_streaming_delegated(&mut es), 1);
        assert!(!matches!(&es[1], FlightEntry::AgentTurn { streaming: true, .. }));
        assert_eq!(settle_streaming_delegated(&mut es), 0);
    }

    #[test]
    fn cap_adds_marker_once() {
        let mut body = "x".repeat(DELEGATED_BODY_CAP - 2);
        append_capped_delegated(&mut body, "abcdef");
        append_capped_delegated(&mut body, "more");
        assert_eq!(body.matches("truncated in chat").count(), 1);
        assert!(body.len() <= DELEGATED_BODY_CAP + DELEGATED_TRUNCATED_MARK.len());
    }

    #[test]
    fn cap_survives_tool_text_alternation() {
        let mut body = String::new();
        let mut len_after_cap = None;
        for i in 0..2000 {
            // Mirrors the TextDelta handler: a "\n\n" break precedes each text after a tool.
            if !delegated_body_truncated(&body) {
                body.push_str("\n\n");
            }
            append_capped_delegated(&mut body, &"y".repeat(500));
            if len_after_cap.is_none() && delegated_body_truncated(&body) {
                len_after_cap = Some(body.len());
            }
            if let Some(l) = len_after_cap {
                assert_eq!(body.len(), l, "grew at iteration {i}");
            }
        }
        assert!(len_after_cap.is_some());
        assert_eq!(body.matches("truncated in chat").count(), 1);
    }

    #[test]
    fn recap_skips_delegated_turns() {
        let mut s = Session::new_blank("w".into(), "b".into(), Vec::new(), 1);
        s.entries.push(turn("lead-t1", false));
        s.entries.push(turn("lead-t1~dw1-0", false));
        let r = s.recent_recap(8, 100);
        assert_eq!(r.lines().count(), 1);
    }

    #[test]
    fn id_round_trips_and_rejects_other_ids() {
        let id = delegated_worker_id("lead-t1-m2", 3, 1);
        assert_eq!(id, "lead-t1-m2~dw3-1");
        assert!(is_delegated_worker_id(&id));
        assert_eq!(delegated_worker_index(&id), Some(1));
        for other in ["lead-t1", "pi-w-1", "lead~dw", "lead~dwx-1", "lead~dw1-", "lead~dw1-a", ""] {
            assert!(!is_delegated_worker_id(other), "{other}");
        }
    }
}

/// Live per-worker activity reported by the Pi extension. All timestamps are epoch milliseconds.
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkerActivity {
    pub phase: WorkerWait,
    pub tool: String,
    pub arg: String,
    pub tool_started_ms: u64,
    pub phase_started_ms: u64,
    pub started_ms: u64,
    pub last_event_ms: u64,
    pub steps: u32,
    pub model_ms: u64,
    pub tool_ms: u64,
    pub recent: Vec<WorkerAction>,
    pub slowest: Vec<WorkerAction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveWorkerSnapshot {
    pub id: String,
    pub index: usize,
    pub role: String,
    pub model_name: String,
    pub provider: Provider,
    pub effort_label: String,
    pub sandbox: String,
    pub task: String,
    pub status: WorkerRunStatus,
    pub preview: String,
    pub full_output: String,
    pub tokens: TokenUsage,
    pub duration_ms: u64,
    #[serde(default)]
    pub worktree_path: Option<String>,
    /// Its own copy of the project while it works (`worktree_path` is only set for one that is kept).
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub changed_files: Vec<String>,
    #[serde(default)]
    pub expanded: bool,
    #[serde(default)]
    pub activity: WorkerActivity,
    /// The name the lead gave the task.
    #[serde(default)]
    pub task_id: Option<String>,
    /// The tasks it waits for before it can start.
    #[serde(default)]
    pub waits_for: Option<String>,
}

impl ActiveWorkerSnapshot {
    /// "running", "Waiting for build".
    pub fn status_text(&self) -> String {
        match &self.waits_for {
            Some(w) if self.status == WorkerRunStatus::Queued => format!("Waiting for {w}"),
            _ => self.status.label().to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallEntry {
    pub id: String,
    pub verb: String,
    pub target: String,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<String>,
    pub expanded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub name: String,
    pub mime_type: String,
    pub base64_data: String,
    #[serde(default)]
    pub file_path: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub command: String,
    #[serde(default)]
    pub dangerous: bool,
    /// Who is asking when it is not the Lead (e.g. "Worker 2 · Coder"). Empty for the Lead.
    #[serde(default)]
    pub origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownSegment {
    Prose(String),
    CodeBlock { lang: String, code: String },
}

pub fn split_markdown_code_blocks(md: &str) -> Vec<MarkdownSegment> {
    // Normalize inline ```mu_delegate fences (e.g. "done.```mu_delegate") onto their own line
    // so they collapse cleanly into the 1-line delegation summary instead of leaking raw JSON.
    let normalized: std::borrow::Cow<'_, str> = if md.contains("```mu_") {
        std::borrow::Cow::Owned(
            md.replace("```mu_delegate", "\n```mu_delegate")
                .replace("```mu_research_plan", "\n```mu_research_plan")
                .replace("```mu_map", "\n```mu_map")
                .replace("```mu_code", "\n```mu_code"),
        )
    } else {
        std::borrow::Cow::Borrowed(md)
    };
    let mut out = Vec::new();
    let mut prose = String::new();
    let mut in_code = false;
    let mut fence_len: usize = 3;
    let mut lang = String::new();
    let mut code = String::new();

    for line in normalized.lines() {
        let trimmed_start = line.trim_start();
        if !in_code {
            let ticks = trimmed_start.bytes().take_while(|&b| b == b'`').count();
            if ticks >= 3 {
                if !prose.trim().is_empty() {
                    out.push(MarkdownSegment::Prose(prose.trim_end().to_string()));
                }
                prose.clear();
                in_code = true;
                fence_len = ticks;
                lang = trimmed_start[ticks..].trim().to_string();
                code.clear();
                continue;
            }
            if !prose.is_empty() {
                prose.push('\n');
            }
            prose.push_str(line);
        } else {
            let trimmed = line.trim();
            let close_ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
            if close_ticks >= fence_len && close_ticks == trimmed.len() {
                out.push(MarkdownSegment::CodeBlock {
                    lang: std::mem::take(&mut lang),
                    code: std::mem::take(&mut code),
                });
                in_code = false;
                continue;
            }
            if !code.is_empty() {
                code.push('\n');
            }
            code.push_str(line);
        }
    }

    if in_code {
        out.push(MarkdownSegment::CodeBlock { lang, code });
    } else if !prose.trim().is_empty() {
        out.push(MarkdownSegment::Prose(prose.trim_end().to_string()));
    }

    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FlightEntry {
    Prompt {
        #[serde(default)]
        id: String,
        text: String,
        timestamp: DateTime<Local>,
        #[serde(default)]
        checkpoint: Option<String>,
        #[serde(default)]
        badge: Option<String>,
    },
    AgentTurn {
        id: String,
        role: String,
        kind: AgentRoleKind,
        model: ModelSpec,
        effort: EffortLevel,
        ultracode: bool,
        worker_badge: Option<String>,
        body: String,
        duration_label: String,
        #[serde(default)]
        tokens: TokenUsage,
        #[serde(default)]
        tokens_per_sec: Option<f32>,
        tools: Vec<ToolCallEntry>,
        streaming: bool,
        #[serde(skip)]
        thinking: bool,
        #[serde(default)]
        thinking_ms: u64,
        #[serde(skip)]
        thinking_started_at: Option<std::time::Instant>,
        #[serde(default)]
        thought_text: String,
        #[serde(skip)]
        details_expanded: bool,
        #[serde(skip)]
        parsed_segments: Vec<MarkdownSegment>,
        #[serde(skip)]
        parsed_body_len: usize,
    },
    SystemNote {
        text: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffLineKind {
    Header,
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadBackend {
    Pi,
    Claude,
    Codex,
    Agy,
    GeminiCli,
    Grok,
}

impl LeadBackend {
    pub fn label(&self) -> &'static str {
        match self {
            LeadBackend::Pi => "Pi",
            LeadBackend::Claude => "Claude CLI",
            LeadBackend::Codex => "Codex CLI",
            LeadBackend::Agy => "Antigravity (agy)",
            LeadBackend::GeminiCli => "Gemini CLI",
            LeadBackend::Grok => "Grok",
        }
    }

    pub fn key_prefix(&self) -> Option<&'static str> {
        match self {
            LeadBackend::Pi => Some("pi"),
            LeadBackend::Claude => Some("claude"),
            LeadBackend::Codex => Some("codex"),
            LeadBackend::Agy => Some("agy"),
            LeadBackend::Grok => Some("grok"),
            LeadBackend::GeminiCli => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeadTurnProvenance {
    pub backend: LeadBackend,
    pub provider: Provider,
    pub model_display_name: String,
    pub model_id: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub entry_watermark: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMemory {
    pub pi_session_id: Option<String>,
    pub claude_session_id: Option<String>,
    pub codex_thread_id: Option<String>,
    #[serde(default)]
    pub agy_conversation_id: Option<String>,
    #[serde(default)]
    pub grok_session_id: Option<String>,
    /// Tracks the last injected harness preamble fingerprint per backend conversation key
    /// (`"pi:<id>"`, `"claude:<id>"`, `"codex:<id>"`, `"agy:<id>"`) so boilerplate is injected
    /// once per backend conversation (or on chain/settings change) rather than every user turn.
    #[serde(default)]
    pub preamble_fingerprints: std::collections::HashMap<String, u64>,
    /// Maps conversation key (`"pi:<id>"`, `"claude:<id>"`, `"codex:<id>"`, `"agy:<id>"`) to
    /// `entries.len()` right after that backend last completed a Project Lead turn.
    #[serde(default)]
    pub backend_seen_entries: std::collections::HashMap<String, usize>,
    /// Provenance of the most recent completed Project Lead turn.
    #[serde(default)]
    pub last_lead_turn: Option<LeadTurnProvenance>,
    /// Entry index floor set by `/compact` or `/clear`.
    #[serde(default)]
    pub context_floor: usize,
    /// A skill was run in this conversation: Claude keeps all its tools here even with Lean Claude
    /// mode on, because skills rely on helpers and other skills (`/review`, `/impeccable`).
    #[serde(default)]
    pub full_claude: bool,
}

/// What `MuConfig::expand_universal_skill_prompt` starts an expanded skill with.
pub const SKILL_MARK: &str = "<mu_skill name=";

impl SessionMemory {
    pub fn has_context(&self) -> bool {
        self.pi_session_id.is_some()
            || self.claude_session_id.is_some()
            || self.codex_thread_id.is_some()
            || self.agy_conversation_id.is_some()
            || self.grok_session_id.is_some()
    }

    pub fn conversation_key(&self, provider: Provider, via_pi: bool) -> Option<String> {
        if via_pi {
            return self
                .pi_session_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|id| format!("pi:{id}"));
        }
        match provider {
            Provider::Anthropic => self
                .claude_session_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|id| format!("claude:{id}")),
            Provider::OpenAI => self
                .codex_thread_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|id| format!("codex:{id}")),
            Provider::Google => self
                .agy_conversation_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|id| format!("agy:{id}")),
            Provider::XAi => self
                .grok_session_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|id| format!("grok:{id}")),
        }
    }

    pub fn has_context_for(&self, provider: Provider, via_pi: bool) -> bool {
        self.conversation_key(provider, via_pi).is_some()
    }

    pub fn needs_preamble(&self, provider: Provider, via_pi: bool, fingerprint: u64) -> bool {
        match self.conversation_key(provider, via_pi) {
            Some(key) => self.preamble_fingerprints.get(&key).copied() != Some(fingerprint),
            None => true,
        }
    }

    pub fn record_preamble(&mut self, key: String, fingerprint: u64) {
        self.preamble_fingerprints.insert(key, fingerprint);
    }

    pub fn conversation_id_for_backend(&self, backend: LeadBackend) -> Option<&str> {
        let raw = match backend {
            LeadBackend::Pi => self.pi_session_id.as_deref(),
            LeadBackend::Claude => self.claude_session_id.as_deref(),
            LeadBackend::Codex => self.codex_thread_id.as_deref(),
            LeadBackend::Agy => self.agy_conversation_id.as_deref(),
            LeadBackend::Grok => self.grok_session_id.as_deref(),
            LeadBackend::GeminiCli => None,
        };
        raw.filter(|s| !s.is_empty())
    }

    pub fn conversation_key_for_backend(&self, backend: LeadBackend) -> Option<String> {
        let prefix = backend.key_prefix()?;
        let id = self.conversation_id_for_backend(backend)?;
        Some(format!("{prefix}:{id}"))
    }

    pub fn seen_entries_for(&self, key: &str) -> Option<usize> {
        self.backend_seen_entries.get(key).copied()
    }

    pub fn record_lead_turn(
        &mut self,
        backend: LeadBackend,
        provider: Provider,
        model_display_name: String,
        model_id: String,
        conversation_id: Option<String>,
        entry_watermark: usize,
    ) {
        let effective_cid = conversation_id
            .filter(|s| !s.is_empty())
            .or_else(|| self.conversation_id_for_backend(backend).map(str::to_string));
        if backend != LeadBackend::GeminiCli {
            if let (Some(prefix), Some(cid)) = (backend.key_prefix(), effective_cid.as_deref()) {
                self.backend_seen_entries
                    .insert(format!("{prefix}:{cid}"), entry_watermark);
            }
        }
        self.last_lead_turn = Some(LeadTurnProvenance {
            backend,
            provider,
            model_display_name,
            model_id,
            conversation_id: effective_cid,
            entry_watermark,
        });
    }

    pub fn on_entries_inserted(&mut self, at: usize, count: usize) {
        if count == 0 {
            return;
        }
        for w in self.backend_seen_entries.values_mut() {
            if *w > at {
                *w += count;
            }
        }
        if let Some(last) = self.last_lead_turn.as_mut() {
            if last.entry_watermark > at {
                last.entry_watermark += count;
            }
        }
        if self.context_floor > at {
            self.context_floor += count;
        }
    }

    pub fn clamp_watermarks(&mut self, max_len: usize) {
        for w in self.backend_seen_entries.values_mut() {
            *w = (*w).min(max_len);
        }
        self.context_floor = self.context_floor.min(max_len);
        if self
            .last_lead_turn
            .as_ref()
            .is_some_and(|l| l.entry_watermark > max_len)
        {
            self.last_lead_turn = None;
        }
    }

    pub fn clear(&mut self) {
        self.pi_session_id = None;
        self.claude_session_id = None;
        self.codex_thread_id = None;
        self.agy_conversation_id = None;
        self.grok_session_id = None;
        self.preamble_fingerprints.clear();
        self.backend_seen_entries.clear();
        self.last_lead_turn = None;
        self.context_floor = 0;
    }
}

fn default_now() -> DateTime<Local> {
    Local::now()
}

/// A run that ended because mu went away, not because it was done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interrupted {
    #[default]
    No,
    /// mu closed or crashed: the user decides (Continue).
    Ask,
    /// mu stopped it for a restart, or the connection dropped: mu goes on by itself.
    Auto,
}

/// A worker that had not finished yet, kept on disk so the lead can be told where its work is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnfinishedWorker {
    pub role: String,
    pub task: String,
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub working_dir: String,
    pub branch: String,
    pub status: SessionStatus,
    pub nodes: Vec<AgentNode>,
    pub entries: Vec<FlightEntry>,
    #[serde(default)]
    pub pending_approval: Option<ApprovalRequest>,
    /// Live working-tree diffs (recomputed from git, excluded from sessions.json to prevent bloat).
    #[serde(skip)]
    pub diffs: Vec<FileDiff>,
    #[serde(default)]
    pub total_tokens: TokenUsage,
    /// Context size as of the first stage's latest request (`AgentEvent::ContextSize`).
    #[serde(default)]
    pub last_turn_context_tokens: u64,
    #[serde(default)]
    pub memory: SessionMemory,
    #[serde(default = "default_now")]
    pub updated_at: DateTime<Local>,
    #[serde(default)]
    pub plan_mode: bool,
    /// Never set together with `plan_mode`: change modes through `set_mode`.
    #[serde(default)]
    pub research_mode: bool,
    /// A chat: one model, no project. Set when it is created; "Continue in a project" clears it.
    #[serde(default)]
    pub chat: bool,
    /// The latest research of this session (kept when the mode changes).
    #[serde(default)]
    pub research: Option<ResearchState>,
    #[serde(default)]
    pub stopped_by_user: bool,
    #[serde(default)]
    pub pending_compact_handoff: Option<String>,
    #[serde(skip)]
    #[allow(dead_code)]
    pub terminal_lines: Vec<String>,
    #[serde(default)]
    pub checklist: Vec<ChecklistItem>,
    #[serde(skip)]
    pub active_workers: Vec<ActiveWorkerSnapshot>,
    /// Set when this session was spawned by a scheduled automation job (used to skip overlapping runs).
    #[serde(default)]
    pub automation_job_id: Option<String>,
    /// Pinned sessions sort first in the rail (view-only).
    #[serde(default)]
    pub pinned: bool,
    /// Archived sessions are hidden from the rail unless "show archived" is on.
    #[serde(default)]
    pub archived: bool,
    /// Set when the user renamed the session; disables AI auto-naming.
    #[serde(default)]
    pub title_locked: bool,
    #[serde(default)]
    pub interrupted: Interrupted,
    #[serde(default)]
    pub unfinished_workers: Vec<UnfinishedWorker>,
    /// The session this one is listed under in the rail (one level only).
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Whether the sessions listed under this one are folded away.
    #[serde(default)]
    pub children_folded: bool,
    /// Separate jobs the agent suggested, waiting for Start or Dismiss.
    #[serde(default)]
    pub side_tasks: Vec<SideTask>,
}

impl Session {
    /// Whether the Continue button is offered.
    pub fn can_continue(&self) -> bool {
        self.stopped_by_user || self.interrupted == Interrupted::Ask
    }

    pub fn has_folder(&self) -> bool {
        !self.working_dir.trim().is_empty()
    }

    /// 0 = not known. The session's token total is no substitute: it only ever grows.
    pub fn active_context_tokens(&self) -> u64 {
        self.last_turn_context_tokens
    }

    #[allow(dead_code)]
    pub fn context_fill_pct(&self) -> f32 {
        let cap = self
            .nodes
            .first()
            .map(|n| n.model.context_window_tokens())
            .unwrap_or(200_000)
            .max(1) as f32;
        ((self.active_context_tokens() as f32 / cap) * 100.0).clamp(0.0, 100.0)
    }

    pub fn context_window_summary(&self) -> (String, f32) {
        let used = self.active_context_tokens();
        let cap = self
            .nodes
            .first()
            .map(|n| n.model.context_window_tokens())
            .unwrap_or(200_000)
            .max(1);
        let pct = ((used as f32 / cap as f32) * 100.0).clamp(0.0, 100.0);
        let fmt_tok = |n: u64| -> String {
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
                format!("{n}")
            }
        };
        let label = format!("{} / {} · {:.0}%", fmt_tok(used), fmt_tok(cap), pct);
        (label, pct)
    }

    pub fn project_name(&self) -> String {
        if self.chat {
            return "Chat".to_string();
        }
        if !self.has_folder() {
            return "No folder".to_string();
        }
        std::path::Path::new(&self.working_dir)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace")
            .to_string()
    }

    pub fn project_monogram(&self) -> String {
        if !self.has_folder() {
            return "NF".to_string();
        }
        let name = self.project_name();
        let parts: Vec<&str> = name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() >= 2 {
            let a = parts[0].chars().next().unwrap_or('M');
            let b = parts[1].chars().next().unwrap_or('U');
            format!("{}{}", a, b).to_ascii_uppercase()
        } else {
            let mut chars = name.chars().filter(|c| c.is_ascii_alphanumeric());
            let a = chars.next().unwrap_or('M');
            let b = chars.next().unwrap_or('U');
            format!("{}{}", a, b).to_ascii_uppercase()
        }
    }

    pub fn relative_age_label(&self) -> String {
        let secs = Local::now()
            .signed_duration_since(self.updated_at)
            .num_seconds()
            .max(0);
        if secs < 60 {
            "now".into()
        } else if secs < 3600 {
            format!("{}m", secs / 60)
        } else if secs < 86400 {
            format!("{}h", secs / 3600)
        } else {
            format!("{}d", secs / 86400)
        }
    }

    /// Returns the last `max_turns` non-empty prompt/agent turns in chronological order,
    /// scanning backwards so large histories do not touch earlier entries.
    pub fn recent_recap_lines(&self, max_turns: usize, max_chars_per_turn: usize) -> Vec<String> {
        if max_turns == 0 || max_chars_per_turn == 0 {
            return Vec::new();
        }
        let mut lines = Vec::with_capacity(max_turns);
        for entry in self.entries.iter().rev() {
            match entry {
                FlightEntry::Prompt { text, .. } => {
                    let short = collapse_whitespace_chars(text, max_chars_per_turn);
                    if !short.is_empty() {
                        lines.push(format!("- User: {short}"));
                        if lines.len() >= max_turns {
                            break;
                        }
                    }
                }
                FlightEntry::AgentTurn { id, role, body, .. }
                    if !body.trim().is_empty() && !is_delegated_worker_id(id) =>
                {
                    let short = collapse_whitespace_chars(body, max_chars_per_turn);
                    if !short.is_empty() {
                        lines.push(format!("- {role}: {short}"));
                        if lines.len() >= max_turns {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        lines.reverse();
        lines
    }

    /// Whether a `/skill` was run since the conversation started (or was last cleared).
    pub fn ran_a_skill(&self) -> bool {
        self.entries.iter().skip(self.memory.context_floor).any(|e| {
            matches!(e, FlightEntry::Prompt { text, badge, .. }
                if text.trim_start().starts_with('/') || badge.as_deref().is_some_and(|b| b.starts_with('/')))
        })
    }

    pub fn recent_recap(&self, max_turns: usize, max_chars_per_turn: usize) -> String {
        self.recent_recap_lines(max_turns, max_chars_per_turn)
            .join("\n")
    }

    pub fn mode(&self) -> SessionMode {
        if self.chat {
            return SessionMode::Chat;
        }
        match (self.plan_mode, self.research_mode) {
            (true, _) => SessionMode::Plan,
            (false, true) => SessionMode::Research,
            (false, false) => SessionMode::Build,
        }
    }

    /// Switches between Build, Plan and Research. A chat stays a chat.
    pub fn set_mode(&mut self, mode: SessionMode) {
        if self.chat || mode == SessionMode::Chat {
            return;
        }
        self.plan_mode = mode == SessionMode::Plan;
        self.research_mode = mode == SessionMode::Research;
    }

    /// Turns a chat into an ordinary session set up with `nodes`, keeping the chat's own model as
    /// the lead. The provider conversation cannot move to another folder, so it is forgotten; the
    /// next turn then hands the lead the whole transcript.
    pub fn leave_chat(&mut self, mut nodes: Vec<AgentNode>) {
        if let (Some(lead), Some(old)) = (nodes.first_mut(), self.nodes.first()) {
            lead.model = old.model.clone();
            lead.effort = old.effort;
            lead.ultracode = old.ultracode;
        }
        self.nodes = nodes;
        // What a context reset dropped stays dropped.
        let floor = self.memory.context_floor;
        self.memory.clear();
        self.memory.context_floor = floor;
        self.chat = false;
    }

    pub fn new_blank(working_dir: String, branch: String, nodes: Vec<AgentNode>, index: usize) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            title: format!("Session {}", index),
            working_dir,
            branch,
            status: SessionStatus::Idle,
            nodes,
            entries: Vec::new(),
            pending_approval: None,
            diffs: Vec::new(),
            total_tokens: TokenUsage::default(),
            last_turn_context_tokens: 0,
            memory: SessionMemory::default(),
            updated_at: Local::now(),
            plan_mode: false,
            research_mode: false,
            chat: false,
            research: None,
            stopped_by_user: false,
            pending_compact_handoff: None,
            terminal_lines: Vec::new(),
            checklist: Vec::new(),
            active_workers: Vec::new(),
            automation_job_id: None,
            pinned: false,
            archived: false,
            title_locked: false,
            interrupted: Interrupted::No,
            unfinished_workers: Vec::new(),
            parent_id: None,
            children_folded: false,
            side_tasks: Vec::new(),
        }
    }
}

/// Collapses runs of whitespace to single ASCII spaces and stops after `max_chars` Unicode
/// scalar values, matching `text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max_chars)`
/// without allocating the whole collapsed string for long turn bodies.
fn collapse_whitespace_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(text.len().min(max_chars));
    let mut count = 0usize;
    let mut need_space = false;
    for word in text.split_whitespace() {
        if need_space {
            if count >= max_chars {
                break;
            }
            out.push(' ');
            count += 1;
        }
        for ch in word.chars() {
            if count >= max_chars {
                return out;
            }
            out.push(ch);
            count += 1;
        }
        need_space = true;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_max_worker_clamping_holds_invariants() {
        let mut node = AgentNode::new_subagent();
        node.min_workers = 2;
        node.max_workers = 3;

        node.step_min_workers(2);
        assert_eq!((node.min_workers, node.max_workers), (4, 4));
        assert_eq!(node.worker_range_badge().as_deref(), Some("x4"));

        node.step_max_workers(-3);
        assert_eq!((node.min_workers, node.max_workers), (1, 1));
        assert_eq!(node.worker_range_badge(), None);

        node.step_min_workers(-5);
        node.step_max_workers(20);
        assert_eq!((node.min_workers, node.max_workers), (1, 8));
        assert_eq!(node.worker_range_badge().as_deref(), Some("x1-8"));
    }

    #[test]
    fn token_usage_formats_compactly() {
        let mut u = TokenUsage::default();
        assert_eq!(u.compact_label(), None);
        u.add(TokenUsage {
            input_tokens: 420,
            output_tokens: 180,
            cache_read_tokens: 0,
        });
        assert_eq!(u.compact_label().as_deref(), Some("600 tok"));
        u.add(TokenUsage {
            input_tokens: 1200,
            output_tokens: 300,
            cache_read_tokens: 800,
        });
        assert_eq!(u.compact_label().as_deref(), Some("2.1k tok"));
    }

    fn duties_of(setup_id: &str) -> LeadDuties {
        let t = ModelTemplate::builtin_presets().into_iter().find(|t| t.id == setup_id).unwrap();
        LeadDuties::from_stages(&t.nodes[1..])
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn lead_and_worker_setup_leaves_every_job_but_edits_to_the_lead() {
        let d = duties_of("builtin-lead-and-hands");
        assert_eq!(d, LeadDuties { edit: names(&["Worker"]), ..LeadDuties::default() });
        let text = d.render();
        assert!(text.contains("- Code edits: delegate to `Worker`. Do not do it yourself."));
        for job in ["Planning", "Research and codebase surveys", "Reviewing changes", "Live UI and browser checks"] {
            assert!(text.contains(&format!("- {job}: YOURS.")), "{job}");
        }
    }

    #[test]
    fn full_squad_hands_every_job_to_its_specialist() {
        let d = duties_of("builtin-full-squad");
        assert_eq!(d.edit, names(&["Worker"]));
        assert_eq!(d.plan, names(&["Planner"]));
        assert_eq!(d.research, names(&["Scout", "Researcher"]));
        // Second-opinion roles are extra voices, not the owner of planning or review.
        assert_eq!(d.auto_review, names(&["Diff Reviewer"]));
        assert!(d.review.is_empty());
        assert_eq!(d.verify, names(&["Visual Checker", "Browser Verifier"]));
        let text = d.render();
        assert!(!text.contains("YOURS."), "{text}");
        assert!(text.contains("`Diff Reviewer` reviews every change automatically after your turn. Do not review it yourself"));
    }

    #[test]
    fn every_builtin_setup_sorts_its_roles_as_expected() {
        let d = duties_of("builtin-plan-dual-opinion");
        assert_eq!((d.plan, d.research, d.edit), (names(&["Planner"]), names(&["Researcher"]), names(&["Worker"])));
        assert_eq!(d.auto_review, names(&["Diff Reviewer"]));
        assert!(d.verify.is_empty());

        let d = duties_of("builtin-fast-look-do-verify");
        assert!(d.plan.is_empty() && d.lead_reviews());
        assert_eq!(d.research, names(&["Scout"]));
        assert_eq!(d.verify, names(&["Browser Verifier"]));

        let d = duties_of("builtin-gemini-build-claude-check");
        assert!(d.plan.is_empty());
        assert_eq!(d.auto_review, names(&["Diff Reviewer"]));

        let chain = AgentNode::default_chain();
        let d = LeadDuties::from_stages(&chain[1..]);
        assert_eq!((d.edit, d.auto_review), (names(&["Worker"]), names(&["Reviewer"])));
    }

    #[test]
    fn duties_ignore_manual_reviewers_and_substring_lookalikes() {
        let mut manual = AgentNode::default_chain()[2].clone();
        manual.trigger = HandoffTrigger::Manual;
        let mut writer = AgentNode::new_subagent();
        writer.role = "Docs".into();
        writer.brief = "writes explanations and examples".into();
        let mut on_demand = AgentNode::default_chain()[2].clone();
        on_demand.trigger = HandoffTrigger::OnDelegate;
        on_demand.role = "Code Check".into();

        let d = LeadDuties::from_stages([&manual, &writer]);
        assert_eq!(d, LeadDuties { edit: names(&["Docs"]), ..LeadDuties::default() });
        let d = LeadDuties::from_stages([&on_demand]);
        assert_eq!((d.review.clone(), d.auto_review.clone()), (names(&["Code Check"]), vec![]));
        assert!(d.render().contains("- Reviewing changes: delegate to `Code Check`. Do not do it yourself."));
    }

    #[test]
    fn brief_prose_never_changes_a_roles_job() {
        let node = |role: &str, kind: AgentRoleKind, sandbox: SandboxMode, trigger: HandoffTrigger, brief: &str| {
            let mut n = AgentNode::new_subagent();
            (n.role, n.kind, n.sandbox, n.trigger, n.brief) = (role.into(), kind, sandbox, trigger, brief.into());
            n
        };
        use AgentRoleKind::*;
        use HandoffTrigger::*;
        use SandboxMode::*;
        // Words after the brief's label ("implements the plan", "against the plan", "verifies") are prose.
        let coder = node("Coder", Worker, GitWorktree, OnDelegate, "coder: implements the plan step by step");
        let checker = node("Checker", Reviewer, ReadOnly, AutoOnDiff, "checker: verifies the diff against the plan");
        // A research role keeps its job even in a writable sandbox (new subagents default to a worktree).
        let scout = node("Scout", Worker, GitWorktree, OnDelegate, "");
        let d = LeadDuties::from_stages([&coder, &checker, &scout]);
        assert_eq!(d.edit, names(&["Coder"]));
        assert_eq!(d.auto_review, names(&["Checker"]));
        assert_eq!(d.research, names(&["Scout"]));
        assert!(d.plan.is_empty() && d.verify.is_empty());

        // Auto and on-request reviewers are named separately.
        let deep = node("Security Review", Reviewer, ReadOnly, OnDelegate, "");
        let text = LeadDuties::from_stages([&coder, &checker, &deep]).render();
        assert!(text.contains("`Checker` reviews every change automatically"));
        assert!(text.contains("you can also delegate a review to `Security Review`"));
        assert!(!text.contains("`Security Review` reviews every change"));
    }

    #[test]
    fn saved_orchestrator_becomes_project_lead_but_custom_names_stay() {
        let mut old = AgentNode::from_preset(&AgentNode::role_presets()[0]);
        old.role = "Orchestrator".into();
        old.brief = "orchestrator: holds the user context, splits work, commits and deploys".into();
        let back: AgentNode = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!((back.role.as_str(), back.brief.as_str()), (PROJECT_LEAD_ROLE, PROJECT_LEAD_BRIEF));

        old.role = "Chief Orchestrator".into();
        old.brief = "my own words".into();
        let back: AgentNode = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!((back.role.as_str(), back.brief.as_str()), ("Chief Orchestrator", "my own words"));

        let mut w = AgentNode::new_subagent();
        w.brief = "worker: all code implementation in isolated worktrees".into();
        let back: AgentNode = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(back.brief, WORKER_BRIEF);
    }

    #[test]
    fn exposes_decide_think_look_do_check_role_presets_and_setups() {
        let presets = AgentNode::role_presets();
        assert_eq!(presets.len(), 10);
        assert!(presets.iter().any(|p| p.category == RoleCategory::Decide && p.id == "orchestrator"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Think && p.id == "planner"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Think && p.id == "plan-second-opinion"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Look && p.id == "scout"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Look && p.id == "researcher"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Do && p.id == "worker"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Check && p.id == "diff-reviewer"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Check && p.id == "visual-checker"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Check && p.id == "browser-verifier"));
        assert!(presets.iter().any(|p| p.category == RoleCategory::Check && p.id == "bug-second-opinion"));

        let setups = ModelTemplate::builtin_presets();
        assert_eq!(setups.len(), 5);
        assert_eq!(setups[0].nodes.len(), 2);
        assert_eq!(setups[1].nodes.len(), 10);
        assert!(setups[1].nodes.iter().all(|n| !n.brief.is_empty()));
    }

    #[test]
    fn gpt_6_3_astra_is_in_catalog_and_inferred_as_openai() {
        let catalog = ModelSpec::catalog();
        let astra = catalog
            .iter()
            .find(|m| m.cli_model_id == "gpt-6.3-astra")
            .expect("gpt-6.3-astra in catalog");
        assert_eq!(astra.display_name, "GPT-6.3 Astra");
        assert_eq!(astra.pi_model_id, "gpt-6.3-astra");
        assert_eq!(astra.provider, Provider::OpenAI);

        assert_eq!(Provider::infer_from_model_id("gpt-6.3-astra"), Some(Provider::OpenAI));
        assert_eq!(Provider::infer_from_model_id("claude-opus-5-5"), Some(Provider::Anthropic));
        assert_eq!(Provider::infer_from_model_id("gemini-4-neon"), Some(Provider::Google));
        assert_eq!(Provider::infer_from_model_id("my-local-model"), None);
    }

    #[test]
    fn session_deserializes_legacy_json_without_pinned_field() {
        let mut sess = Session::new_blank(
            ".".into(),
            "main".into(),
            AgentNode::default_chain(),
            1,
        );
        sess.title = "Legacy session".into();
        let mut value = serde_json::to_value(&sess).expect("serialize session");
        value
            .as_object_mut()
            .expect("session json object")
            .remove("pinned");
        let raw = serde_json::to_string(&value).expect("serialize legacy json");

        let loaded: Session =
            serde_json::from_str(&raw).expect("legacy session without pinned should deserialize");
        assert!(!loaded.pinned);
        assert_eq!(loaded.title, "Legacy session");

        let mut pinned_sess = loaded;
        pinned_sess.pinned = true;
        let round_tripped: Session =
            serde_json::from_str(&serde_json::to_string(&pinned_sess).unwrap())
                .expect("pinned session should round-trip");
        assert!(round_tripped.pinned);
    }

    #[test]
    fn widened_catalog_includes_claude_haiku_and_older_models_across_providers() {
        let catalog = ModelSpec::catalog();
        // Latest Claude Haiku
        let haiku_5_5 = ModelSpec::resolve_from_catalog("haiku", &catalog)
            .expect("haiku should be in catalog");
        assert_eq!(haiku_5_5.display_name, "Claude Haiku 5.5");
        assert_eq!(haiku_5_5.pi_model_id, "claude-haiku-5-5");
        assert!(haiku_5_5.is_featured());

        // "opus" and "sonnet" are the newest ones; the ones before them are still there, as themselves
        for (alias, id, name) in [("opus", "claude-opus-5-5", "Claude Opus 5.5"), ("sonnet", "claude-sonnet-5-5", "Claude Sonnet 5.5")] {
            assert!(ModelSpec::resolve_from_catalog(alias, &catalog).unwrap().display_name.ends_with("5.6"));
            let old = ModelSpec::resolve_from_catalog(id, &catalog).unwrap();
            assert_eq!((old.cli_model_id.as_str(), old.display_name.as_str(), old.is_featured()), (id, name, false));
        }

        // Older supported models across Anthropic, OpenAI, and Google
        let haiku_4_5 = ModelSpec::resolve_from_catalog("claude-haiku-4-5", &catalog)
            .expect("older claude-haiku-4-5 should be selectable");
        assert_eq!(haiku_4_5.display_name, "Claude Haiku 4.5");
        assert!(!haiku_4_5.is_featured());

        assert!(ModelSpec::resolve_from_catalog("claude-opus-4-6", &catalog).is_some());
        assert!(ModelSpec::resolve_from_catalog("claude-sonnet-4-6", &catalog).is_some());
        assert!(ModelSpec::resolve_from_catalog("gpt-6.1-sol", &catalog).is_some());
        assert!(ModelSpec::resolve_from_catalog("gpt-6-luna", &catalog).is_some());
        assert!(ModelSpec::resolve_from_catalog("gpt-5.6-luna", &catalog).is_some());
        assert!(ModelSpec::resolve_from_catalog("gemini-3.5-flash-lite", &catalog).is_some());
        assert!(ModelSpec::resolve_from_catalog("gemini-2.0-flash", &catalog).is_some());
    }

    #[test]
    fn formats_friendly_names_and_infers_provider_accurately() {
        assert_eq!(ModelSpec::friendly_name_from_id("claude-haiku-4-5"), "Claude Haiku 4.5");
        assert_eq!(ModelSpec::friendly_name_from_id("gpt-6.3-astra"), "GPT-6.3 Astra");
        assert_eq!(ModelSpec::friendly_name_from_id("gemini-2.0-flash"), "Gemini 2.0 Flash");

        assert_eq!(
            ModelSpec::infer_provider("claude-haiku-4-5", Provider::OpenAI),
            Provider::Anthropic
        );
        assert_eq!(
            ModelSpec::infer_provider("gpt-6.3-astra", Provider::Anthropic),
            Provider::OpenAI
        );
        assert_eq!(
            ModelSpec::infer_provider("gemini-2.0-flash", Provider::Anthropic),
            Provider::Google
        );
        assert_eq!(
            ModelSpec::infer_provider("my-custom-endpoint", Provider::Google),
            Provider::Google
        );
    }

    fn sample_snapshot() -> ActiveWorkerSnapshot {
        ActiveWorkerSnapshot {
            task_id: None,
            waits_for: None,
            id: "w".into(),
            index: 0,
            role: "Coder".into(),
            model_name: "m".into(),
            provider: Provider::Anthropic,
            effort_label: "medium".into(),
            sandbox: "workspace-write".into(),
            task: "t".into(),
            status: WorkerRunStatus::Running,
            preview: String::new(),
            full_output: String::new(),
            tokens: TokenUsage::default(),
            duration_ms: 0,
            worktree_path: None,
            folder: None,
            changed_files: Vec::new(),
            expanded: false,
            activity: WorkerActivity::default(),
        }
    }

    #[test]
    fn old_worker_snapshot_json_without_activity_still_loads() {
        let mut v = serde_json::to_value(sample_snapshot()).unwrap();
        v.as_object_mut().unwrap().remove("activity");
        let back: ActiveWorkerSnapshot = serde_json::from_value(v).unwrap();
        assert_eq!(back.activity, WorkerActivity::default());
        assert_eq!(back.activity.phase, WorkerWait::Starting);
    }

    #[test]
    fn worker_activity_round_trips_and_tolerates_partial_json() {
        let mut snap = sample_snapshot();
        snap.activity = WorkerActivity {
            phase: WorkerWait::Tool,
            tool: "bash".into(),
            arg: "cargo test".into(),
            tool_started_ms: 5,
            phase_started_ms: 5,
            started_ms: 1,
            last_event_ms: 6,
            steps: 3,
            model_ms: 10,
            tool_ms: 20,
            recent: vec![WorkerAction {
                tool: "read".into(),
                arg: "a.rs".into(),
                ok: true,
                ms: 7,
            }],
            slowest: Vec::new(),
        };
        let back: ActiveWorkerSnapshot =
            serde_json::from_str(&serde_json::to_string(&snap).unwrap()).unwrap();
        assert_eq!(back.activity, snap.activity);

        let partial: WorkerActivity = serde_json::from_str(r#"{"steps": 2}"#).unwrap();
        assert_eq!(partial.steps, 2);
        assert_eq!(partial.phase, WorkerWait::Starting);
    }

    #[test]
    fn recent_recap_matches_full_scan_and_stops_at_tail() {
        let mut sess = Session::new_blank(String::new(), String::new(), Vec::new(), 1);
        for i in 0..20 {
            sess.entries.push(FlightEntry::Prompt {
                id: format!("p{i}"),
                text: format!("  prompt   {i}\n\twith   extra  spaces   🎉  tail  "),
                timestamp: Local::now(),
                checkpoint: None,
                badge: None,
            });
            sess.entries.push(FlightEntry::SystemNote {
                text: "ignored note".into(),
                is_error: false,
            });
            sess.entries.push(FlightEntry::AgentTurn {
                id: format!("a{i}"),
                role: "Lead".into(),
                kind: AgentRoleKind::Lead,
                model: ModelSpec::opus(),
                effort: EffortLevel::Medium,
                ultracode: false,
                worker_badge: None,
                body: if i % 5 == 0 {
                    "   \n\t ".into()
                } else {
                    format!("reply   {i}   line1\nline2   end")
                },
                duration_label: "1.0s".into(),
                tokens: TokenUsage::default(),
                tokens_per_sec: None,
                tools: Vec::new(),
                streaming: false,
                thinking: false,
                thinking_ms: 0,
                thinking_started_at: None,
                thought_text: String::new(),
                details_expanded: false,
                parsed_segments: Vec::new(),
                parsed_body_len: 0,
            });
        }

        // Compare against naive full-history baseline.
        let mut expected = Vec::new();
        for entry in &sess.entries {
            match entry {
                FlightEntry::Prompt { text, .. } => {
                    let short: String = text
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(18)
                        .collect();
                    if !short.is_empty() {
                        expected.push(format!("- User: {short}"));
                    }
                }
                FlightEntry::AgentTurn { role, body, .. } if !body.trim().is_empty() => {
                    let short: String = body
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(18)
                        .collect();
                    if !short.is_empty() {
                        expected.push(format!("- {role}: {short}"));
                    }
                }
                _ => {}
            }
        }
        let drop_n = expected.len().saturating_sub(6);
        expected.drain(0..drop_n);

        assert_eq!(sess.recent_recap_lines(6, 18), expected);
        assert_eq!(sess.recent_recap(6, 18), expected.join("\n"));
        assert!(sess.recent_recap_lines(0, 18).is_empty());
        assert!(sess.recent_recap_lines(6, 0).is_empty());
    }

    #[test]
    fn split_markdown_code_blocks_handles_plain_and_inline_delegate_identically() {
        let plain = "hello\n```rust\nfn x() {}\n```\nbye";
        assert_eq!(
            split_markdown_code_blocks(plain),
            vec![
                MarkdownSegment::Prose("hello".into()),
                MarkdownSegment::CodeBlock {
                    lang: "rust".into(),
                    code: "fn x() {}".into(),
                },
                MarkdownSegment::Prose("bye".into()),
            ]
        );
        let inline_del = "done.```mu_delegate\n{\"tasks\":[]}\n```";
        assert_eq!(
            split_markdown_code_blocks(inline_del),
            vec![
                MarkdownSegment::Prose("done.".into()),
                MarkdownSegment::CodeBlock {
                    lang: "mu_delegate".into(),
                    code: "{\"tasks\":[]}".into(),
                },
            ]
        );
    }

    #[test]
    fn session_memory_legacy_json_deserializes_with_defaults() {
        let legacy = r#"{
            "pi_session_id": null,
            "claude_session_id": "claude-123",
            "codex_thread_id": null
        }"#;
        let mem: SessionMemory = serde_json::from_str(legacy).expect("legacy memory deserializes");
        assert_eq!(mem.claude_session_id.as_deref(), Some("claude-123"));
        assert_eq!(mem.agy_conversation_id, None);
        assert!(mem.preamble_fingerprints.is_empty());
        assert!(mem.backend_seen_entries.is_empty());
        assert!(mem.last_lead_turn.is_none());
        assert_eq!(mem.context_floor, 0);
        assert_eq!(
            mem.conversation_id_for_backend(LeadBackend::Claude),
            Some("claude-123")
        );
        assert_eq!(
            mem.conversation_key_for_backend(LeadBackend::Claude).as_deref(),
            Some("claude:claude-123")
        );
        assert_eq!(mem.conversation_id_for_backend(LeadBackend::GeminiCli), None);
        assert_eq!(mem.conversation_key_for_backend(LeadBackend::GeminiCli), None);
    }

    #[test]
    fn session_memory_record_shift_clamp_and_clear() {
        let mut mem = SessionMemory::default();
        mem.claude_session_id = Some("c1".into());
        mem.agy_conversation_id = Some("".into());
        assert_eq!(mem.conversation_id_for_backend(LeadBackend::Agy), None);

        // record_lead_turn falls back to stored conversation_id when arg is None
        mem.record_lead_turn(
            LeadBackend::Claude,
            Provider::Anthropic,
            "Claude Opus 4.6".into(),
            "claude-opus-4-6".into(),
            None,
            4,
        );
        assert_eq!(mem.seen_entries_for("claude:c1"), Some(4));
        assert_eq!(
            mem.last_lead_turn.as_ref().and_then(|l| l.conversation_id.as_deref()),
            Some("c1")
        );

        // record_lead_turn uses explicit arg when non-empty
        mem.record_lead_turn(
            LeadBackend::Agy,
            Provider::Google,
            "Gemini 4 Neon".into(),
            "gemini-4-neon".into(),
            Some("a1".into()),
            8,
        );
        assert_eq!(mem.seen_entries_for("agy:a1"), Some(8));
        assert_eq!(mem.last_lead_turn.as_ref().map(|l| l.backend), Some(LeadBackend::Agy));

        // GeminiCli never inserts into backend_seen_entries
        mem.record_lead_turn(
            LeadBackend::GeminiCli,
            Provider::Google,
            "Gemini 2.5 Pro".into(),
            "gemini-2.5-pro".into(),
            Some("g1".into()),
            9,
        );
        assert_eq!(mem.seen_entries_for("gemini:g1"), None);
        assert_eq!(mem.seen_entries_for("gemini_cli:g1"), None);
        assert_eq!(mem.last_lead_turn.as_ref().map(|l| l.backend), Some(LeadBackend::GeminiCli));

        // on_entries_inserted only shifts watermarks strictly > at
        mem.context_floor = 6;
        mem.on_entries_inserted(4, 2);
        assert_eq!(mem.seen_entries_for("claude:c1"), Some(4));
        assert_eq!(mem.seen_entries_for("agy:a1"), Some(10));
        assert_eq!(mem.context_floor, 8);
        assert_eq!(mem.last_lead_turn.as_ref().map(|l| l.entry_watermark), Some(11));

        // no-op when count == 0
        mem.on_entries_inserted(0, 0);
        assert_eq!(mem.seen_entries_for("agy:a1"), Some(10));

        // clamp_watermarks clamps values and clears last_lead_turn if > max_len
        mem.clamp_watermarks(7);
        assert_eq!(mem.seen_entries_for("claude:c1"), Some(4));
        assert_eq!(mem.seen_entries_for("agy:a1"), Some(7));
        assert_eq!(mem.context_floor, 7);
        assert!(mem.last_lead_turn.is_none());

        // clear resets all new fields
        mem.clear();
        assert!(mem.backend_seen_entries.is_empty());
        assert!(mem.last_lead_turn.is_none());
        assert_eq!(mem.context_floor, 0);
        assert!(mem.pi_session_id.is_none());
        assert!(mem.claude_session_id.is_none());
    }
    #[test]
    fn research_moves_from_plan_to_report_and_survives_stops() {
        use ResearchPhase::*;
        let angle = |t: &str| ResearchAngle { title: t.into(), task: format!("task {t}"), role: None };
        let mut r = ResearchState::new("Q");
        assert_eq!(r.next_step(), ResearchStep::Plan(vec![]));
        // No plan came back: the Lead asked something; the answer plans again.
        r.run_ended(false, false);
        assert_eq!(r.phase, NeedsInput);
        assert_eq!(r.next_step(), ResearchStep::Plan(vec![]));
        r.take_plan(ResearchPlan { summary: String::new(), angles: vec![angle("a"), angle("b")] });
        r.run_ended(false, false);
        assert_eq!(r.phase, Ready);
        // A message while the plan waits changes it; stopping that keeps the old plan.
        assert_eq!(r.next_step(), ResearchStep::Plan(r.plan.angles.clone()));
        r.run_ended(true, false);
        assert_eq!(r.phase, Ready);
        // A row with only a name is kept and sent; an empty one is not.
        let mut plan = ResearchPlan { summary: String::new(), angles: vec![angle("a"), ResearchAngle::default()] };
        plan.angles.push(ResearchAngle { title: "Only a name".into(), ..Default::default() });
        plan.tidy();
        assert_eq!(plan.angles.len(), 2);
        assert_eq!(plan.angles[1].task, "Only a name");
        // Start sends the edited plan, exactly.
        r.plan.angles.remove(0);
        r.phase = Starting;
        assert_eq!(r.next_step(), ResearchStep::Run(vec![angle("b")]));
        assert_eq!(r.phase, Running);
        let mut w = ActiveWorkerSnapshot {
            task_id: None,
            waits_for: None,
            id: "n-sub-0-1".into(), index: 0, role: "Researcher".into(), model_name: "M".into(),
            provider: Provider::Google, effort_label: String::new(), sandbox: String::new(),
            task: "task b".into(), status: WorkerRunStatus::Running, preview: String::new(),
            full_output: "xx".into(), tokens: TokenUsage::default(), duration_ms: 5,
            worktree_path: None, changed_files: vec![], expanded: false, activity: Default::default(),
            folder: None,
        };
        r.record_workers(std::slice::from_ref(&w), |t| t.into(), str::len);
        assert_eq!((r.researchers[0].title.as_str(), r.researchers[0].source_count), ("b", 0));
        w.status = WorkerRunStatus::Done;
        r.record_workers(&[w.clone(), w], |t| t.into(), str::len);
        assert_eq!((r.researchers.len(), r.researchers[0].source_count, r.researchers[0].findings.as_str()), (1, 2, "xx"));
        // Without a report a run that ended is a failure, a stop is a stop.
        let mut stopped = r.clone();
        stopped.run_ended(true, false);
        assert_eq!(stopped.phase, Stopped);
        // Not even a stopped run sends anyone out again before Start.
        assert_eq!(stopped.next_step(), ResearchStep::Plan(vec![angle("b")]));
        let mut failed = r.clone();
        failed.run_ended(false, false);
        assert_eq!(failed.phase, Failed);
        r.report = Some(ResearchReport { markdown: "# T".into(), path: None, entries_len: 3, check: None, checking: None });
        r.run_ended(false, false);
        assert_eq!(r.phase, Done);
        // A follow-up keeps the report on screen and cannot send researchers out.
        assert_eq!(r.next_step(), ResearchStep::Answer);
        assert_eq!(r.phase, Done);
        r.run_ended(true, false);
        assert_eq!(r.phase, Done);
        // A check leaves the report alone, and a stopped one says so.
        r.phase = Checking;
        assert_eq!(r.next_step(), ResearchStep::Check { markdown: "# T".into(), path: None });
        r.report.as_mut().unwrap().take_check(SourceCheck { running: true, ..Default::default() });
        // Quitting in the middle counts as a stop too.
        let mut r: ResearchState = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
        r.run_ended(true, false);
        let rep = r.report.as_mut().unwrap();
        assert!(r.phase == Done && rep.checking.is_none());
        assert!(rep.check.as_ref().is_some_and(|c| !c.running && c.problem.is_some()));
        // A result replaces that, and a later attempt that fails keeps the result.
        let claim = ClaimCheck { claim: "c".into(), source: String::new(), verdict: ClaimVerdict::Partly, note: String::new() };
        rep.take_check(SourceCheck { claims: vec![claim], ..Default::default() });
        assert!(rep.check.as_ref().unwrap().problem.is_none());
        rep.take_check(SourceCheck { problem: Some("p".into()), ..Default::default() });
        let kept = rep.check.as_ref().unwrap();
        assert!(kept.claims.len() == 1 && kept.problem.is_some());
        // `/research!`: an edit of the first prompt keeps it, and so does a question from the Lead.
        let mut d = ResearchState { phase: Direct, skip_plan: true, ..ResearchState::new("Q") };
        assert!(d.rewound_to(0));
        assert_eq!(d.next_step(), ResearchStep::Free);
        d.run_ended(false, false);
        assert_eq!(d.phase, NeedsInput);
        assert_eq!(d.next_step(), ResearchStep::Free);
    }

    #[test]
    fn session_modes_are_exclusive_and_old_sessions_load_as_build() {
        let mut s = Session::new_blank("d".into(), "b".into(), Vec::new(), 1);
        assert_eq!(s.mode(), SessionMode::Build);
        for expected in [SessionMode::Plan, SessionMode::Research, SessionMode::Build] {
            s.set_mode(s.mode().next());
            assert_eq!(s.mode(), expected);
            assert!(!(s.plan_mode && s.research_mode));
        }
        s.set_mode(SessionMode::Research);
        let mut v = serde_json::to_value(&s).unwrap();
        assert_eq!(serde_json::from_value::<Session>(v.clone()).unwrap().mode(), SessionMode::Research);
        v.as_object_mut().unwrap().remove("research_mode").unwrap();
        v.as_object_mut().unwrap().remove("chat").unwrap();
        v.as_object_mut().unwrap().remove("research").unwrap();
        assert_eq!(serde_json::from_value::<Session>(v).unwrap().mode(), SessionMode::Build);
    }

    #[test]
    fn a_skill_counts_until_the_conversation_is_cleared() {
        let mut s = Session::new_blank(String::new(), String::new(), Vec::new(), 1);
        let say = |text: &str, badge: Option<&str>| FlightEntry::Prompt {
            id: String::new(),
            text: text.into(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: badge.map(Into::into),
        };
        s.entries.push(say("look at a/b", Some("Queued")));
        assert!(!s.ran_a_skill());
        s.entries.push(say("/review today.docx", Some("Bot")));
        assert!(s.ran_a_skill());
        s.memory.context_floor = s.entries.len();
        assert!(!s.ran_a_skill());
    }

    #[test]
    fn a_chat_stays_a_chat() {
        let mut s = Session::new_blank(String::new(), String::new(), Vec::new(), 1);
        s.set_mode(SessionMode::Chat);
        assert_eq!(s.mode(), SessionMode::Build, "the mode toggle cannot make a chat");
        s.chat = true;
        for mode in [s.mode().next(), SessionMode::Plan, SessionMode::Research, SessionMode::Build] {
            s.set_mode(mode);
            assert_eq!(s.mode(), SessionMode::Chat);
        }
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(serde_json::from_value::<Session>(v).unwrap().mode(), SessionMode::Chat);

        let mut lead = AgentNode::new_subagent();
        lead.model = ModelSpec::gpt_6_2_sol();
        s.nodes = vec![lead.clone()];
        s.memory.claude_session_id = Some("c1".into());
        s.memory.context_floor = 3;
        s.leave_chat(vec![AgentNode::new_subagent(), AgentNode::new_subagent()]);
        assert_eq!(s.mode(), SessionMode::Build);
        assert_eq!(s.nodes.len(), 2);
        assert_eq!(s.nodes[0].model.cli_model_id, lead.model.cli_model_id);
        assert!(s.memory.claude_session_id.is_none());
        assert_eq!(s.memory.context_floor, 3);
    }
}
