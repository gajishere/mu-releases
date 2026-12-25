use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::watch;

use crate::backend::{
    AgentEvent, IdleAction, IdleWatch, MemoryHandle, PoolState, RpcUserCommand, StageClock,
    StageInvocation, StageOutcome, build_cli_command, format_idle_notice, gemini, kill_process_tree,
    policy,
    pool::{BackendPool, BoundedStderr, PiLeadHandle, PiLeadKey},
};
use crate::config::MuConfig;
use crate::model::{
    ActiveWorkerSnapshot, AgentNode, AgentRoleKind, ApprovalRequest, EffortLevel, HandoffTrigger,
    ImageAttachment, Provider, SandboxMode, SessionMemory, TokenUsage, WorkerAction,
    WorkerActivity, WorkerRunStatus, WorkerWait,
};

use crate::backend::pi_google::{self, GoogleRoute, explain_ultra_error, pi_provider_for};

/// True when a stage for a model of `provider` runs on the Google AI Ultra route.
fn stage_on_ultra(provider: Provider, config: &MuConfig) -> bool {
    provider == Provider::Google && config.providers.gemini_route.is_ultra()
}

/// Pi error text, explained when the stage runs on the Google AI Ultra route.
fn ultra_text(ultra: bool, raw: &str) -> String {
    if ultra {
        explain_ultra_error(raw)
    } else {
        raw.to_string()
    }
}

pub fn pi_provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "anthropic",
        // Uses ChatGPT / Codex subscription OAuth provider in Pi 1.8+
        Provider::OpenAI => "openai-codex",
        Provider::Google => "google",
        // Its own program runs it; see `grokBin` in the extension.
        Provider::XAi => "grok",
    }
}

pub fn pi_thinking_level(effort: EffortLevel, ultracode: bool) -> &'static str {
    if ultracode {
        return "max";
    }
    match effort {
        EffortLevel::Low => "low",
        EffortLevel::Medium => "medium",
        EffortLevel::High => "high",
        EffortLevel::XHigh => "xhigh",
        EffortLevel::Max => "max",
    }
}

fn sandbox_bridge_value(mode: SandboxMode) -> &'static str {
    match mode {
        SandboxMode::MainWorkspace => "main",
        SandboxMode::GitWorktree => "worktree",
        SandboxMode::ReadOnly => "read-only",
    }
}

fn trigger_bridge_value(trigger: HandoffTrigger) -> &'static str {
    match trigger {
        HandoffTrigger::Entry => "entry",
        HandoffTrigger::OnDelegate => "on_delegate",
        HandoffTrigger::AutoOnDiff => "auto_on_diff",
        HandoffTrigger::Manual => "manual",
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStageBridge {
    pub id: String,
    pub role: String,
    pub brief: String,
    pub kind: String,
    pub provider: String,
    pub model: String,
    pub display_name: String,
    pub thinking: String,
    pub ultracode: bool,
    pub min_workers: u8,
    pub max_workers: u8,
    pub sandbox: String,
    pub trigger: String,
    /// How to start Grok for this stage, all but the prompt.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub grok_args: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MuBridgeConfig {
    /// `"lead"` for every process mu drives over RPC; the extension itself writes `"worker"` into
    /// the config it hands to children it spawns for `spawn_workers`.
    pub role: String,
    /// Absolute path of the installed extension; children are started with `-e <extension_path>`.
    pub extension_path: String,
    pub working_dir: String,
    pub read_only: bool,
    pub require_shell_approval: bool,
    pub auto_approve_read_only: bool,
    pub bypass_permissions: bool,
    pub protected_globs: Vec<String>,
    /// Informational only: mu's own locations that need a card unless "bypass permissions" is on
    /// (bypass grants full access, mu's own data included). The policy decision is made in Rust
    /// (`policy::decide`) from the live settings, never from these fields.
    pub builtin_protected: Vec<String>,
    pub global_max_workers: u8,
    pub auto_prune_worktrees: bool,
    pub no_context_files: bool,
    pub extra_pi_flags: Vec<String>,
    pub agy_bin: Option<String>,
    pub grok_bin: Option<String>,
    /// The user lets Grok use the pay-per-use key in the environment.
    pub grok_api_key: bool,
    /// Gemini stages run through Pi's `google-ai-ultra` provider. mu-side only: never serialized,
    /// so the bridge config (and its hash) is unchanged for the extension.
    #[serde(skip)]
    pub ultra_route: bool,
    /// Opt-in provider-native Fast mode for OpenAI Codex (`openai-codex` / `openai-codex-responses`).
    /// Omitted when `false` so disabled configs keep identical serialized JSON and warm-pool hash.
    #[serde(skip_serializing_if = "is_false")]
    pub codex_fast_mode: bool,
    pub fastsh_bin: Option<String>,
    pub browser_enabled: bool,
    pub browser_headed: bool,
    pub computer_use_enabled: bool,
    pub live_view_dir: String,
    pub browser_worker_script: Option<String>,
    pub workers: Vec<WorkerStageBridge>,
    /// The lead's "who does what" list (`LeadDuties`), the same text the CLI leads get.
    pub lead_duties: String,
    /// Role for a delegated task that names none: the first code-editing worker.
    pub default_role: Option<String>,
    /// Set by `run_pi_stage` when `StageInvocation::workers` is wired in, enabling non-blocking
    /// `spawn_workers` dispatch through Mu's loopback control bridge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub async_workers_session_id: Option<String>,
}

const FASTSH_CACHE_TTL: Duration = Duration::from_secs(30);
const PI_STDOUT_BUF_CAPACITY: usize = 64 * 1024;

struct CachedFastsh {
    path_env: Option<OsString>,
    local_app_data: Option<OsString>,
    checked_at: Instant,
    bin: Option<String>,
}

fn detect_fastsh_bin_uncached() -> Option<String> {
    if let Ok(p) = which::which("fastsh") {
        if p.is_file() {
            return Some(p.to_string_lossy().to_string());
        }
    }
    #[cfg(windows)]
    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        let candidate = std::path::PathBuf::from(la).join("fastsh").join("fastsh.exe");
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().to_string());
        }
    }
    None
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Auto-detects `fastsh` (`%LOCALAPPDATA%\fastsh\fastsh.exe` or on `PATH`) so Pi stages
/// gain zero-spawn `fastsh_run` / `fastsh_batch` tools automatically whenever installed.
/// Caches the lookup by `(PATH, LOCALAPPDATA)` with a short TTL to avoid repeating hundreds
/// of `PATH` stat syscalls on every Pi turn.
pub fn detect_fastsh_bin() -> Option<String> {
    static CACHE: OnceLock<StdMutex<Option<CachedFastsh>>> = OnceLock::new();
    let path_env = std::env::var_os("PATH");
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let now = Instant::now();
    let mutex = CACHE.get_or_init(|| StdMutex::new(None));
    {
        let guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref() {
            if cached.path_env == path_env
                && cached.local_app_data == local_app_data
                && now.saturating_duration_since(cached.checked_at) < FASTSH_CACHE_TTL
            {
                match cached.bin.as_deref() {
                    Some(p) if Path::new(p).is_file() => return Some(p.to_string()),
                    None => return None,
                    Some(_) => {}
                }
            }
        }
    }
    let bin = detect_fastsh_bin_uncached();
    let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(CachedFastsh {
        path_env,
        local_app_data,
        checked_at: now,
        bin: bin.clone(),
    });
    bin
}

pub fn build_bridge_config(
    session_id: &str,
    working_dir: &Path,
    downstream: &[AgentNode],
    config: &MuConfig,
) -> MuBridgeConfig {
    let route = pi_google::google_route(config);
    let builtin_protected = crate::config::builtin_protected_paths();
    build_bridge_config_with_context(
        session_id,
        working_dir,
        downstream,
        config,
        route,
        &builtin_protected,
    )
}

fn build_bridge_config_with_context(
    session_id: &str,
    working_dir: &Path,
    downstream: &[AgentNode],
    config: &MuConfig,
    route: GoogleRoute,
    builtin_protected: &[PathBuf],
) -> MuBridgeConfig {
    let protected_globs = parse_protected_globs(&config.safety.protected_globs);

    let extra_pi_flags = config
        .providers
        .extra_pi_flags
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    let agy_bin = if route == GoogleRoute::Agy {
        Some(config.providers.gemini_bin.trim().to_string())
    } else {
        None
    };

    let duties = crate::model::LeadDuties::from_stages(downstream.iter());
    let lead_duties = duties.render();
    let default_role = duties.edit.first().cloned();
    let workers = downstream
        .iter()
        .filter(|n| n.is_delegatable())
        .map(|n| {
            let use_agy = n.model.provider == Provider::Google && agy_bin.is_some();
            WorkerStageBridge {
                id: n.id.clone(),
                role: n.role.clone(),
                brief: n.brief.clone(),
                kind: format!("{:?}", n.kind).to_lowercase(),
                provider: if use_agy {
                    "agy".to_string()
                } else {
                    pi_provider_for(n.model.provider, route).to_string()
                },
                model: if use_agy {
                    gemini::resolve_agy_model_id(&n.model.cli_model_id, n.effort, n.ultracode)
                } else {
                    n.model.effective_pi_model().to_string()
                },
                display_name: n.model.display_name.clone(),
                thinking: pi_thinking_level(n.effort, n.ultracode).to_string(),
                ultracode: n.ultracode,
                min_workers: n.min_workers,
                max_workers: n.max_workers,
                sandbox: sandbox_bridge_value(n.sandbox).to_string(),
                trigger: trigger_bridge_value(n.trigger).to_string(),
                grok_args: if n.model.provider == Provider::XAi { super::grok::stage_args(n, &config.safety) } else { vec![] },
            }
        })
        .collect();

    let live_view_dir = crate::automation::live_view_dir(session_id)
        .to_string_lossy()
        .to_string();
    let browser_worker_script = crate::automation::ensure_browser_worker_script()
        .ok()
        .map(|p| p.to_string_lossy().to_string());

    MuBridgeConfig {
        role: "lead".to_string(),
        extension_path: String::new(),
        working_dir: working_dir.to_string_lossy().to_string(),
        read_only: false,
        require_shell_approval: config.safety.require_shell_approval,
        auto_approve_read_only: config.safety.auto_approve_readonly,
        bypass_permissions: config.safety.bypass_permissions,
        protected_globs,
        builtin_protected: builtin_protected
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect(),
        global_max_workers: config.orchestration.global_max_workers,
        auto_prune_worktrees: config.orchestration.auto_prune_worktrees,
        no_context_files: config.providers.pi_no_context_files,
        extra_pi_flags,
        agy_bin,
        grok_bin: downstream.iter().any(|n| n.model.provider == Provider::XAi).then(|| {
            let bin = config.providers.grok_bin.trim();
            crate::provider_catalog::resolve_cli_binary(bin).map_or_else(|| bin.to_string(), |p| p.to_string_lossy().into_owned())
        }),
        grok_api_key: config.providers.grok_api_key,
        // Per-stage: set by `run_pi_stage` for Google nodes only.
        ultra_route: false,
        codex_fast_mode: config.providers.codex_fast_mode,
        fastsh_bin: detect_fastsh_bin(),
        browser_enabled: config.safety.browser_enabled,
        browser_headed: config.safety.browser_headed,
        computer_use_enabled: config.safety.computer_use_enabled,
        live_view_dir,
        browser_worker_script,
        workers,
        lead_duties,
        default_role,
        async_workers_session_id: None,
    }
}

/// Builds minimal, token-efficient Pi 1.8+ RPC CLI arguments for a visual node.
/// Prompts are transmitted over JSONL stdin so interactive `extension_ui_request`
/// approvals and `spawn_workers` parallel delegation work live.
pub fn build_pi_args(
    node: &AgentNode,
    memory: Option<&SessionMemory>,
    pi_sessions_dir: Option<&Path>,
    bridge_extension: Option<&Path>,
    no_context_files: bool,
    extra_flags: &str,
    provider: &str,
) -> Vec<String> {
    let mut args = vec!["--mode".into(), "rpc".into()];

    match (memory, pi_sessions_dir) {
        (Some(mem), Some(dir)) => {
            args.push("--session-dir".into());
            args.push(dir.to_string_lossy().to_string());
            if let Some(existing_id) = &mem.pi_session_id {
                args.push("--session".into());
                args.push(existing_id.clone());
            }
        }
        _ => {
            args.push("--no-session".into());
        }
    }

    args.extend([
        "--provider".into(),
        provider.into(),
        "--model".into(),
        node.model.effective_pi_model().to_string(),
        "--thinking".into(),
        pi_thinking_level(node.effort, node.ultracode).into(),
    ]);

    if node.chat {
        args.extend(crate::chat::pi_args());
        return args;
    }

    if no_context_files {
        args.push("--no-context-files".into());
    }

    if node.sandbox == SandboxMode::ReadOnly {
        args.push("--tools".into());
        args.push("read,grep,find,ls".into());
    }

    if let Some(ext_path) = bridge_extension {
        args.push("-e".into());
        args.push(ext_path.to_string_lossy().to_string());
    }

    if node.ultracode {
        args.push("--append-system-prompt".into());
        args.push(
            "ULTRACODE: verify edge cases, check affected files, and confirm tests before finishing."
                .into(),
        );
    }

    for flag in extra_flags.split_whitespace() {
        args.push(flag.to_string());
    }

    args
}

#[derive(Debug, Clone)]
enum PendingUiKind {
    Confirm,
    Select { allow_option: String },
}

/// `protected_globs` setting (comma / semicolon separated) as a list.
pub fn parse_protected_globs(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Live permission settings of one Pi stage. Built from the stage's own config on every run, so
/// the extension never decides policy from its (possibly stale) bridge config.
#[derive(Debug, Clone)]
pub(crate) struct PiPolicyCtx {
    pub bypass: bool,
    pub require_shell_approval: bool,
    pub auto_approve_readonly: bool,
    pub sandbox: SandboxMode,
    pub protected_globs: Vec<String>,
    pub builtin_protected: Vec<PathBuf>,
    /// Environment used to expand `~` / `$HOME` / UNC admin shares and canonicalise paths.
    pub host: policy::HostEnv,
}

impl PiPolicyCtx {
    #[allow(dead_code)]
    pub fn from_config(config: &MuConfig, sandbox: SandboxMode) -> Self {
        Self::from_config_with_builtin(config, sandbox, crate::config::builtin_protected_paths())
    }

    pub fn from_config_with_builtin(
        config: &MuConfig,
        sandbox: SandboxMode,
        builtin_protected: Vec<PathBuf>,
    ) -> Self {
        Self {
            bypass: config.safety.bypass_permissions,
            require_shell_approval: config.safety.require_shell_approval,
            auto_approve_readonly: config.safety.auto_approve_readonly,
            sandbox,
            protected_globs: parse_protected_globs(&config.safety.protected_globs),
            builtin_protected,
            host: policy::HostEnv::from_process(),
        }
    }

    /// `cwd` is the stage's real working directory (it follows `switch_workspace`); relative
    /// paths of file tools are resolved against it, never against anything the payload says.
    pub(crate) fn env<'a>(&'a self, cwd: &'a Path) -> policy::PolicyEnv<'a> {
        policy::PolicyEnv {
            bypass: self.bypass,
            require_shell_approval: self.require_shell_approval,
            auto_approve_readonly: self.auto_approve_readonly,
            sandbox: self.sandbox,
            protected_globs: &self.protected_globs,
            builtin_protected: &self.builtin_protected,
            cwd: Some(cwd),
            host: &self.host,
        }
    }
}

/// `dir` as an absolute path (a relative one is taken relative to mu's own working directory).
fn absolute_dir(dir: &Path) -> PathBuf {
    if dir.is_absolute() || dir.to_string_lossy().starts_with(['/', '\\']) {
        return dir.to_path_buf();
    }
    std::env::current_dir()
        .map(|c| c.join(dir))
        .unwrap_or_else(|_| dir.to_path_buf())
}

/// Status key and text the extension publishes (`ctx.ui.setStatus`) once it has loaded.
const GUARD_STATUS_KEY: &str = "mu-guard";
const GUARD_READY_TEXT: &str = "mu-guard:ready";

/// Is this `extension_ui_request` the permission extension's "I am loaded" status?
fn is_guard_ready_marker(val: &Value) -> bool {
    val.get("method").and_then(|v| v.as_str()) == Some("setStatus")
        && val
            .get("statusKey")
            .or_else(|| val.get("key"))
            .and_then(|v| v.as_str())
            == Some(GUARD_STATUS_KEY)
        && val
            .get("statusText")
            .or_else(|| val.get("text"))
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.starts_with(GUARD_READY_TEXT))
}

/// Tools whose execution the permission extension must have been asked about first.
fn is_gated_tool_name(name: &str) -> bool {
    matches!(name, "bash" | "write" | "edit" | "fastsh_run" | "fastsh_batch")
}

/// Most distinct deny categories announced per stage.
const MAX_ANNOUNCED_DENIALS: usize = 32;

/// The part of a deny reason that names the kind of refusal, without the model-controlled path or
/// command: everything before the first `(` or `"`, bounded.
fn denial_category(reason: &str) -> String {
    let head = reason.split(['(', '"']).next().unwrap_or(reason).trim();
    head.chars().take(60).collect()
}

/// `true` when this refusal should produce a notice: its category is new and fewer than
/// [`MAX_ANNOUNCED_DENIALS`] categories have been announced in this stage.
pub(crate) fn should_announce_denial(announced: &mut HashSet<String>, reason: &str) -> bool {
    if announced.len() >= MAX_ANNOUNCED_DENIALS {
        return false;
    }
    announced.insert(denial_category(reason))
}

/// Id of the approval card (and key of the approval inbox) for a Pi UI request. Pi's own ids are
/// only unique within one Pi process; parallel Pi stages of a session share one inbox.
fn pi_card_id(node_id: &str, pi_id: &str) -> String {
    format!("{node_id}/{pi_id}")
}

/// Inverse of [`pi_card_id`] for a known node: the raw Pi id, or `None` when `card` is not ours.
fn pi_raw_id_from_card<'a>(node_id: &str, card: &'a str) -> Option<&'a str> {
    card.strip_prefix(node_id)?.strip_prefix('/')
}

#[derive(Debug, Clone)]
struct PendingUiRequest {
    /// Raw Pi id (what the `extension_ui_response` must carry). The card and the inbox use
    /// `pi_card_id(node_id, id)`.
    id: String,
    kind: PendingUiKind,
}

fn format_ui_response(req: &PendingUiRequest, approved: bool, cancelled: bool) -> Value {
    if cancelled {
        return json!({
            "type": "extension_ui_response",
            "id": req.id,
            "cancelled": true,
        });
    }
    match &req.kind {
        PendingUiKind::Confirm => json!({
            "type": "extension_ui_response",
            "id": req.id,
            "confirmed": approved,
        }),
        PendingUiKind::Select { allow_option } => {
            if approved {
                json!({
                    "type": "extension_ui_response",
                    "id": req.id,
                    "value": allow_option,
                })
            } else {
                json!({
                    "type": "extension_ui_response",
                    "id": req.id,
                    "cancelled": true,
                })
            }
        }
    }
}

fn pi_images_json(images: &[ImageAttachment]) -> Vec<Value> {
    images
        .iter()
        .map(|img| {
            json!({
                "type": "image",
                "data": img.base64_data,
                "mimeType": img.mime_type,
            })
        })
        .collect()
}

fn hash_str(s: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

fn build_prompt_command(
    req_id: &str,
    message: &str,
    images: &[ImageAttachment],
    streaming_behavior: Option<&str>,
) -> Value {
    let mut cmd = json!({
        "id": req_id,
        "type": "prompt",
        "message": message,
    });
    if let Some(behavior) = streaming_behavior {
        cmd["streamingBehavior"] = json!(behavior);
    }
    if !images.is_empty() {
        cmd["images"] = Value::Array(pi_images_json(images));
    }
    cmd
}

async fn write_rpc_line<W: AsyncWrite + Unpin>(stdin: &mut W, payload: &Value) -> Result<()> {
    let mut line = serde_json::to_string(payload)?;
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await?;
    Ok(())
}

#[derive(Debug)]
enum WarmRpcWait {
    Response(Value),
    Cancelled,
    Failed,
}

async fn await_rpc_response<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    expected_id: &str,
    timeout: Duration,
    cancel_rx: &mut watch::Receiver<bool>,
) -> WarmRpcWait {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut raw_line = Vec::with_capacity(1024);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return WarmRpcWait::Failed;
        }
        raw_line.clear();
        tokio::select! {
            biased;
            _ = crate::backend::wait_cancelled(cancel_rx) => {
                return WarmRpcWait::Cancelled;
            }
            res = tokio::time::timeout(remaining, reader.read_until(b'\n', &mut raw_line)) => {
                match res {
                    Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return WarmRpcWait::Failed,
                    Ok(Ok(_)) => {
                        let line_str = String::from_utf8_lossy(&raw_line);
                        let trimmed = line_str.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                            if val.get("type").and_then(|v| v.as_str()) == Some("response")
                                && val.get("id").and_then(|v| v.as_str()) == Some(expected_id)
                            {
                                return WarmRpcWait::Response(val);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum WarmPrepareResult {
    Ready(String),
    Cancelled,
    Failed,
}

#[allow(clippy::too_many_arguments)]
async fn prepare_warm_stream<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin>(
    stdin: &mut W,
    reader: &mut R,
    active_provider: &mut String,
    active_model: &mut String,
    active_thinking: &mut String,
    next_req_id: &mut u64,
    target_provider: &str,
    target_model: &str,
    target_thinking: &str,
    prompt: &str,
    images: &[ImageAttachment],
    cancel_rx: &mut watch::Receiver<bool>,
) -> WarmPrepareResult {
    if *cancel_rx.borrow() {
        return WarmPrepareResult::Cancelled;
    }

    if active_provider.as_str() != target_provider || active_model.as_str() != target_model {
        *next_req_id += 1;
        let req_id = format!("mu-set-model-{}", *next_req_id);
        let payload = json!({
            "id": req_id,
            "type": "set_model",
            "provider": target_provider,
            "modelId": target_model,
        });
        if write_rpc_line(stdin, &payload).await.is_err() {
            return WarmPrepareResult::Failed;
        }
        match await_rpc_response(reader, &req_id, Duration::from_secs(4), cancel_rx).await {
            WarmRpcWait::Cancelled => return WarmPrepareResult::Cancelled,
            WarmRpcWait::Failed => return WarmPrepareResult::Failed,
            WarmRpcWait::Response(resp) => {
                if resp.get("success").and_then(|v| v.as_bool()) != Some(true) {
                    return WarmPrepareResult::Failed;
                }
                *active_provider = target_provider.to_string();
                *active_model = target_model.to_string();
            }
        }
    }

    if active_thinking.as_str() != target_thinking {
        *next_req_id += 1;
        let req_id = format!("mu-set-thinking-{}", *next_req_id);
        let payload = json!({
            "id": req_id,
            "type": "set_thinking_level",
            "level": target_thinking,
        });
        if write_rpc_line(stdin, &payload).await.is_err() {
            return WarmPrepareResult::Failed;
        }
        match await_rpc_response(reader, &req_id, Duration::from_secs(4), cancel_rx).await {
            WarmRpcWait::Cancelled => return WarmPrepareResult::Cancelled,
            WarmRpcWait::Failed => return WarmPrepareResult::Failed,
            WarmRpcWait::Response(resp) => {
                if resp.get("success").and_then(|v| v.as_bool()) != Some(true) {
                    return WarmPrepareResult::Failed;
                }
                *active_thinking = target_thinking.to_string();
            }
        }
    }

    *next_req_id += 1;
    let prompt_req_id = format!("mu-prompt-{}", *next_req_id);
    let prompt_cmd = build_prompt_command(&prompt_req_id, prompt, images, None);
    if write_rpc_line(stdin, &prompt_cmd).await.is_err() {
        return WarmPrepareResult::Failed;
    }

    WarmPrepareResult::Ready(prompt_req_id)
}

fn extract_user_message_text(val: &Value) -> Option<&str> {
    let content = val.pointer("/message/content")?;
    if let Some(s) = content.as_str() {
        return Some(s);
    }
    if let Some(arr) = content.as_array() {
        for item in arr {
            if item.get("type").and_then(|v| v.as_str()) == Some("text") {
                if let Some(t) = item.get("text").and_then(|v| v.as_str()) {
                    return Some(t);
                }
            }
        }
    }
    None
}

fn pop_matching_mid_cmd(
    pending: &mut VecDeque<(String, bool, RpcUserCommand)>,
    val: &Value,
) -> Option<(String, bool, RpcUserCommand)> {
    if let Some(text) = extract_user_message_text(val) {
        if let Some(pos) = pending.iter().position(|(_, _, cmd)| match cmd {
            RpcUserCommand::Steer { message, .. } | RpcUserCommand::FollowUp { message, .. } => {
                message.as_str() == text
            }
            RpcUserCommand::CancelWorker { .. } => false,
        }) {
            return pending.remove(pos);
        }
    }
    pending.pop_front()
}

async fn clear_and_drain_pending_mid_cmds<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin>(
    stdin: &mut W,
    reader: &mut R,
    next_req_id: &mut u64,
    pending_mid_cmds: &mut VecDeque<(String, bool, RpcUserCommand)>,
    unconsumed_commands: &mut Vec<RpcUserCommand>,
    handle_healthy: &mut bool,
) {
    *next_req_id += 1;
    let clear_id = format!("mu-clear-{}", *next_req_id);
    if write_rpc_line(stdin, &json!({"id": clear_id, "type": "clear_queue"}))
        .await
        .is_err()
    {
        *handle_healthy = false;
    } else {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
        let mut buf = Vec::with_capacity(512);
        loop {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                *handle_healthy = false;
                break;
            }
            buf.clear();
            match tokio::time::timeout(rem, reader.read_until(b'\n', &mut buf)).await {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => {
                    *handle_healthy = false;
                    break;
                }
                Ok(Ok(_)) => {
                    let line_str = String::from_utf8_lossy(&buf);
                    let trimmed = line_str.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                        let etype = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        if etype == "agent_start" {
                            // Pi started executing a queued turn right after agent_settled;
                            // mark unhealthy so we do not park a live streaming process.
                            *handle_healthy = false;
                        } else if etype == "response"
                            && val.get("id").and_then(|v| v.as_str()) == Some(clear_id.as_str())
                        {
                            if !val.get("success").and_then(|v| v.as_bool()).unwrap_or(false) {
                                *handle_healthy = false;
                            }
                            break;
                        }
                    }
                }
            }
        }
    }
    while let Some((_, _, cmd)) = pending_mid_cmds.pop_front() {
        unconsumed_commands.push(cmd);
    }
}

async fn teardown_pi_process(
    mut child: tokio::process::Child,
    pid: Option<u32>,
    stdin: tokio::process::ChildStdin,
    pool: Option<&BackendPool>,
    wait_ms: u64,
) -> Option<std::process::ExitStatus> {
    drop(stdin);
    let status = match tokio::time::timeout(Duration::from_millis(wait_ms), child.wait()).await {
        Ok(Ok(st)) => Some(st),
        Ok(Err(_)) | Err(_) => {
            kill_process_tree(&mut child).await;
            None
        }
    };
    if let Some(pool) = pool {
        pool.unregister_pid(pid);
    }
    status
}

struct LivePiSession {
    child: tokio::process::Child,
    pid: Option<u32>,
    stdin: tokio::process::ChildStdin,
    reader: BufReader<tokio::process::ChildStdout>,
    stderr: BoundedStderr,
    pi_session_id: Option<String>,
    active_provider: String,
    active_model: String,
    active_thinking: String,
    working_dir: PathBuf,
    next_req_id: u64,
    state_req_id: Option<String>,
    prompt_req_id: String,
    /// When the process was spawned (cold sessions only; timing only).
    spawned_at: Option<Instant>,
}

struct RpcLoopOutcome {
    active_node_id: String,
    unconsumed_commands: Vec<RpcUserCommand>,
    was_cancelled: bool,
    settled_cleanly: bool,
    handle_healthy: bool,
    /// First line read from Pi's stdout inside the loop, i.e. after the prompt was dispatched
    /// (timing only).
    first_line_at: Option<Instant>,
    /// First `TextDelta` emitted from the loop (timing only).
    first_text_at: Option<Instant>,
    /// The loop ended (EOF, exit) with no settle, no cancel, no idle timeout and nothing shown
    /// to the user: the caller must say why, or the turn would vanish silently.
    ended_silently: bool,
}

/// `dir` in a form comparable across spellings: separators, trailing slash, `\\?\` prefix and
/// (on Windows) case. Canonicalised first when `canonical` is set.
fn normalize_dir_for_compare(dir: &Path, canonical: bool) -> String {
    let resolved = if canonical {
        std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
    } else {
        dir.to_path_buf()
    };
    let mut s = resolved.to_string_lossy().replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if cfg!(windows) {
        s = s.to_lowercase();
    }
    s
}

/// Do two working directories name the same folder? Canonicalises when both exist.
pub(crate) fn same_working_dir(a: &Path, b: &Path) -> bool {
    let canonical = a.exists() && b.exists();
    normalize_dir_for_compare(a, canonical) == normalize_dir_for_compare(b, canonical)
}

/// The `cwd` Pi recorded in the header (first line) of the JSONL for session `sid` under
/// `sessions_dir`. `None` when there is no such file or its header cannot be read.
fn pi_session_recorded_cwd(sessions_dir: &Path, sid: &str) -> Option<PathBuf> {
    if sid.is_empty() {
        return None;
    }
    for entry in std::fs::read_dir(sessions_dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".jsonl") || !name.contains(sid) {
            continue;
        }
        let Ok(file) = std::fs::File::open(entry.path()) else {
            continue;
        };
        let mut first = String::new();
        if std::io::BufRead::read_line(&mut std::io::BufReader::new(file), &mut first).is_err() {
            continue;
        }
        let Ok(header) = serde_json::from_str::<Value>(first.trim()) else {
            continue;
        };
        if header.get("id").and_then(|v| v.as_str()).is_some_and(|id| id != sid) {
            continue;
        }
        if let Some(cwd) = header.get("cwd").and_then(|v| v.as_str()).filter(|c| !c.is_empty()) {
            return Some(PathBuf::from(cwd));
        }
    }
    None
}

/// Can Pi resume session `sid` from `working_dir`? Pi refuses (prompts, then aborts with exit 0)
/// when the session was recorded in another folder, so anything but a proven match says no.
pub(crate) fn pi_session_resumable(sessions_dir: &Path, sid: &str, working_dir: &Path) -> bool {
    pi_session_recorded_cwd(sessions_dir, sid)
        .is_some_and(|recorded| same_working_dir(&recorded, working_dir))
}

/// True when `memory` holds a Pi session that cannot be resumed from `working_dir` (so the next
/// Pi turn starts a fresh session and needs the full preamble again).
pub(crate) fn pi_resume_is_stale(memory: &SessionMemory, working_dir: &Path) -> bool {
    match memory.pi_session_id.as_deref().filter(|s| !s.is_empty()) {
        Some(sid) => !pi_session_resumable(&MuConfig::pi_sessions_dir(), sid, working_dir),
        None => false,
    }
}

/// Prompt for a fresh Pi session that replaces one which could not be resumed: the same recap
/// framing the Antigravity reset path uses, or the bare prompt when there is nothing to recap.
pub(crate) fn pi_fresh_session_prompt(prompt: &str, recap: Option<&str>) -> String {
    match recap.map(str::trim).filter(|s| !s.is_empty()) {
        Some(recap) => format!(
            "[Recent conversation recap after provider session reset:]\n{recap}\n\n{prompt}"
        ),
        None => prompt.to_string(),
    }
}

fn pi_folder_changed_notice(has_recap: bool) -> String {
    if has_recap {
        "Project folder changed since this Pi session started; continuing in a new Pi session with a recap.".to_string()
    } else {
        "Project folder changed since this Pi session started; continuing in a new Pi session.".to_string()
    }
}

/// Error for a Pi process that ended without settling and without showing anything.
fn pi_silent_exit_message(status: Option<&str>, stderr: &str, ultra: bool) -> String {
    let base = if stderr.contains("Session found in different project") {
        "Pi could not resume this chat's session because it was started in a different project folder. Send the message again to continue in a new Pi session.".to_string()
    } else {
        match status {
            Some(st) => format!("Pi exited (status {st}) before producing any output"),
            None => "Pi exited before producing any output".to_string(),
        }
    };
    let msg = if stderr.is_empty() {
        base
    } else {
        format!("{base}: {stderr}")
    };
    ultra_text(ultra, &msg)
}

#[allow(clippy::too_many_arguments)]
async fn spawn_cold_pi_session(
    inv: &StageInvocation<'_>,
    bin: &str,
    bridge_ext: Option<&Path>,
    cfg_json: Option<&str>,
    existing_sid: Option<&str>,
    target_provider: &str,
    target_model: &str,
    target_thinking: &str,
    prompt: &str,
    computer_env: &[(String, String)],
) -> Result<LivePiSession> {
    let mut cmd = build_cli_command(bin);
    cmd.envs(computer_env.iter().map(|(k, v)| (k, v)));

    // `existing_sid == None` while the memory still names a Pi session means "do not resume it":
    // hide the id from the arguments so Pi starts a new session (see `pi_session_resumable`).
    let cleared_memory;
    let memory = match inv.memory {
        Some(m) if existing_sid.is_none() && m.pi_session_id.is_some() => {
            cleared_memory = SessionMemory {
                pi_session_id: None,
                ..m.clone()
            };
            Some(&cleared_memory)
        }
        other => other,
    };

    let pi_dir = if memory.is_some() {
        let dir = MuConfig::pi_sessions_dir();
        let _ = std::fs::create_dir_all(&dir);
        Some(dir)
    } else {
        None
    };

    let args = build_pi_args(
        inv.node,
        memory,
        pi_dir.as_deref(),
        bridge_ext,
        inv.config.providers.pi_no_context_files,
        &inv.config.providers.extra_pi_flags,
        target_provider,
    );

    cmd.current_dir(inv.working_dir)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(json_str) = cfg_json {
        cmd.env("MU_BRIDGE_CONFIG", json_str);
    }

    let mut child = cmd.spawn().with_context(|| {
        if target_provider == pi_google::ULTRA_PROVIDER {
            format!(
                "Pi CLI (`{}`) was not found. Install or update Pi (`npm i -g @earendil-works/pi-coding-agent`), or switch \"Gemini models run through\" back to agy in Settings.",
                bin
            )
        } else {
            format!(
                "Pi CLI (`{}`) was not found. Install with `npm i -g @earendil-works/pi-coding-agent` or switch Engine to Native CLIs in Settings -> Providers & CLIs.",
                bin
            )
        }
    })?;
    let spawned_at = Instant::now();

    let pid = child.id();
    if let Some(ref pool) = inv.pool {
        pool.register_pid(pid);
    }

    let Some(mut stdin) = child.stdin.take() else {
        kill_process_tree(&mut child).await;
        if let Some(ref pool) = inv.pool {
            pool.unregister_pid(pid);
        }
        anyhow::bail!("Missing stdin for Pi RPC");
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = teardown_pi_process(child, pid, stdin, inv.pool.as_deref(), 1200).await;
        anyhow::bail!("Missing stdout from Pi RPC");
    };
    let stderr = BoundedStderr::spawn(child.stderr.take());

    let mut next_req_id: u64 = 1;
    let state_req_id = format!("mu-state-{next_req_id}");
    next_req_id += 1;
    let prompt_req_id = format!("mu-prompt-{next_req_id}");

    // Pipeline get_state (binds sessionId for multi-turn memory) + initial prompt in one write/flush.
    let state_cmd = json!({"id": state_req_id, "type": "get_state"});
    let prompt_cmd = build_prompt_command(&prompt_req_id, prompt, inv.images, None);
    let mut initial_batch = serde_json::to_string(&state_cmd)?;
    initial_batch.push('\n');
    initial_batch.push_str(&serde_json::to_string(&prompt_cmd)?);
    initial_batch.push('\n');
    let write_res: std::io::Result<()> = async {
        stdin.write_all(initial_batch.as_bytes()).await?;
        stdin.flush().await
    }
    .await;
    if let Err(err) = write_res {
        let _ = teardown_pi_process(child, pid, stdin, inv.pool.as_deref(), 1200).await;
        let err_tail = stderr.snapshot();
        return Err(err).with_context(|| {
            if err_tail.is_empty() {
                "Failed writing initial Pi RPC commands".to_string()
            } else {
                format!("Failed writing initial Pi RPC commands: {err_tail}")
            }
        });
    }

    Ok(LivePiSession {
        child,
        pid,
        stdin,
        reader: BufReader::with_capacity(PI_STDOUT_BUF_CAPACITY, stdout),
        stderr,
        pi_session_id: existing_sid.map(str::to_string),
        active_provider: target_provider.to_string(),
        active_model: target_model.to_string(),
        active_thinking: target_thinking.to_string(),
        working_dir: inv.working_dir.to_path_buf(),
        next_req_id,
        state_req_id: Some(state_req_id),
        prompt_req_id,
        spawned_at: Some(spawned_at),
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_pi_rpc_loop<W: AsyncWrite + Unpin, R: AsyncBufRead + Unpin>(
    stdin: &mut W,
    reader: &mut R,
    session_id: &str,
    base_node: &AgentNode,
    persist_memory: bool,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
    mut approval_inbox: Option<&crate::backend::ApprovalInbox>,
    mut rpc_cmd_rx: Option<&mut tokio::sync::mpsc::UnboundedReceiver<RpcUserCommand>>,
    cancel_rx: &mut watch::Receiver<bool>,
    state_req_id: Option<&str>,
    prompt_req_id: &str,
    next_req_id: &mut u64,
    pi_session_id: &mut Option<String>,
    handle_working_dir: &mut PathBuf,
    lead_key: &mut Option<PiLeadKey>,
    bridge_cfg: &mut MuBridgeConfig,
    policy_ctx: &PiPolicyCtx,
    mut idle: IdleWatch,
) -> RpcLoopOutcome {
    // Holds a partially read line across loop iterations: `read_until` is not cancel-safe, so
    // when another select arm wins the bytes already read live here until the line completes.
    let mut raw_line: Vec<u8> = Vec::with_capacity(4096);
    // `message_end` error held back until we know no automatic retry follows: (node id, message).
    let mut deferred_error: Option<(String, String)> = None;
    let mut pending_ui: Vec<PendingUiRequest> = Vec::new();
    // Deny categories already announced this stage (one notice per category, at most
    // `MAX_ANNOUNCED_DENIALS`, see `should_announce_denial`).
    let mut announced_denials: HashSet<String> = HashSet::new();
    // The mu permission extension has proven it is loaded: its ready marker or a `mu:policy`
    // confirm arrived. Until then a gated tool that finishes successfully means Pi is running
    // ungated (the extension failed to load), and the stage is aborted.
    let mut guard_seen = false;
    let mut pending_mid_cmds: VecDeque<(String, bool, RpcUserCommand)> = VecDeque::new();
    let mut unconsumed_commands: Vec<RpcUserCommand> = Vec::new();

    let mut active_node_id = base_node.id.clone();
    let mut active_turn_started = Instant::now();
    let mut initial_user_msg_seen = false;
    let mut mid_turn_seq: usize = 0;
    let mut worker_stream = WorkerStreamState::default();
    // toolCallId -> lead node the tool started on (removed on end).
    let mut lead_tool_nodes: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    // Cached absolute stage directory for policy checks (updated only on `switch_workspace`).
    let mut stage_dir = absolute_dir(handle_working_dir.as_path());

    let mut was_cancelled = false;
    let mut settled_cleanly = false;
    let mut handle_healthy = true;
    let mut idle_timed_out = false;
    let mut first_line_at: Option<Instant> = None;
    let mut first_text_at: Option<Instant> = None;
    // Set once the user could have seen anything from this stage (text, tool/turn events or an
    // error). A stage that ends without it, uncancelled and unsettled, must still report why.
    let mut produced_output = false;

    loop {
        // Waiting on a human (pending approval / UI dialog) is never idle; resuming restarts the clock.
        idle.pause(!pending_ui.is_empty());
        tokio::select! {
            biased;
            _ = crate::backend::wait_cancelled(cancel_rx) => {
                was_cancelled = true;
                handle_healthy = false;
                for req in pending_ui.drain(..) {
                    let _ = tokio::time::timeout(
                        Duration::from_millis(200),
                        write_rpc_line(stdin, &format_ui_response(&req, false, true)),
                    )
                    .await;
                }
                let _ = tokio::time::timeout(
                    Duration::from_millis(200),
                    write_rpc_line(stdin, &json!({"id": "mu-abort", "type": "abort"})),
                )
                .await;
                break;
            }
            user_cmd = async {
                match rpc_cmd_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(uc) = user_cmd else {
                    rpc_cmd_rx = None;
                    continue;
                };
                match uc {
                    RpcUserCommand::Steer { message, images } => {
                        let original_cmd = RpcUserCommand::Steer {
                            message: message.clone(),
                            images: images.clone(),
                        };
                        // CRITICAL DEADLOCK FIX: unblock any waiting extension UI dialog before steering.
                        if !pending_ui.is_empty() {
                            for req in pending_ui.drain(..) {
                                if write_rpc_line(stdin, &format_ui_response(&req, false, true))
                                    .await
                                    .is_err()
                                {
                                    handle_healthy = false;
                                }
                            }
                        }
                        *next_req_id += 1;
                        let req_id = format!("mu-steer-{}", *next_req_id);
                        let payload = build_prompt_command(&req_id, &message, &images, Some("steer"));
                        if handle_healthy && write_rpc_line(stdin, &payload).await.is_ok() {
                            pending_mid_cmds.push_back((req_id, false, original_cmd));
                        } else {
                            handle_healthy = false;
                            while let Some((_, _, prev)) = pending_mid_cmds.pop_front() {
                                unconsumed_commands.push(prev);
                            }
                            unconsumed_commands.push(original_cmd);
                            break;
                        }
                    }
                    RpcUserCommand::FollowUp { message, images } => {
                        let original_cmd = RpcUserCommand::FollowUp {
                            message: message.clone(),
                            images: images.clone(),
                        };
                        *next_req_id += 1;
                        let req_id = format!("mu-fu-{}", *next_req_id);
                        let payload = build_prompt_command(&req_id, &message, &images, Some("followUp"));
                        if handle_healthy && write_rpc_line(stdin, &payload).await.is_ok() {
                            pending_mid_cmds.push_back((req_id, true, original_cmd));
                        } else {
                            handle_healthy = false;
                            while let Some((_, _, prev)) = pending_mid_cmds.pop_front() {
                                unconsumed_commands.push(prev);
                            }
                            unconsumed_commands.push(original_cmd);
                            break;
                        }
                    }
                    RpcUserCommand::CancelWorker { .. } => {
                        continue;
                    }
                }
            }
            decision = async {
                // Only poll the shared inbox while we actually have UI requests pending, so other
                // stages (agy/Gemini) sharing it are never blocked or starved by this Pi run.
                match approval_inbox {
                    Some(inbox) if !pending_ui.is_empty() => {
                        inbox
                            .next_matching(|id| {
                                id.is_empty()
                                    || pi_raw_id_from_card(&base_node.id, id)
                                        .is_some_and(|raw| pending_ui.iter().any(|r| r.id == raw))
                            })
                            .await
                    }
                    _ => std::future::pending().await,
                }
            } => {
                let Some(dec) = decision else {
                    // Channel closed: no decision can ever arrive, so deny whatever is pending
                    // instead of leaving Pi's dialogs blocked forever.
                    approval_inbox = None;
                    for req in pending_ui.drain(..) {
                        let cancelled = matches!(req.kind, PendingUiKind::Select { .. });
                        if write_rpc_line(stdin, &format_ui_response(&req, false, cancelled))
                            .await
                            .is_err()
                        {
                            handle_healthy = false;
                        }
                    }
                    continue;
                };
                let match_idx = if dec.request_id.is_empty() {
                    (!pending_ui.is_empty()).then_some(0)
                } else {
                    pi_raw_id_from_card(&base_node.id, &dec.request_id)
                        .and_then(|raw| pending_ui.iter().position(|r| r.id == raw))
                };
                if let Some(idx) = match_idx {
                    let req = pending_ui.remove(idx);
                    if write_rpc_line(stdin, &format_ui_response(&req, dec.approved, false))
                        .await
                        .is_err()
                    {
                        handle_healthy = false;
                    }
                }
            }
            action = idle.wait() => {
                match action {
                    IdleAction::Notice(silent) => {
                        let _ = tx.send(AgentEvent::SystemNotice {
                            session_id: session_id.to_string(),
                            text: format_idle_notice(&base_node.role, silent),
                            is_error: false,
                        });
                    }
                    IdleAction::HardTimeout(silent) => {
                        handle_healthy = false;
                        idle_timed_out = true;
                        let _ = tx.send(AgentEvent::StageError {
                            session_id: session_id.to_string(),
                            node_id: active_node_id.clone(),
                            message: crate::backend::format_idle_timeout(silent),
                        });
                        break;
                    }
                }
            }
            read_res = reader.read_until(b'\n', &mut raw_line) => {
                let n = match read_res {
                    Ok(n) => n,
                    Err(e) => {
                        handle_healthy = false;
                        produced_output = true;
                        let _ = tx.send(AgentEvent::StageError {
                            session_id: session_id.to_string(),
                            node_id: active_node_id.clone(),
                            message: format!("Failed reading Pi RPC output: {e}"),
                        });
                        break;
                    }
                };
                if n == 0 {
                    handle_healthy = false;
                    break;
                }
                idle.touch();
                first_line_at.get_or_insert_with(Instant::now);
                // Parse directly from the borrowed line buffer (zero-copy for valid UTF-8 and
                // zero-DOM for high-frequency `message_update` deltas and heavy tool-roundtrip /
                // lifecycle lines whose payloads can span megabytes), then reset `raw_line` before
                // any `.await`.
                let parsed_line = {
                    let line = String::from_utf8_lossy(&raw_line);
                    parse_pi_rpc_line_for_loop(line.trim(), initial_user_msg_seen)
                };
                if raw_line.capacity() > 256 * 1024 {
                    raw_line = Vec::with_capacity(4096);
                } else {
                    raw_line.clear();
                }

                let val = match parsed_line {
                    ParsedPiRpcLine::Empty | ParsedPiRpcLine::Ignored => continue,
                    ParsedPiRpcLine::MessageUpdate(ev) => {
                        match ev {
                            PiMessageUpdateEvent::Thinking { delta } => {
                                let _ = tx.send(AgentEvent::ThinkingState {
                                    session_id: session_id.to_string(),
                                    node_id: active_node_id.clone(),
                                    active: true,
                                    delta,
                                });
                            }
                            PiMessageUpdateEvent::TextDelta(delta) => {
                                produced_output = true;
                                first_text_at.get_or_insert_with(Instant::now);
                                let _ = tx.send(AgentEvent::TextDelta {
                                    session_id: session_id.to_string(),
                                    node_id: active_node_id.clone(),
                                    delta,
                                });
                            }
                            PiMessageUpdateEvent::Other => {}
                        }
                        continue;
                    }
                    ParsedPiRpcLine::PlainText(trimmed) => {
                        produced_output = true;
                        first_text_at.get_or_insert_with(Instant::now);
                        let _ = tx.send(AgentEvent::TextDelta {
                            session_id: session_id.to_string(),
                            node_id: active_node_id.clone(),
                            delta: format!("{trimmed}\n"),
                        });
                        continue;
                    }
                    ParsedPiRpcLine::Json(val) => val,
                };

                let etype = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                // Handshake chatter (state reply, extension status, turn start) proves nothing
                // about the turn itself; anything else means Pi really started working.
                if !matches!(
                    etype,
                    "response" | "extension_ui_request" | "agent_start" | "turn_start"
                ) {
                    produced_output = true;
                }
                match etype {
                    "response" => {
                        let req_id = val.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let success = val.get("success").and_then(|v| v.as_bool()).unwrap_or(false);
                        if state_req_id == Some(req_id) {
                            if success {
                                if let Some(sid) = val
                                    .get("data")
                                    .and_then(|d| d.get("sessionId"))
                                    .and_then(|s| s.as_str())
                                {
                                    if !sid.is_empty() {
                                        *pi_session_id = Some(sid.to_string());
                                        if persist_memory {
                                            let _ = tx.send(AgentEvent::MemoryBound {
                                                session_id: session_id.to_string(),
                                                handle: MemoryHandle::Pi(sid.to_string()),
                                            });
                                        }
                                    }
                                }
                            }
                        } else if req_id == prompt_req_id {
                            if !success {
                                handle_healthy = false;
                                produced_output = true;
                                let err = val
                                    .get("error")
                                    .and_then(|e| e.as_str())
                                    .unwrap_or("Pi RPC prompt rejected");
                                let _ = tx.send(AgentEvent::StageError {
                                    session_id: session_id.to_string(),
                                    node_id: active_node_id.clone(),
                                    message: ultra_text(bridge_cfg.ultra_route, err),
                                });
                                break;
                            }
                            if val
                                .pointer("/data/disposition")
                                .and_then(|s| s.as_str())
                                == Some("handled")
                            {
                                if !pending_mid_cmds.is_empty() {
                                    clear_and_drain_pending_mid_cmds(
                                        stdin,
                                        reader,
                                        next_req_id,
                                        &mut pending_mid_cmds,
                                        &mut unconsumed_commands,
                                        &mut handle_healthy,
                                    )
                                    .await;
                                }
                                settled_cleanly = true;
                                break;
                            }
                        } else if let Some(pos) =
                            pending_mid_cmds.iter().position(|(id, _, _)| id.as_str() == req_id)
                        {
                            if !success {
                                if let Some((_, _, original_cmd)) = pending_mid_cmds.remove(pos) {
                                    unconsumed_commands.push(original_cmd);
                                }
                            } else if val
                                .pointer("/data/disposition")
                                .and_then(|s| s.as_str())
                                == Some("handled")
                            {
                                if let Some((_, is_followup, _)) = pending_mid_cmds.remove(pos) {
                                    if is_followup {
                                        let _ = tx.send(AgentEvent::QueueConsumed {
                                            session_id: session_id.to_string(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                    "message_start"
                        if val.pointer("/message/role").and_then(|v| v.as_str()) == Some("user") =>
                    {
                        if !initial_user_msg_seen {
                            initial_user_msg_seen = true;
                        } else if let Some((_, is_followup, _)) =
                            pop_matching_mid_cmd(&mut pending_mid_cmds, &val)
                        {
                            split_lead_turn(
                                tx,
                                session_id,
                                base_node,
                                &mut deferred_error,
                                &mut active_node_id,
                                &mut active_turn_started,
                                &mut mid_turn_seq,
                                is_followup,
                            );
                        }
                    }
                    "extension_ui_request" => {
                        let req_id = val
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let method = val.get("method").and_then(|v| v.as_str()).unwrap_or("");
                        if is_guard_ready_marker(&val) {
                            guard_seen = true;
                        }
                        match method {
                            "confirm" => {
                                let title = val
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Approve action")
                                    .to_string();
                                let message = val
                                    .get("message")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let req = PendingUiRequest {
                                    id: req_id.clone(),
                                    kind: PendingUiKind::Confirm,
                                };
                                if title == policy::POLICY_TITLE {
                                    // A policy confirm proves the permission extension is loaded.
                                    guard_seen = true;
                                    // The extension forwards every gated tool call here; Rust is
                                    // the only place that decides.
                                    let wire = policy::parse_policy_request(&title, &message);
                                    // Relative paths resolve against the cached ABSOLUTE stage directory.
                                    let decision = wire.as_ref().map(|w| {
                                        policy::decide_wire(&policy_ctx.env(stage_dir.as_path()), w)
                                    });
                                    let origin = wire
                                        .as_ref()
                                        .map(|w| w.worker_label.clone())
                                        .unwrap_or_default();
                                    let mut answer: Option<bool> = None;
                                    match (decision, wire.as_ref()) {
                                        (Some(policy::Decision::Allow), _) => answer = Some(true),
                                        (Some(policy::Decision::Deny { reason }), _) => {
                                            if should_announce_denial(&mut announced_denials, &reason) {
                                                let text = if origin.is_empty() {
                                                    reason
                                                } else {
                                                    format!("{origin}: {reason}")
                                                };
                                                let _ = tx.send(AgentEvent::SystemNotice {
                                                    session_id: session_id.to_string(),
                                                    text,
                                                    is_error: false,
                                                });
                                            }
                                            answer = Some(false);
                                        }
                                        (Some(policy::Decision::Ask { title, dangerous }), Some(w)) => {
                                            if approval_inbox.is_some() {
                                                pending_ui.push(req.clone());
                                                let _ = tx.send(AgentEvent::ApprovalNeeded {
                                                    session_id: session_id.to_string(),
                                                    request: ApprovalRequest {
                                                        id: pi_card_id(&base_node.id, &req_id),
                                                        title,
                                                        command: policy::wire_card_text(w),
                                                        dangerous,
                                                        origin,
                                                    },
                                                });
                                            } else {
                                                answer = Some(false);
                                            }
                                        }
                                        // Malformed payload (or an impossible Ask without a request).
                                        _ => answer = Some(false),
                                    }
                                    if let Some(ok) = answer {
                                        if write_rpc_line(stdin, &format_ui_response(&req, ok, false))
                                            .await
                                            .is_err()
                                        {
                                            handle_healthy = false;
                                        }
                                    }
                                    continue;
                                }
                                let dangerous = title.to_ascii_lowercase().contains("dangerous")
                                    || title.to_ascii_lowercase().contains("protected");
                                if approval_inbox.is_some() {
                                    pending_ui.push(req);
                                    let _ = tx.send(AgentEvent::ApprovalNeeded {
                                        session_id: session_id.to_string(),
                                        request: ApprovalRequest {
                                            id: pi_card_id(&base_node.id, &req_id),
                                            title,
                                            command: message,
                                            dangerous, origin: String::new(),
                                        },
                                    });
                                } else if write_rpc_line(
                                    stdin,
                                    &format_ui_response(&req, false, false),
                                )
                                .await
                                .is_err()
                                {
                                    handle_healthy = false;
                                }
                            }
                            "select" => {
                                let title = val
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Confirm action")
                                    .to_string();
                                let options: Vec<String> = val
                                    .get("options")
                                    .and_then(|o| o.as_array())
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|v| v.as_str().map(String::from))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                let allow_option = options
                                    .iter()
                                    .find(|o| {
                                        let l = o.to_ascii_lowercase();
                                        l == "allow" || l == "yes" || l == "approve"
                                    })
                                    .or_else(|| options.first())
                                    .cloned()
                                    .unwrap_or_else(|| "Allow".into());
                                let req = PendingUiRequest {
                                    id: req_id.clone(),
                                    kind: PendingUiKind::Select { allow_option },
                                };
                                if approval_inbox.is_some() {
                                    pending_ui.push(req);
                                    let _ = tx.send(AgentEvent::ApprovalNeeded {
                                        session_id: session_id.to_string(),
                                        request: ApprovalRequest {
                                            id: pi_card_id(&base_node.id, &req_id),
                                            title: "Confirm action".into(),
                                            command: title,
                                            dangerous: true, origin: String::new(),
                                        },
                                    });
                                } else if write_rpc_line(
                                    stdin,
                                    &format_ui_response(&req, false, true),
                                )
                                .await
                                .is_err()
                                {
                                    handle_healthy = false;
                                }
                            }
                            "input" | "editor" => {
                                // Cancel non-approval text dialogs so Pi never blocks waiting for TUI input
                                if write_rpc_line(
                                    stdin,
                                    &json!({"type": "extension_ui_response", "id": req_id, "cancelled": true}),
                                )
                                .await
                                .is_err()
                                {
                                    handle_healthy = false;
                                }
                            }
                            "notify" => {
                                let ntype = val
                                    .get("notifyType")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("info");
                                if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
                                    if ntype == "error" {
                                        produced_output = true;
                                        let _ = tx.send(AgentEvent::StageError {
                                            session_id: session_id.to_string(),
                                            node_id: active_node_id.clone(),
                                            message: ultra_text(bridge_cfg.ultra_route, msg),
                                        });
                                    } else if ntype == "warning" {
                                        let _ = tx.send(AgentEvent::ToolActivity {
                                            session_id: session_id.to_string(),
                                            node_id: active_node_id.clone(),
                                            verb: "Guard".into(),
                                            target: msg.to_string(),
                                            preview: Vec::new(),
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    // A gated tool finished successfully although the permission extension never
                    // announced itself nor asked a single `mu:policy` question: it did not load
                    // and Pi is running ungated. Stop the stage rather than let it continue.
                    //
                    // Known limit: this fires at the END of the first gated tool, so that one call
                    // has already run. Aborting at `tool_execution_start` instead is not safe: Pi
                    // may emit that event before it runs the extension's `tool_call` hook (so the
                    // question would not have been asked yet), and `guard_seen` is per turn while
                    // the ready marker is published once per Pi process (a reused process sends no
                    // marker on later turns), so a start-time check could abort healthy stages.
                    "tool_execution_end"
                        if !guard_seen
                            && val.get("isError").and_then(|v| v.as_bool()) != Some(true)
                            && is_gated_tool_name(
                                val.get("toolName").and_then(|v| v.as_str()).unwrap_or(""),
                            ) =>
                    {
                        handle_healthy = false;
                        let _ = tx.send(AgentEvent::StageError {
                            session_id: session_id.to_string(),
                            node_id: active_node_id.clone(),
                            message: "Stopped: Pi ran a tool without mu's permission extension (it did not load), so tool calls are not being checked. Restart the session; check that the Pi CLI supports extensions (`-e`).".to_string(),
                        });
                        let _ = tokio::time::timeout(
                            Duration::from_millis(200),
                            write_rpc_line(stdin, &json!({"id": "mu-abort", "type": "abort"})),
                        )
                        .await;
                        break;
                    }
                    "agent_settled" => {
                        if !pending_mid_cmds.is_empty() {
                            clear_and_drain_pending_mid_cmds(
                                stdin,
                                reader,
                                next_req_id,
                                &mut pending_mid_cmds,
                                &mut unconsumed_commands,
                                &mut handle_healthy,
                            )
                            .await;
                        }
                        settled_cleanly = true;
                        break;
                    }
                    _ => {
                        // A retry is coming: the held error is transient. A failed retry run
                        // surfaces the error it ended with.
                        if etype == "auto_retry_start" {
                            deferred_error = None;
                        } else if etype == "auto_retry_end"
                            && val.get("success").and_then(|v| v.as_bool()) == Some(false)
                        {
                            let (node_id, message) = deferred_error.take().unwrap_or_else(|| {
                                (active_node_id.clone(), pi_retry_final_error(&val))
                            });
                            let _ = tx.send(AgentEvent::StageError {
                                session_id: session_id.to_string(),
                                node_id,
                                message: ultra_text(bridge_cfg.ultra_route, &message),
                            });
                        }
                        // A tool's rows stay on the lead node it started on, even when a
                        // wave-triggered split moved the active node before it ended.
                        let call_id = val.get("toolCallId").and_then(|v| v.as_str()).unwrap_or("");
                        let tool_node_id: String = match etype {
                            "tool_execution_start" => {
                                if !call_id.is_empty() {
                                    lead_tool_nodes
                                        .insert(call_id.to_string(), active_node_id.clone());
                                }
                                active_node_id.clone()
                            }
                            "tool_execution_update" => lead_tool_nodes
                                .get(call_id)
                                .cloned()
                                .unwrap_or_else(|| active_node_id.clone()),
                            "tool_execution_end" => lead_tool_nodes
                                .remove(call_id)
                                .unwrap_or_else(|| active_node_id.clone()),
                            _ => active_node_id.clone(),
                        };
                        let meta = parse_pi_json_with_meta(
                            &val,
                            session_id,
                            &tool_node_id,
                            persist_memory,
                            tx,
                        );
                        if matches!(
                            etype,
                            "tool_execution_start" | "tool_execution_update" | "tool_execution_end"
                        ) && val.get("toolName").and_then(|v| v.as_str()) == Some("spawn_workers")
                        {
                            // Runs after the lead's own "Workers" row events (sent on the
                            // lead node the call started on by the parser above).
                            let mut out: Vec<AgentEvent> = Vec::new();
                            let mut split = false;
                            match etype {
                                "tool_execution_start" => worker_stream.begin_wave(
                                    call_id,
                                    &tool_node_id,
                                    session_id,
                                    &mut out,
                                ),
                                "tool_execution_update" => {
                                    if let Some(d) = val.pointer("/partialResult/details") {
                                        worker_stream.on_details(
                                            call_id,
                                            d,
                                            base_node,
                                            session_id,
                                            &mut out,
                                        );
                                    }
                                }
                                _ => {
                                    let end_details = if val
                                        .pointer("/result/details/background")
                                        .and_then(|v| v.as_bool())
                                        == Some(true)
                                    {
                                        None
                                    } else {
                                        val.pointer("/result/details")
                                    };
                                    split = worker_stream.end_wave(
                                        call_id,
                                        end_details,
                                        base_node,
                                        session_id,
                                        &mut out,
                                    );
                                }
                            }
                            for ev in out {
                                let _ = tx.send(ev);
                            }
                            if split {
                                split_lead_turn(
                                    tx,
                                    session_id,
                                    base_node,
                                    &mut deferred_error,
                                    &mut active_node_id,
                                    &mut active_turn_started,
                                    &mut mid_turn_seq,
                                    false,
                                );
                            }
                        }
                        if meta.emitted_text {
                            first_text_at.get_or_insert_with(Instant::now);
                        }
                        if let Some(message) = meta.deferred_error {
                            deferred_error = Some((active_node_id.clone(), message));
                        }
                        if let Some(sid) = meta.pi_session_id {
                            *pi_session_id = Some(sid);
                        }
                        if let Some(ws) = meta.workspace_switched {
                            let ws_path = PathBuf::from(&ws);
                            stage_dir = absolute_dir(ws_path.as_path());
                            *handle_working_dir = ws_path.clone();
                            if let Some(key) = lead_key.as_mut() {
                                key.working_dir = ws_path;
                                bridge_cfg.working_dir = ws;
                                if let Ok(updated_json) = serde_json::to_string(bridge_cfg) {
                                    key.bridge_cfg_hash = hash_str(&updated_json);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Any worker bubble still open would stream forever: only StageFinished clears it.
    {
        let mut out: Vec<AgentEvent> = Vec::new();
        worker_stream.close_all(session_id, &mut out);
        for ev in out {
            let _ = tx.send(ev);
        }
    }

    // An error that was held back for a retry that never came (settled / exited / cancelled).
    // After a hard idle timeout the timeout error already ended the stage: drop the held one.
    if let Some((node_id, message)) = deferred_error.take() {
        if !idle_timed_out {
            let _ = tx.send(AgentEvent::StageError {
                session_id: session_id.to_string(),
                node_id,
                message: ultra_text(bridge_cfg.ultra_route, &message),
            });
        }
    }

    if !was_cancelled && !*cancel_rx.borrow() {
        while let Some((_, _, cmd)) = pending_mid_cmds.pop_front() {
            unconsumed_commands.push(cmd);
        }
    }

    RpcLoopOutcome {
        active_node_id,
        unconsumed_commands,
        was_cancelled,
        settled_cleanly,
        handle_healthy,
        first_line_at,
        first_text_at,
        ended_silently: !settled_cleanly
            && !was_cancelled
            && !*cancel_rx.borrow()
            && !idle_timed_out
            && !produced_output,
    }
}

/// Turns a failed extension install into a stage error instead of an ungated Pi.
fn require_bridge_extension(installed: Result<PathBuf>) -> Result<PathBuf> {
    installed.context(
        "Mu could not install its Pi permission extension (mu-bridge.ts), so Pi was not started: without it \
         shell and file tools would run ungated. Check that the Mu config folder is writable",
    )
}

pub async fn run_pi_stage(mut inv: StageInvocation<'_>) -> Result<StageOutcome> {
    let mut clock = StageClock::new();
    let bin = inv.config.providers.pi_bin.trim().to_string();
    // Google AI Ultra: fail early with a clear message, never fall back to agy.
    let on_ultra = stage_on_ultra(inv.node.model.provider, inv.config);
    if on_ultra {
        if let Err(message) = pi_google::ultra_preflight(&bin).await {
            let _ = inv.tx.send(AgentEvent::StageError {
                session_id: inv.session_id.to_string(),
                node_id: inv.node.id.clone(),
                message,
            });
            return Ok(StageOutcome::default());
        }
    }
    // Never start Pi without the extension: it carries the permission gate (every shell/file tool
    // call is forwarded to `policy::decide`) as well as the tools mu relies on (checklist,
    // workspace switch, workers, browser), so Pi without it is both unsafe and broken.
    let bridge_ext = require_bridge_extension(MuConfig::ensure_pi_bridge_extension())?;
    let google_route = pi_google::google_route(inv.config);
    let builtin_protected = crate::config::builtin_protected_paths();
    let mut bridge_cfg = build_bridge_config_with_context(
        inv.session_id,
        inv.working_dir,
        inv.downstream_nodes,
        inv.config,
        google_route,
        &builtin_protected,
    );
    bridge_cfg.read_only = inv.node.sandbox == SandboxMode::ReadOnly;
    bridge_cfg.ultra_route = on_ultra;
    bridge_cfg.extension_path = bridge_ext.to_string_lossy().to_string();
    bridge_cfg.async_workers_session_id = inv.workers.as_ref().map(|_| inv.session_id.to_string());
    // A lead on another provider can still delegate to Gemini workers on the Ultra route: check
    // once, and if Pi cannot serve them say so without stopping the lead.
    if !on_ultra && bridge_cfg.workers.iter().any(|w| w.provider == pi_google::ULTRA_PROVIDER) {
        if let Err(message) = pi_google::ultra_preflight(&bin).await {
            let _ = inv.tx.send(AgentEvent::SystemNotice {
                session_id: inv.session_id.to_string(),
                text: format!("Gemini workers will not start: {message}"),
                is_error: false,
            });
        }
    }
    let policy_ctx =
        PiPolicyCtx::from_config_with_builtin(inv.config, inv.node.sandbox, builtin_protected);
    // Without its config the extension has nothing to forward with, so a serialisation failure is an error.
    let cfg_json = serde_json::to_string(&bridge_cfg)
        .context("Could not serialise the Mu bridge configuration for Pi")?;
    let bridge_cfg_hash = hash_str(&cfg_json);

    let target_provider = pi_provider_for(
        inv.node.model.provider,
        if inv.node.model.provider == Provider::Google {
            google_route
        } else {
            GoogleRoute::PiApiKey
        },
    );
    let target_model = inv.node.model.effective_pi_model();
    let target_thinking = pi_thinking_level(inv.node.effort, inv.node.ultracode);

    let persist_memory = inv.memory.is_some();
    let existing_sid = inv
        .memory
        .and_then(|m| m.pi_session_id.as_deref())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut lead_key = if inv.pool.is_some() && persist_memory {
        Some(PiLeadKey {
            bin: bin.clone(),
            working_dir: inv.working_dir.to_path_buf(),
            read_only: inv.node.sandbox == SandboxMode::ReadOnly,
            no_context_files: inv.config.providers.pi_no_context_files,
            ultracode: inv.node.ultracode,
            bridge_cfg_hash,
            extra_flags: inv.config.providers.extra_pi_flags.trim().to_string(),
        })
    } else {
        None
    };

    // Computer use: the extension starts Mu's gated server from these variables. A warm lead
    // keeps its process (and token) across turns; each turn binds the token again.
    let computer_use = super::computer_use::for_stage(
        &inv,
        lead_key.is_some().then(|| super::computer_use::pooled_token(&format!("pi-lead:{}", inv.session_id))),
        None,
    );
    let computer_env: Vec<(String, String)> = computer_use
        .as_ref()
        .map(|cu| {
            let mut env = cu.env.clone();
            env.push(("MU_CUA_NODE".into(), cu.command.clone()));
            env.push(("MU_CUA_PROXY".into(), cu.args.first().cloned().unwrap_or_default()));
            env
        })
        .unwrap_or_default();

    let mut checkout_gen: u64 = 0;
    let mut live_session: Option<LivePiSession> = None;

    if let (Some(pool), Some(key)) = (inv.pool.as_ref(), lead_key.as_ref()) {
        let (gen_now, reused) = pool.checkout_pi_lead(inv.session_id, key, existing_sid.as_deref());
        checkout_gen = gen_now;
        if let Some(mut handle) = reused {
            match prepare_warm_stream(
                &mut handle.stdin,
                &mut handle.stdout,
                &mut handle.active_provider,
                &mut handle.active_model,
                &mut handle.active_thinking,
                &mut handle.next_req_id,
                target_provider,
                target_model,
                target_thinking,
                inv.prompt,
                inv.images,
                &mut inv.cancel_rx,
            )
            .await
            {
                WarmPrepareResult::Ready(prompt_req_id) => {
                    live_session = Some(LivePiSession {
                        child: handle.child,
                        pid: handle.pid,
                        stdin: handle.stdin,
                        reader: handle.stdout,
                        stderr: handle.stderr,
                        pi_session_id: handle.pi_session_id,
                        active_provider: handle.active_provider,
                        active_model: handle.active_model,
                        active_thinking: handle.active_thinking,
                        working_dir: handle.working_dir,
                        next_req_id: handle.next_req_id,
                        state_req_id: None,
                        prompt_req_id,
                        spawned_at: None,
                    });
                }
                WarmPrepareResult::Cancelled => {
                    let _ = teardown_pi_process(
                        handle.child,
                        handle.pid,
                        handle.stdin,
                        Some(pool.as_ref()),
                        1200,
                    )
                    .await;
                    return Ok(StageOutcome::default());
                }
                WarmPrepareResult::Failed => {
                    let _ = teardown_pi_process(
                        handle.child,
                        handle.pid,
                        handle.stdin,
                        Some(pool.as_ref()),
                        1200,
                    )
                    .await;
                }
            }
        }
    }

    let pool_state = pi_pool_state(live_session.is_some(), lead_key.is_some());
    let mut handshake_ms: Option<u64> = None;
    let mut live = match live_session {
        Some(s) => s,
        None => {
            if *inv.cancel_rx.borrow() {
                return Ok(StageOutcome::default());
            }
            let cold_t0 = Instant::now();
            // Pi only resumes a session from the folder it was started in. After the project
            // folder changed (or the file is gone) start a fresh Pi session here instead and
            // hand the lead the recent-conversation recap, as after any other session reset.
            let mut resume_sid = existing_sid.clone();
            let mut cold_prompt = inv.prompt.to_string();
            if let Some(sid) = existing_sid.as_deref() {
                if !pi_session_resumable(&MuConfig::pi_sessions_dir(), sid, inv.working_dir) {
                    resume_sid = None;
                    let has_recap = inv.recent_recap.is_some_and(|r| !r.trim().is_empty());
                    cold_prompt = pi_fresh_session_prompt(inv.prompt, inv.recent_recap);
                    let _ = inv.tx.send(AgentEvent::SystemNotice {
                        session_id: inv.session_id.to_string(),
                        text: pi_folder_changed_notice(has_recap),
                        is_error: false,
                    });
                }
            }
            let cold = spawn_cold_pi_session(
                &inv,
                &bin,
                Some(bridge_ext.as_path()),
                Some(cfg_json.as_str()),
                resume_sid.as_deref(),
                target_provider,
                target_model,
                target_thinking,
                &cold_prompt,
                &computer_env,
            )
            .await?;
            if pool_state == PoolState::Cold {
                handshake_ms = Some(cold_t0.elapsed().as_millis() as u64);
            }
            cold
        }
    };

    let session_id = inv.session_id.to_string();
    let mut rpc_cmd_guard = match inv.rpc_cmd_rx.as_ref() {
        Some(arc) => Some(arc.lock().await),
        None => None,
    };

    let outcome = run_pi_rpc_loop(
        &mut live.stdin,
        &mut live.reader,
        &session_id,
        inv.node,
        persist_memory,
        &inv.tx,
        inv.approval_rx.as_deref(),
        rpc_cmd_guard.as_deref_mut(),
        &mut inv.cancel_rx,
        live.state_req_id.as_deref(),
        &live.prompt_req_id,
        &mut live.next_req_id,
        &mut live.pi_session_id,
        &mut live.working_dir,
        &mut lead_key,
        &mut bridge_cfg,
        &policy_ctx,
        IdleWatch::from_config(inv.config).held_by(computer_use.as_ref().map(|cu| cu.gate.waiting())),
    )
    .await;

    drop(rpc_cmd_guard);

    if let Some(t) = live.spawned_at {
        clock.mark_spawned_at(t);
    }
    if let Some(t) = outcome.first_line_at {
        clock.mark_line_at(t);
    }
    if let Some(t) = outcome.first_text_at {
        clock.mark_text_at(t);
    }
    let timing = clock.finish(pool_state, handshake_ms, (None, None));

    if outcome.settled_cleanly
        && !outcome.was_cancelled
        && !*inv.cancel_rx.borrow()
        && outcome.handle_healthy
        && persist_memory
    {
        if let (Some(pool), Some(lead_key)) = (inv.pool.as_ref(), lead_key) {
            let handle = PiLeadHandle {
                child: live.child,
                pid: live.pid,
                stdin: live.stdin,
                stdout: live.reader,
                stderr: live.stderr,
                pi_session_id: live.pi_session_id,
                active_provider: live.active_provider,
                active_model: live.active_model,
                active_thinking: live.active_thinking,
                working_dir: live.working_dir,
                next_req_id: live.next_req_id,
                last_used_at: Instant::now(),
            };
            pool.checkin_pi_lead(&session_id, checkout_gen, lead_key, handle);
            return Ok(StageOutcome {
                final_node_id: if outcome.active_node_id != inv.node.id {
                    Some(outcome.active_node_id)
                } else {
                    None
                },
                unconsumed_commands: outcome.unconsumed_commands,
                timing: Some(timing),
            });
        }
    }

    let status = teardown_pi_process(
        live.child,
        live.pid,
        live.stdin,
        inv.pool.as_deref(),
        1200,
    )
    .await;

    if outcome.ended_silently && !*inv.cancel_rx.borrow() {
        // Pi ended (even with exit 0) before showing anything: never swallow the turn. Give the
        // stderr reader a moment to drain what Pi printed on its way out.
        for _ in 0..6 {
            tokio::task::yield_now().await;
            if !live.stderr.snapshot().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let status_text = status.map(|s| s.to_string());
        let msg = pi_silent_exit_message(
            status_text.as_deref(),
            &live.stderr.snapshot(),
            bridge_cfg.ultra_route,
        );
        let _ = inv.tx.send(AgentEvent::StageError {
            session_id,
            node_id: outcome.active_node_id.clone(),
            message: msg,
        });
    } else if let Some(status) = status {
        if !status.success() && !outcome.was_cancelled && !*inv.cancel_rx.borrow() {
            tokio::task::yield_now().await;
            let stderr_text = live.stderr.snapshot();
            let msg = if stderr_text.is_empty() {
                format!("Pi CLI exited with status {}", status)
            } else {
                format!("Pi CLI exited with status {}: {}", status, stderr_text)
            };
            let msg = ultra_text(bridge_cfg.ultra_route, &msg);
            let _ = inv.tx.send(AgentEvent::StageError {
                session_id,
                node_id: outcome.active_node_id.clone(),
                message: msg,
            });
        }
    }

    Ok(StageOutcome {
        final_node_id: if outcome.active_node_id != inv.node.id {
            Some(outcome.active_node_id)
        } else {
            None
        },
        unconsumed_commands: outcome.unconsumed_commands,
        timing: Some(timing),
    })
}

/// Pool classification for a Pi stage: a reused live session is `Warm`; otherwise a fresh spawn
/// is `Cold` when the Lead is pooled (a lead key exists) and `NotPooled` when it is not.
fn pi_pool_state(reused_live: bool, has_lead_key: bool) -> PoolState {
    if reused_live {
        PoolState::Warm
    } else if has_lead_key {
        PoolState::Cold
    } else {
        PoolState::NotPooled
    }
}

fn extract_summary_lines(details: &Value) -> Vec<String> {
    details
        .get("summaryLines")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn extract_worker_snapshots(details: &Value) -> Vec<ActiveWorkerSnapshot> {
    let Some(arr) = details.get("workers").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .map(|(idx, w)| {
            let role = w
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or("Worker")
                .to_string();
            let model_name = w
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let prov_str = w.get("provider").and_then(|v| v.as_str()).unwrap_or("");
            let provider = if prov_str.contains("google") || prov_str.contains("agy") {
                Provider::Google
            } else if prov_str == "grok" {
                Provider::XAi
            } else if prov_str.contains("openai") {
                Provider::OpenAI
            } else if prov_str.contains("anthropic") || prov_str.contains("claude") {
                Provider::Anthropic
            } else {
                // No (or an unknown) provider name: go by the model, not by a Claude default.
                crate::model::ModelSpec::resolve_from_catalog(&model_name, &crate::model::ModelSpec::catalog())
                    .map(|m| m.provider)
                    .unwrap_or_else(|| crate::model::ModelSpec::infer_provider(&model_name, Provider::Anthropic))
            };
            let status = match w.get("status").and_then(|v| v.as_str()).unwrap_or("running") {
                "done" => WorkerRunStatus::Done,
                "failed" | "aborted" => WorkerRunStatus::Failed,
                "pending" | "queued" => WorkerRunStatus::Queued,
                _ => WorkerRunStatus::Running,
            };
            let usage = w.get("usage");
            let tokens = TokenUsage {
                input_tokens: usage
                    .and_then(|u| u.get("input"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                output_tokens: usage
                    .and_then(|u| u.get("output"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                cache_read_tokens: usage
                    .and_then(|u| u.get("cacheRead"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            };
            ActiveWorkerSnapshot {
                task_id: None,
                waits_for: None,
                id: format!("pi-w-{idx}"),
                index: idx,
                role,
                model_name,
                provider,
                effort_label: w
                    .get("effort")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                sandbox: w
                    .get("sandbox")
                    .and_then(|v| v.as_str())
                    .unwrap_or("worktree")
                    .to_string(),
                task: w
                    .get("task")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                status,
                preview: w
                    .get("preview")
                    .and_then(|v| v.as_str())
                    .unwrap_or(if status == WorkerRunStatus::Running {
                        "Running…"
                    } else {
                        ""
                    })
                    .to_string(),
                full_output: w
                    .get("output")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                tokens,
                duration_ms: w.get("durationMs").and_then(|v| v.as_u64()).unwrap_or(0),
                folder: None,
                worktree_path: w
                    .get("worktreePath")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(String::from),
                changed_files: w
                    .get("changedFiles")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
                expanded: false,
                activity: parse_worker_activity(w.get("activity")),
            }
        })
        .collect()
}

/// Strip control characters (including ESC) and collapse whitespace into single spaces, then cap
/// at `max` chars (not bytes), ending in "…" when cut. Worker text is model-controlled: display only.
fn sanitize_line(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let mut collapsed = String::new();
    let mut pending_space = false;
    for c in s.chars().take(max.saturating_mul(8).saturating_add(64)) {
        if c.is_control() || c.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !collapsed.is_empty() {
            collapsed.push(' ');
        }
        pending_space = false;
        collapsed.push(c);
    }
    if collapsed.chars().count() <= max {
        return collapsed;
    }
    let mut cut: String = collapsed.chars().take(max - 1).collect();
    let trimmed = cut.trim_end().len();
    cut.truncate(trimmed);
    cut.push('…');
    cut
}

const WORKER_STREAM_TEXT_MAX: usize = 4000;
const WORKER_STREAM_THINK_MAX: usize = 2000;
const WORKER_STREAM_TOOLS_MAX: usize = 12;

/// One delegated worker's own transcript bubble.
struct WorkerBubble {
    node_id: String,
    last_seq: u64,
    started: Instant,
    finished: bool,
}

/// Turns the `spawn_workers` progress (`details.workers[].stream`) of the current delegation wave
/// into events addressed to one transcript node per worker. Pure: pushes events into a sink so
/// it is testable without a process. Emits nothing when no worker ever carries `stream`
/// (old extension).
#[derive(Default)]
struct WorkerStreamState {
    /// Monotonic wave counter (wave numbers feed the bubble node ids).
    wave_seq: usize,
    /// Open `spawn_workers` calls by `toolCallId` (`""` when the event carries none).
    waves: std::collections::HashMap<String, Wave>,
    /// A wave that opened bubbles has ended since the last lead split.
    opened_since_split: bool,
}

/// State of one running `spawn_workers` call.
#[derive(Default)]
struct Wave {
    number: usize,
    lead_id: String,
    streaming: bool,
    bubbles: std::collections::HashMap<usize, WorkerBubble>,
}

impl Wave {
    fn close(&mut self, session_id: &str, out: &mut Vec<AgentEvent>) {
        let mut idxs: Vec<usize> = self.bubbles.keys().copied().collect();
        idxs.sort_unstable();
        for idx in idxs {
            if let Some(b) = self.bubbles.get_mut(&idx) {
                if !b.finished {
                    b.finished = true;
                    out.push(AgentEvent::StageFinished {
                        session_id: session_id.to_string(),
                        stage_index: 0,
                        node_id: b.node_id.clone(),
                        duration_ms: b.started.elapsed().as_millis() as u64,
                    });
                }
            }
        }
    }
}

fn cap_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn effort_from_label(label: &str, fallback: EffortLevel) -> EffortLevel {
    match label.trim().to_ascii_lowercase().as_str() {
        "low" => EffortLevel::Low,
        "med" | "medium" => EffortLevel::Medium,
        "high" => EffortLevel::High,
        "xhigh" => EffortLevel::XHigh,
        "max" => EffortLevel::Max,
        _ => fallback,
    }
}

impl WorkerStreamState {
    /// A `spawn_workers` call started on `lead_id`: a fresh wave with fresh bubble ids.
    fn begin_wave(
        &mut self,
        call_id: &str,
        lead_id: &str,
        session_id: &str,
        out: &mut Vec<AgentEvent>,
    ) {
        // The same call id starting again (no end seen): finish what the old wave left open.
        if let Some(mut old) = self.waves.remove(call_id) {
            old.close(session_id, out);
            if !old.bubbles.is_empty() {
                self.opened_since_split = true;
            }
        }
        self.wave_seq += 1;
        self.waves.insert(
            call_id.to_string(),
            Wave {
                number: self.wave_seq,
                lead_id: lead_id.to_string(),
                ..Wave::default()
            },
        );
    }

    /// Handle one delivery of `details` for the call `call_id` (a tool update or the final result).
    fn on_details(
        &mut self,
        call_id: &str,
        details: &Value,
        base: &AgentNode,
        session_id: &str,
        out: &mut Vec<AgentEvent>,
    ) {
        if details.get("workers").and_then(|v| v.as_array()).is_none() {
            return;
        }
        if !self.waves.contains_key(call_id) {
            self.begin_wave(call_id, &base.id, session_id, out);
        }
        if let Some(wave) = self.waves.get_mut(call_id) {
            wave.on_details(details, base, session_id, out);
        }
    }

    /// Finish every bubble still open in every wave (idempotent) and forget all waves.
    fn close_all(&mut self, session_id: &str, out: &mut Vec<AgentEvent>) {
        let mut keys: Vec<String> = self.waves.keys().cloned().collect();
        keys.sort();
        for k in keys {
            if let Some(w) = self.waves.get_mut(&k) {
                w.close(session_id, out);
            }
        }
        self.waves.clear();
    }

    /// The `spawn_workers` call `call_id` ended. Returns true when the lead turn must be split so
    /// its follow-up text lands below the worker bubbles: only once no other wave is still open and
    /// at least one bubble was opened by the waves that ended since the last split.
    fn end_wave(
        &mut self,
        call_id: &str,
        details: Option<&Value>,
        base: &AgentNode,
        session_id: &str,
        out: &mut Vec<AgentEvent>,
    ) -> bool {
        if let Some(d) = details {
            self.on_details(call_id, d, base, session_id, out);
        }
        if let Some(mut wave) = self.waves.remove(call_id) {
            wave.close(session_id, out);
            if !wave.bubbles.is_empty() {
                self.opened_since_split = true;
            }
        }
        if self.waves.is_empty() && self.opened_since_split {
            self.opened_since_split = false;
            return true;
        }
        false
    }
}

impl Wave {
    fn open_bubble(
        &mut self,
        idx: usize,
        snap: &ActiveWorkerSnapshot,
        total: usize,
        base: &AgentNode,
        session_id: &str,
        out: &mut Vec<AgentEvent>,
    ) {
        let node_id = crate::model::delegated_worker_id(&self.lead_id, self.number, idx);
        let role_base = sanitize_line(&snap.role, 60);
        let role_base = if role_base.is_empty() { "Worker".to_string() } else { role_base };
        let role = if total > 1 {
            format!("{role_base} #{}", idx + 1)
        } else {
            role_base
        };
        let model = if snap.model_name.trim().is_empty() {
            base.model.clone()
        } else {
            crate::model::ModelSpec::resolve_from_catalog(
                &snap.model_name,
                &crate::model::ModelSpec::catalog(),
            )
            .unwrap_or_else(|| {
                crate::model::ModelSpec::custom(snap.model_name.trim().to_string(), snap.provider)
            })
        };
        let node = AgentNode {
            id: node_id.clone(),
            role,
            kind: AgentRoleKind::Worker,
            model,
            effort: effort_from_label(&snap.effort_label, base.effort),
            ultracode: false,
            sandbox: base.sandbox,
            min_workers: 1,
            max_workers: 1,
            trigger: base.trigger,
            brief: String::new(),
            chat: false,
        };
        out.push(AgentEvent::StageStarted {
            session_id: session_id.to_string(),
            stage_index: 0,
            node,
        });
        self.bubbles.insert(
            idx,
            WorkerBubble { node_id, last_seq: 0, started: Instant::now(), finished: false },
        );
    }

    fn on_details(
        &mut self,
        details: &Value,
        base: &AgentNode,
        session_id: &str,
        out: &mut Vec<AgentEvent>,
    ) {
        let Some(arr) = details.get("workers").and_then(|v| v.as_array()) else {
            return;
        };
        if arr.iter().any(|w| w.get("stream").is_some_and(Value::is_object)) {
            self.streaming = true;
        }
        if !self.streaming {
            return;
        }
        let snaps = extract_worker_snapshots(details);
        let total = snaps.len();
        for (idx, snap) in snaps.iter().enumerate() {
            let raw = &arr[idx];
            let stream = raw.get("stream").filter(|s| s.is_object());
            if !self.bubbles.contains_key(&idx) {
                if snap.status == WorkerRunStatus::Queued && stream.is_none() {
                    continue;
                }
                self.open_bubble(idx, snap, total, base, session_id, out);
            }
            let Some(bubble) = self.bubbles.get_mut(&idx) else {
                continue;
            };
            if bubble.finished {
                continue;
            }
            let node_id = bubble.node_id.clone();
            let mut new_chunk = false;
            let mut last_chunk = false;
            if let Some(stream) = stream {
                let seq = json_to_u64(stream.get("seq"));
                if seq >= 1 && seq > bubble.last_seq {
                    bubble.last_seq = seq;
                    emit_worker_chunk(stream, &node_id, session_id, out);
                    new_chunk = true;
                    last_chunk = stream.get("done").and_then(|v| v.as_bool()) == Some(true);
                }
            }
            // A user stop is not a failure: no StageError for it.
            let aborted = matches!(
                raw.get("status").and_then(|v| v.as_str()).unwrap_or(""),
                "aborted" | "stopped" | "cancelled" | "canceled"
            );
            let terminal =
                matches!(snap.status, WorkerRunStatus::Done | WorkerRunStatus::Failed) || aborted;
            // A worker that ends with several chunks pending reports its terminal status on each of
            // them: keep the bubble open until the last one (`done`) or an update without a new chunk.
            if terminal && (!new_chunk || last_chunk) {
                bubble.finished = true;
                let duration_ms = if snap.duration_ms > 0 {
                    snap.duration_ms
                } else {
                    bubble.started.elapsed().as_millis() as u64
                };
                if snap.tokens.input_tokens > 0 || snap.tokens.output_tokens > 0 {
                    out.push(AgentEvent::TokenUsage {
                        session_id: session_id.to_string(),
                        node_id: node_id.clone(),
                        usage: snap.tokens,
                    });
                }
                if snap.status == WorkerRunStatus::Failed && !aborted {
                    let message = raw
                        .get("error")
                        .and_then(|v| v.as_str())
                        .map(|s| sanitize_line(s, 300))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Worker failed".to_string());
                    out.push(AgentEvent::StageError {
                        session_id: session_id.to_string(),
                        node_id: node_id.clone(),
                        message,
                    });
                }
                out.push(AgentEvent::StageFinished {
                    session_id: session_id.to_string(),
                    stage_index: 0,
                    node_id,
                    duration_ms,
                });
            }
        }
    }
}

fn emit_worker_chunk(stream: &Value, node_id: &str, session_id: &str, out: &mut Vec<AgentEvent>) {
    if let Some(think) = stream.get("think").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.push(AgentEvent::ThinkingState {
            session_id: session_id.to_string(),
            node_id: node_id.to_string(),
            active: true,
            delta: Some(cap_chars(think, WORKER_STREAM_THINK_MAX)),
        });
    }
    if let Some(text) = stream.get("text").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.push(AgentEvent::TextDelta {
            session_id: session_id.to_string(),
            node_id: node_id.to_string(),
            delta: cap_chars(text, WORKER_STREAM_TEXT_MAX),
        });
    }
    let Some(tools) = stream.get("tools").and_then(|v| v.as_array()) else {
        return;
    };
    for t in tools.iter().take(WORKER_STREAM_TOOLS_MAX) {
        let id = t.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if id.is_empty() {
            continue;
        }
        let tool_id = format!("{node_id}~{}", cap_chars(id, 80));
        let name = sanitize_line(t.get("name").and_then(|v| v.as_str()).unwrap_or(""), 40);
        let name = if name.is_empty() { "tool".to_string() } else { name };
        let arg = sanitize_line(t.get("arg").and_then(|v| v.as_str()).unwrap_or(""), 160);
        let upsert = |verb: String| AgentEvent::ToolUpsert {
            session_id: session_id.to_string(),
            node_id: node_id.to_string(),
            tool_id: tool_id.clone(),
            verb,
            target: arg.clone(),
            preview: if arg.is_empty() { Vec::new() } else { vec![arg.clone()] },
            auto_expand: false,
        };
        match t.get("ev").and_then(|v| v.as_str()) {
            Some("start") => out.push(upsert(name)),
            Some("end") => {
                if t.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                    out.push(upsert(format!("{name} (failed)")));
                }
                out.push(AgentEvent::ToolEnded {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    tool_id: tool_id.clone(),
                });
            }
            _ => {}
        }
    }
}

/// Ends the active lead turn and starts the next one (`{base}-m{n}`). Shared by the
/// mid-run user-message split and the post-`spawn_workers` split.
#[allow(clippy::too_many_arguments)]
fn split_lead_turn(
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
    session_id: &str,
    base_node: &AgentNode,
    deferred_error: &mut Option<(String, String)>,
    active_node_id: &mut String,
    active_turn_started: &mut Instant,
    mid_turn_seq: &mut usize,
    queue_consumed: bool,
) {
    // A held error belongs to the turn that just ended; never carry it over.
    if let Some((node_id, message)) = deferred_error.take() {
        let _ = tx.send(AgentEvent::StageError {
            session_id: session_id.to_string(),
            node_id,
            message,
        });
    }
    let _ = tx.send(AgentEvent::StageFinished {
        session_id: session_id.to_string(),
        stage_index: 0,
        node_id: active_node_id.clone(),
        duration_ms: active_turn_started.elapsed().as_millis() as u64,
    });
    if queue_consumed {
        let _ = tx.send(AgentEvent::QueueConsumed {
            session_id: session_id.to_string(),
        });
    }
    *mid_turn_seq += 1;
    *active_node_id = format!("{}-m{}", base_node.id, *mid_turn_seq);
    *active_turn_started = Instant::now();
    let mut next_node = base_node.clone();
    next_node.id = active_node_id.clone();
    let _ = tx.send(AgentEvent::StageStarted {
        session_id: session_id.to_string(),
        stage_index: 0,
        node: next_node,
    });
}

fn json_to_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(v) => v
            .as_u64()
            .or_else(|| {
                v.as_f64()
                    .filter(|f| f.is_finite() && *f >= 0.0)
                    .map(|f| f as u64)
            })
            .unwrap_or(0),
        None => 0,
    }
}

/// Parse a list of `{tool, arg, ok, ms}`; keeps at most `max` entries (the last ones when
/// `keep_last`, otherwise the first ones). Anything that is not an object is skipped.
fn parse_worker_actions(v: Option<&Value>, max: usize, keep_last: bool) -> Vec<WorkerAction> {
    let Some(arr) = v.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let items: Vec<&Value> = arr.iter().filter(|x| x.is_object()).collect();
    let skip = if keep_last {
        items.len().saturating_sub(max)
    } else {
        0
    };
    items
        .into_iter()
        .skip(skip)
        .take(max)
        .map(|o| WorkerAction {
            tool: sanitize_line(o.get("tool").and_then(|v| v.as_str()).unwrap_or(""), 40),
            arg: sanitize_line(o.get("arg").and_then(|v| v.as_str()).unwrap_or(""), 120),
            ok: o.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
            ms: json_to_u64(o.get("ms")),
        })
        .collect()
}

/// Defensive parse of `details.workers[i].activity`; missing or wrongly typed fields fall back to defaults.
fn parse_worker_activity(v: Option<&Value>) -> WorkerActivity {
    let Some(a) = v.and_then(|v| v.as_object()) else {
        return WorkerActivity::default();
    };
    let phase = match a.get("phase").and_then(|v| v.as_str()).unwrap_or("") {
        "model" => WorkerWait::Model,
        "tool" => WorkerWait::Tool,
        "approval" => WorkerWait::Approval,
        "idle" => WorkerWait::Idle,
        _ => WorkerWait::Starting,
    };
    WorkerActivity {
        phase,
        tool: sanitize_line(a.get("tool").and_then(|v| v.as_str()).unwrap_or(""), 40),
        arg: sanitize_line(a.get("arg").and_then(|v| v.as_str()).unwrap_or(""), 120),
        tool_started_ms: json_to_u64(a.get("toolStartedAt")),
        phase_started_ms: json_to_u64(a.get("phaseStartedAt")),
        started_ms: json_to_u64(a.get("startedAt")),
        last_event_ms: json_to_u64(a.get("lastEventAt")),
        steps: json_to_u64(a.get("steps")).min(u32::MAX as u64) as u32,
        model_ms: json_to_u64(a.get("modelMs")),
        tool_ms: json_to_u64(a.get("toolMs")),
        recent: parse_worker_actions(a.get("recent"), 5, true),
        slowest: parse_worker_actions(a.get("slowest"), 3, false),
    }
}

/// Error text for an `auto_retry_end` with `success: false` when no `message_end` error was held:
/// `finalError` may be a string or an object carrying a `message`/`errorMessage`.
fn pi_retry_final_error(val: &Value) -> String {
    let text = match val.get("finalError") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(obj @ Value::Object(_)) => obj
            .get("message")
            .or_else(|| obj.get("errorMessage"))
            .and_then(|v| v.as_str()),
        _ => None,
    };
    match text.map(str::trim) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => "Pi auto-retry failed".to_string(),
    }
}

#[derive(Debug, Default)]
struct PiJsonMeta {
    pi_session_id: Option<String>,
    workspace_switched: Option<String>,
    /// `message_end` with `stopReason == "error"`: not emitted by the parser because Pi may
    /// retry automatically; the RPC loop flushes it if no retry follows.
    deferred_error: Option<String>,
    /// A `TextDelta` was emitted by this call (timing only).
    emitted_text: bool,
}

fn emit_tool_details_events(
    details: &Value,
    session_id: &str,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) -> Option<String> {
    let mut workspace_switched = None;
    if let Some(ws) = details.get("workspaceSwitched").and_then(|v| v.as_str()) {
        if !ws.is_empty() {
            workspace_switched = Some(ws.to_string());
            let _ = tx.send(AgentEvent::WorkspaceChanged {
                session_id: session_id.to_string(),
                path: ws.to_string(),
            });
        }
    }
    if let Some(cl) = details.get("checklist").and_then(|v| v.as_array()) {
        let items: Vec<crate::model::ChecklistItem> = cl
            .iter()
            .filter_map(|it| {
                let title = it
                    .get("title")
                    .or_else(|| it.get("content"))
                    .and_then(|v| v.as_str())?
                    .trim()
                    .to_string();
                if title.is_empty() {
                    return None;
                }
                let status = it
                    .get("status")
                    .and_then(|v| v.as_str())
                    .map(crate::model::ChecklistStatus::from_str_loose)
                    .unwrap_or(crate::model::ChecklistStatus::Pending);
                Some(crate::model::ChecklistItem { title, status })
            })
            .collect();
        let _ = tx.send(AgentEvent::ChecklistUpdated {
            session_id: session_id.to_string(),
            items,
        });
    }
    if let Some(lf) = details.get("liveFrame") {
        if let Some(fp) = lf.get("path").and_then(|v| v.as_str()) {
            let _ = tx.send(AgentEvent::LiveFrame {
                session_id: session_id.to_string(),
                mode: lf
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("browser")
                    .to_string(),
                frame_path: fp.to_string(),
                url: lf
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                title: lf
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                action: lf
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Updated")
                    .to_string(),
            });
        }
    }
    workspace_switched
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PiMessageUpdateEvent {
    Thinking { delta: Option<String> },
    TextDelta(String),
    Other,
}

#[derive(Debug, PartialEq)]
pub(crate) enum PiRpcFastEvent {
    Ignored,
    MessageUpdate(PiMessageUpdateEvent),
    /// Tiny `serde_json::Value` retaining only the fields needed by the existing JSON
    /// dispatch while omitting multi-megabyte `content`/`result`/`messages` payloads.
    SlimJson(Value),
}

enum ParsedPiRpcLine {
    Empty,
    Ignored,
    MessageUpdate(PiMessageUpdateEvent),
    Json(Value),
    PlainText(String),
}

#[derive(Deserialize)]
struct PiMessageUpdateWire<'a> {
    #[serde(rename = "type", borrow)]
    etype: Cow<'a, str>,
    #[serde(rename = "assistantMessageEvent", default)]
    assistant_message_event: Option<PiAssistantMessageEventWire<'a>>,
}

#[derive(Deserialize)]
struct PiTypeOnlyWire<'a> {
    #[serde(rename = "type", borrow)]
    etype: Cow<'a, str>,
}

#[derive(Deserialize)]
struct PiAssistantMessageEventWire<'a> {
    #[serde(rename = "type", default, borrow)]
    kind: Cow<'a, str>,
    #[serde(default)]
    delta: Option<String>,
}

#[derive(Deserialize)]
struct PiMessageStartWire<'a> {
    #[serde(rename = "type", borrow)]
    etype: Cow<'a, str>,
    #[serde(default)]
    message: Option<PiMessageRoleWire<'a>>,
}

#[derive(Deserialize)]
struct PiMessageRoleWire<'a> {
    #[serde(default, borrow)]
    role: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct PiMessageEndWire<'a> {
    #[serde(rename = "type", borrow)]
    etype: Cow<'a, str>,
    #[serde(default)]
    message: Option<PiMessageEndBodyWire<'a>>,
}

#[derive(Deserialize)]
struct PiMessageEndBodyWire<'a> {
    #[serde(rename = "stopReason", default, borrow)]
    stop_reason: Option<Cow<'a, str>>,
    #[serde(rename = "errorMessage", default)]
    error_message: Option<String>,
    #[serde(default)]
    usage: Option<PiUsageWire>,
}

#[derive(Deserialize)]
struct PiUsageWire {
    #[serde(default)]
    input: Option<u64>,
    #[serde(default)]
    output: Option<u64>,
    #[serde(rename = "cacheRead", default)]
    cache_read: Option<u64>,
    #[serde(rename = "cacheWrite", default)]
    cache_write: Option<u64>,
}

#[derive(Deserialize)]
struct PiToolExecutionUpdateCheckWire<'a> {
    #[serde(rename = "type", borrow)]
    etype: Cow<'a, str>,
    #[serde(rename = "toolName", default, borrow)]
    tool_name: Option<Cow<'a, str>>,
    #[serde(default)]
    result: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct PiToolExecutionEndFastWire<'a> {
    #[serde(rename = "type", borrow)]
    etype: Cow<'a, str>,
    #[serde(rename = "toolCallId", default)]
    tool_call_id: Option<String>,
    #[serde(rename = "toolName", default)]
    tool_name: Option<String>,
    #[serde(rename = "isError", default)]
    is_error: Option<bool>,
    #[serde(default)]
    result: Option<PiToolResultFastWire>,
}

#[derive(Deserialize)]
struct PiToolResultFastWire {
    #[serde(default)]
    details: Option<PiToolDetailsFastWire>,
}

#[derive(Deserialize)]
struct PiToolDetailsFastWire {
    #[serde(rename = "workspaceSwitched", default)]
    workspace_switched: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    checklist: Option<serde::de::IgnoredAny>,
    #[serde(rename = "liveFrame", default)]
    live_frame: Option<serde::de::IgnoredAny>,
}

/// Peeks the top-level `"type"` string value if it appears near the start of a JSON object
/// (as Node.js `JSON.stringify` emits for every Pi RPC event/response), avoiding full-line
/// substring scans on multi-megabyte lines. Returns `None` when `"type"` is escaped, non-string,
/// or placed after complex/long leading fields; callers then fall back safely.
pub(crate) fn peek_pi_event_type(trimmed: &str) -> Option<&str> {
    let bytes = trimmed.as_bytes();
    if bytes.first().copied() != Some(b'{') {
        return None;
    }
    let limit = bytes.len().min(256);
    let mut i = 1;
    for _ in 0..4 {
        while i < limit && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= limit || bytes[i] != b'"' {
            return None;
        }
        i += 1;
        let key_start = i;
        while i < limit && bytes[i] != b'"' {
            if bytes[i] == b'\\' {
                return None;
            }
            i += 1;
        }
        if i >= limit {
            return None;
        }
        let key = &trimmed[key_start..i];
        i += 1;
        while i < limit && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= limit || bytes[i] != b':' {
            return None;
        }
        i += 1;
        while i < limit && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= limit || bytes[i] != b'"' {
            return None;
        }
        i += 1;
        let val_start = i;
        while i < limit && bytes[i] != b'"' {
            if bytes[i] == b'\\' {
                return None;
            }
            i += 1;
        }
        if i >= limit {
            return None;
        }
        let val = &trimmed[val_start..i];
        if key == "type" {
            return Some(val);
        }
        i += 1;
        while i < limit && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= limit || bytes[i] != b',' {
            return None;
        }
        i += 1;
    }
    None
}

fn parse_pi_message_update_wire(trimmed: &str) -> Option<PiMessageUpdateEvent> {
    let wire: PiMessageUpdateWire<'_> = serde_json::from_str(trimmed).ok()?;
    if wire.etype != "message_update" {
        return None;
    }
    let Some(ev) = wire.assistant_message_event else {
        return Some(PiMessageUpdateEvent::Other);
    };
    match ev.kind.as_ref() {
        "thinking_start" | "thinking_delta" => Some(PiMessageUpdateEvent::Thinking {
            delta: ev.delta.filter(|s| !s.is_empty()),
        }),
        "text_delta" => match ev.delta {
            Some(delta) => Some(PiMessageUpdateEvent::TextDelta(delta)),
            None => Some(PiMessageUpdateEvent::Other),
        },
        _ => Some(PiMessageUpdateEvent::Other),
    }
}

/// Zero-DOM fast parser for Pi RPC `message_update` events.
/// Pi attaches full growing `message` and `assistantMessageEvent.partial` snapshots on every
/// streaming token delta; typed deserialization skips those unknown fields in-place with zero
/// allocations instead of building a full `serde_json::Value` DOM tree per token.
pub(crate) fn try_parse_pi_message_update_fast(trimmed: &str) -> Option<PiMessageUpdateEvent> {
    if !trimmed.starts_with('{') {
        return None;
    }
    match peek_pi_event_type(trimmed) {
        Some("message_update") => parse_pi_message_update_wire(trimmed),
        Some(_) => None,
        None => {
            if !trimmed.contains("\"message_update\"") {
                return None;
            }
            parse_pi_message_update_wire(trimmed)
        }
    }
}

/// Zero-DOM fast parser for high-frequency and high-payload Pi RPC stdout lines (`message_update`,
/// `tool_execution_end`, `tool_execution_update`, `message_start`, `message_end`, `turn_end`,
/// `agent_end`, etc.). Skipping unused multi-megabyte `content`/`messages` payloads in-place
/// avoids DOM allocation spikes and Windows stdout-pipe backpressure stalls between tool
/// execution and the next provider request; events that need guard checks, metadata, or
/// downstream dispatch return a tiny `SlimJson` routed through the existing JSON path.
pub(crate) fn try_parse_pi_rpc_line_fast(
    trimmed: &str,
    initial_user_msg_seen: bool,
) -> Option<PiRpcFastEvent> {
    if !trimmed.starts_with('{') {
        return None;
    }
    match peek_pi_event_type(trimmed) {
        Some("message_update") => {
            parse_pi_message_update_wire(trimmed).map(PiRpcFastEvent::MessageUpdate)
        }
        Some(
            expected @ ("agent_end"
            | "turn_end"
            | "agent_start"
            | "turn_start"
            | "entry_appended"
            | "compaction_start"
            | "compaction_end"
            | "session_info_changed"
            | "bash_execution_update"),
        ) => {
            let wire: PiTypeOnlyWire<'_> = serde_json::from_str(trimmed).ok()?;
            (wire.etype == expected).then_some(PiRpcFastEvent::Ignored)
        }
        Some("message_start") => {
            let wire: PiMessageStartWire<'_> = serde_json::from_str(trimmed).ok()?;
            if wire.etype != "message_start" {
                return None;
            }
            let is_user = wire
                .message
                .as_ref()
                .and_then(|m| m.role.as_deref())
                == Some("user");
            if !is_user {
                Some(PiRpcFastEvent::Ignored)
            } else if !initial_user_msg_seen {
                Some(PiRpcFastEvent::SlimJson(json!({
                    "type": "message_start",
                    "message": { "role": "user" }
                })))
            } else {
                // Mid-turn Steer/FollowUp user message needs `message.content` text matching.
                None
            }
        }
        Some("message_end") => {
            let wire: PiMessageEndWire<'_> = serde_json::from_str(trimmed).ok()?;
            if wire.etype != "message_end" {
                return None;
            }
            let Some(msg) = wire.message else {
                return Some(PiRpcFastEvent::Ignored);
            };
            let mut msg_map = serde_json::Map::new();
            if let Some(sr) = msg.stop_reason {
                msg_map.insert("stopReason".into(), Value::String(sr.into_owned()));
            }
            if let Some(err) = msg.error_message {
                msg_map.insert("errorMessage".into(), Value::String(err));
            }
            if let Some(u) = msg.usage {
                let mut u_map = serde_json::Map::new();
                if let Some(v) = u.input {
                    u_map.insert("input".into(), Value::from(v));
                }
                if let Some(v) = u.output {
                    u_map.insert("output".into(), Value::from(v));
                }
                if let Some(v) = u.cache_read {
                    u_map.insert("cacheRead".into(), Value::from(v));
                }
                if let Some(v) = u.cache_write {
                    u_map.insert("cacheWrite".into(), Value::from(v));
                }
                msg_map.insert("usage".into(), Value::Object(u_map));
            }
            if msg_map.is_empty() {
                return Some(PiRpcFastEvent::Ignored);
            }
            let mut root = serde_json::Map::new();
            root.insert("type".into(), Value::String("message_end".into()));
            root.insert("message".into(), Value::Object(msg_map));
            Some(PiRpcFastEvent::SlimJson(Value::Object(root)))
        }
        Some("tool_execution_update") => {
            let wire: PiToolExecutionUpdateCheckWire<'_> = serde_json::from_str(trimmed).ok()?;
            if wire.etype == "tool_execution_update"
                && wire.tool_name.as_deref() != Some("spawn_workers")
                && wire.result.is_none()
            {
                Some(PiRpcFastEvent::Ignored)
            } else {
                None
            }
        }
        Some("tool_execution_end") => {
            let wire: PiToolExecutionEndFastWire<'_> = serde_json::from_str(trimmed).ok()?;
            if wire.etype != "tool_execution_end"
                || wire.is_error == Some(true)
                || wire.tool_name.as_deref() == Some("spawn_workers")
            {
                return None;
            }
            let has_side_effect_details = wire
                .result
                .as_ref()
                .and_then(|r| r.details.as_ref())
                .is_some_and(|d| {
                    d.workspace_switched.is_some()
                        || d.checklist.is_some()
                        || d.live_frame.is_some()
                });
            if has_side_effect_details {
                return None;
            }
            let mut root = serde_json::Map::new();
            root.insert("type".into(), Value::String("tool_execution_end".into()));
            if let Some(id) = wire.tool_call_id {
                root.insert("toolCallId".into(), Value::String(id));
            }
            if let Some(name) = wire.tool_name {
                root.insert("toolName".into(), Value::String(name));
            }
            if let Some(is_err) = wire.is_error {
                root.insert("isError".into(), Value::Bool(is_err));
            }
            Some(PiRpcFastEvent::SlimJson(Value::Object(root)))
        }
        Some(_) => None,
        None => try_parse_pi_message_update_fast(trimmed).map(PiRpcFastEvent::MessageUpdate),
    }
}

fn parse_pi_rpc_line_for_loop(trimmed: &str, initial_user_msg_seen: bool) -> ParsedPiRpcLine {
    if trimmed.is_empty() {
        ParsedPiRpcLine::Empty
    } else if let Some(ev) = try_parse_pi_rpc_line_fast(trimmed, initial_user_msg_seen) {
        match ev {
            PiRpcFastEvent::Ignored => ParsedPiRpcLine::Ignored,
            PiRpcFastEvent::MessageUpdate(u) => ParsedPiRpcLine::MessageUpdate(u),
            PiRpcFastEvent::SlimJson(val) => ParsedPiRpcLine::Json(val),
        }
    } else if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        ParsedPiRpcLine::Json(val)
    } else {
        ParsedPiRpcLine::PlainText(trimmed.to_string())
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_pi_json(
    val: &Value,
    session_id: &str,
    node_id: &str,
    persist_memory: bool,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) {
    let meta = parse_pi_json_with_meta(val, session_id, node_id, persist_memory, tx);
    // No retry tracking outside the RPC loop: surface held-back errors immediately.
    if let Some(message) = meta.deferred_error {
        let _ = tx.send(AgentEvent::StageError {
            session_id: session_id.to_string(),
            node_id: node_id.to_string(),
            message,
        });
    }
}

fn parse_pi_json_with_meta(
    val: &Value,
    session_id: &str,
    node_id: &str,
    persist_memory: bool,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) -> PiJsonMeta {
    let mut meta = PiJsonMeta::default();
    let etype = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match etype {
        "session" if persist_memory => {
            if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
                if !id.is_empty() {
                    meta.pi_session_id = Some(id.to_string());
                    let _ = tx.send(AgentEvent::MemoryBound {
                        session_id: session_id.to_string(),
                        handle: MemoryHandle::Pi(id.to_string()),
                    });
                }
            }
        }
        "message_update" => {
            if let Some(ev) = val.get("assistantMessageEvent") {
                let kind = ev.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if kind == "thinking_start" || kind == "thinking_delta" {
                    let thought_delta = ev
                        .get("delta")
                        .and_then(|d| d.as_str())
                        .filter(|s| !s.is_empty())
                        .map(String::from);
                    let _ = tx.send(AgentEvent::ThinkingState {
                        session_id: session_id.to_string(),
                        node_id: node_id.to_string(),
                        active: true,
                        delta: thought_delta,
                    });
                } else if kind == "text_delta" {
                    if let Some(delta) = ev.get("delta").and_then(|d| d.as_str()) {
                        meta.emitted_text = true;
                        let _ = tx.send(AgentEvent::TextDelta {
                            session_id: session_id.to_string(),
                            node_id: node_id.to_string(),
                            delta: delta.to_string(),
                        });
                    }
                }
            }
        }
        "message_end" => {
            if let Some(msg) = val.get("message") {
                if msg.get("stopReason").and_then(|v| v.as_str()) == Some("error") {
                    if let Some(err) = msg.get("errorMessage").and_then(|e| e.as_str()) {
                        meta.deferred_error = Some(err.to_string());
                    }
                }
                if let Some(usage) = msg.get("usage") {
                    let input = usage.get("input").and_then(|v| v.as_u64()).unwrap_or(0);
                    let output = usage.get("output").and_then(|v| v.as_u64()).unwrap_or(0);
                    let cache = usage.get("cacheRead").and_then(|v| v.as_u64()).unwrap_or(0);
                    if input > 0 || output > 0 {
                        let _ = tx.send(AgentEvent::TokenUsage {
                            session_id: session_id.to_string(),
                            node_id: node_id.to_string(),
                            usage: TokenUsage {
                                input_tokens: input,
                                output_tokens: output,
                                cache_read_tokens: cache,
                            },
                        });
                        // Pi's input leaves out what came from, or went into, the cache.
                        let written = usage.get("cacheWrite").and_then(|v| v.as_u64()).unwrap_or(0);
                        let _ = tx.send(AgentEvent::ContextSize {
                            session_id: session_id.to_string(),
                            node_id: node_id.to_string(),
                            tokens: input + cache + written + output,
                        });
                    }
                }
            }
        }
        "auto_retry_start" => {
            let attempt = val.get("attempt").and_then(|v| v.as_u64()).unwrap_or(1);
            let max = val.get("maxAttempts").and_then(|v| v.as_u64()).unwrap_or(3);
            let err = val
                .get("errorMessage")
                .and_then(|v| v.as_str())
                .unwrap_or("transient error");
            let _ = tx.send(AgentEvent::ToolActivity {
                session_id: session_id.to_string(),
                node_id: node_id.to_string(),
                verb: format!("Retry {attempt}/{max}"),
                target: "pi".into(),
                preview: vec![err.chars().take(160).collect()],
            });
        }
        "tool_execution_start" => {
            let tool = val
                .get("toolName")
                .and_then(|v| v.as_str())
                .unwrap_or("tool");
            let tool_id = val
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .map(String::from);

            if let Some(details) = val.get("result").and_then(|r| r.get("details")) {
                if let Some(ws) = emit_tool_details_events(details, session_id, tx) {
                    meta.workspace_switched = Some(ws);
                }
            }

            if tool == "spawn_workers" {
                let count = val
                    .get("args")
                    .and_then(|a| a.get("tasks"))
                    .and_then(|t| t.as_array())
                    .map(|a| a.len())
                    .unwrap_or(1);
                let id = tool_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                let _ = tx.send(AgentEvent::ToolUpsert {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    tool_id: id,
                    verb: "Workers".into(),
                    target: format!("{count} parallel task(s) · running"),
                    preview: vec!["Dispatching isolated Pi workers…".into()],
                    auto_expand: true,
                });
                return meta;
            }

            let target = val
                .get("args")
                .and_then(|a| {
                    a.get("path")
                        .or_else(|| a.get("file"))
                        .or_else(|| a.get("command"))
                })
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let preview = val
                .get("args")
                .map(|a| vec![a.to_string()])
                .unwrap_or_default();

            if let Some(id) = tool_id {
                let _ = tx.send(AgentEvent::ToolUpsert {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    tool_id: id,
                    verb: tool.to_string(),
                    target,
                    preview,
                    auto_expand: false,
                });
            } else {
                let _ = tx.send(AgentEvent::ToolActivity {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    verb: tool.to_string(),
                    target,
                    preview,
                });
            }
        }
        "tool_execution_update" => {
            let tool = val.get("toolName").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(details) = val.get("result").and_then(|r| r.get("details")) {
                if let Some(ws) = emit_tool_details_events(details, session_id, tx) {
                    meta.workspace_switched = Some(ws);
                }
            }

            if tool == "spawn_workers" {
                if let (Some(id), Some(details)) = (
                    val.get("toolCallId").and_then(|v| v.as_str()),
                    val.get("partialResult").and_then(|r| r.get("details")),
                ) {
                    let lines = extract_summary_lines(details);
                    let total = lines.len().max(1);
                    let done = lines.iter().filter(|l| l.contains("[done")).count();
                    let _ = tx.send(AgentEvent::ToolUpsert {
                        session_id: session_id.to_string(),
                        node_id: node_id.to_string(),
                        tool_id: id.to_string(),
                        verb: "Workers".into(),
                        target: format!("{done}/{total} done · parallel"),
                        preview: lines,
                        auto_expand: true,
                    });
                    let snaps = extract_worker_snapshots(details);
                    if !snaps.is_empty() {
                        let _ = tx.send(AgentEvent::WorkersUpdated {
                            session_id: session_id.to_string(),
                            workers: snaps,
                        });
                    }
                }
            }
        }
        "tool_execution_end" => {
            let tool = val.get("toolName").and_then(|v| v.as_str()).unwrap_or("");
            let is_err = val.get("isError").and_then(|v| v.as_bool()).unwrap_or(false);
            let tool_id = val.get("toolCallId").and_then(|v| v.as_str());

            if let Some(details) = val.get("result").and_then(|r| r.get("details")) {
                if let Some(ws) = emit_tool_details_events(details, session_id, tx) {
                    meta.workspace_switched = Some(ws);
                }
            }

            if tool == "spawn_workers" {
                if let Some(details) = val.get("result").and_then(|r| r.get("details")) {
                    let is_bg = details.get("background").and_then(|v| v.as_bool()) == Some(true);
                    let lines = extract_summary_lines(details);
                    if is_bg {
                        if let Some(id) = tool_id {
                            let total = details
                                .get("workers")
                                .and_then(|v| v.as_array())
                                .map(|a| a.len())
                                .filter(|n| *n > 0)
                                .unwrap_or_else(|| lines.len().max(1));
                            let _ = tx.send(AgentEvent::ToolUpsert {
                                session_id: session_id.to_string(),
                                node_id: node_id.to_string(),
                                tool_id: id.to_string(),
                                verb: "Workers".into(),
                                target: format!("{total} running in background"),
                                preview: lines,
                                auto_expand: true,
                            });
                        }
                    } else {
                        if let Some(id) = tool_id {
                            let total = lines.len().max(1);
                            let done = lines.iter().filter(|l| l.contains("[done")).count();
                            let _ = tx.send(AgentEvent::ToolUpsert {
                                session_id: session_id.to_string(),
                                node_id: node_id.to_string(),
                                tool_id: id.to_string(),
                                verb: "Workers".into(),
                                target: format!("{done}/{total} finished"),
                                preview: lines,
                                auto_expand: true,
                            });
                        }
                        let snaps = extract_worker_snapshots(details);
                        if !snaps.is_empty() {
                            let _ = tx.send(AgentEvent::WorkersUpdated {
                                session_id: session_id.to_string(),
                                workers: snaps,
                            });
                        }
                    }
                    if let Some(usage) = details.get("usage") {
                        let input = usage.get("input").and_then(|v| v.as_u64()).unwrap_or(0);
                        let output = usage.get("output").and_then(|v| v.as_u64()).unwrap_or(0);
                        let cache = usage.get("cacheRead").and_then(|v| v.as_u64()).unwrap_or(0);
                        if input > 0 || output > 0 {
                            let _ = tx.send(AgentEvent::TokenUsage {
                                session_id: session_id.to_string(),
                                node_id: node_id.to_string(),
                                usage: TokenUsage {
                                    input_tokens: input,
                                    output_tokens: output,
                                    cache_read_tokens: cache,
                                },
                            });
                        }
                    }
                }
            } else if is_err {
                if let Some(id) = tool_id {
                    let err_line = val
                        .get("result")
                        .and_then(|r| r.get("content"))
                        .and_then(|c| c.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|item| item.get("text"))
                        .and_then(|t| t.as_str())
                        .unwrap_or("Tool call blocked or failed");
                    let _ = tx.send(AgentEvent::ToolUpsert {
                        session_id: session_id.to_string(),
                        node_id: node_id.to_string(),
                        tool_id: id.to_string(),
                        verb: format!("{tool} (blocked)"),
                        target: err_line.lines().next().unwrap_or(err_line).chars().take(80).collect(),
                        preview: err_line.lines().take(6).map(String::from).collect(),
                        auto_expand: true,
                    });
                }
            }
            // Last, so the final upsert above (e.g. "(blocked)") is applied to a still-open row.
            if let Some(id) = tool_id {
                let _ = tx.send(AgentEvent::ToolEnded {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    tool_id: id.to_string(),
                });
            }
        }
        "extension_error" => {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("Extension error");
            let _ = tx.send(AgentEvent::StageError {
                session_id: session_id.to_string(),
                node_id: node_id.to_string(),
                message: format!("Mu bridge extension error: {err}"),
            });
        }
        "error" => {
            if let Some(msg) = val.get("message").and_then(|m| m.as_str()) {
                let _ = tx.send(AgentEvent::StageError {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    message: msg.to_string(),
                });
            }
        }
        _ => {}
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_size_counts_cached_tokens_and_leaves_workers_out() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        for line in [
            json!({"type":"message_end","message":{"role":"assistant","usage":{"input":78,"cacheRead":212_579,"cacheWrite":0,"output":53}}}),
            json!({"type":"tool_execution_end","toolCallId":"c","toolName":"spawn_workers","result":{"details":{"usage":{"input":400,"output":150,"cacheRead":50}}}}),
            json!({"type":"message_end","message":{"role":"assistant","usage":{"input":0,"cacheRead":0,"cacheWrite":0,"output":0}}}),
        ] {
            parse_pi_json(&line, "s1", "n1", true, &tx);
        }
        let mut sizes = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let AgentEvent::ContextSize { tokens, .. } = ev {
                sizes.push(tokens);
            }
        }
        assert_eq!(sizes, [212_710]);
    }
    use crate::config::DetectedClis;
    use crate::model::{AgentNode, EffortLevel, SandboxMode};
    use serde_json::json;

    #[test]
    fn codex_fast_mode_bridge_config_defaults_off_and_invalidates_pool_key() {
        let detected = DetectedClis {
            pi: None,
            claude: None,
            codex: None,
            gemini: None,
            grok: None,
        };
        let mut cfg = MuConfig::default_with_detected(&detected);
        assert!(!cfg.providers.codex_fast_mode);

        let off_bridge = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        assert!(!off_bridge.codex_fast_mode);
        let off_json = serde_json::to_string(&off_bridge).unwrap();
        assert!(
            !off_json.contains("codexFastMode"),
            "default OFF must omit codexFastMode from bridge JSON: {off_json}"
        );
        let off_hash = hash_str(&off_json);

        cfg.providers.codex_fast_mode = true;
        let on_bridge = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        assert!(on_bridge.codex_fast_mode);
        let on_json = serde_json::to_string(&on_bridge).unwrap();
        let on_val: serde_json::Value = serde_json::from_str(&on_json).unwrap();
        assert_eq!(on_val["codexFastMode"], json!(true));
        let on_hash = hash_str(&on_json);

        assert_ne!(
            off_hash, on_hash,
            "toggling codex_fast_mode must change bridge_cfg_hash so warm Pi pool evicts stale tier processes"
        );

        let key_off = PiLeadKey {
            bin: "pi".into(),
            working_dir: PathBuf::from("C:/repo"),
            read_only: false,
            no_context_files: true,
            ultracode: false,
            bridge_cfg_hash: off_hash,
            extra_flags: String::new(),
        };
        let key_on = PiLeadKey {
            bridge_cfg_hash: on_hash,
            ..key_off.clone()
        };
        assert_ne!(key_off, key_on);

        // Pi CLI args do not invent unsupported flags or alter model/thinking/tools.
        let mut codex_node = AgentNode::new_subagent();
        codex_node.model = crate::model::ModelSpec::gpt_6_2_sol();
        codex_node.effort = EffortLevel::High;
        let args = build_pi_args(&codex_node, None, None, None, true, "", "openai-codex");
        assert!(!args.iter().any(|a| a.contains("service_tier") || a.contains("fast")));
        assert!(args.windows(2).any(|w| w[0] == "--model" && w[1] == "gpt-6.2-sol"));
        assert!(args.windows(2).any(|w| w[0] == "--thinking" && w[1] == "high"));

        // Unsupported route (agy/Gemini) never receives Codex fast-mode flags.
        let mut google_node = AgentNode::new_subagent();
        google_node.model.provider = Provider::Google;
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
        let agy_inv = StageInvocation {
            session_id: "s1",
            node: &google_node,
            downstream_nodes: &[],
            prompt: "hi",
            images: &[],
            working_dir: Path::new("."),
            config: &cfg,
            memory: None,
            pool: None,
            worktree_already_provisioned: false,
            lead_delegates: false,
            lead_duties: None,
            recent_recap: None,
            tx,
            approval_rx: None,
            rpc_cmd_rx: None,
            workers: None,
            pre_turn_gate: None,
            cancel_rx,
        };
        let agy_args = gemini::build_agy_args(&agy_inv);
        assert!(
            !agy_args.iter().any(|a| a.contains("service_tier") || a.contains("priority")),
            "Codex fast mode must not bleed into agy args: {agy_args:?}"
        );
    }

    #[test]
    fn builds_token_efficient_pi_rpc_args_with_readonly_ultracode_and_extension() {
        let mut node = AgentNode::new_subagent();
        node.effort = EffortLevel::High;
        node.ultracode = true;
        node.sandbox = SandboxMode::ReadOnly;
        let ext = Path::new("C:/cfg/extensions/mu-bridge.ts");

        let args = build_pi_args(&node, None, None, Some(ext), true, "", "anthropic");
        assert!(args.contains(&"--mode".to_string()));
        assert!(args.contains(&"rpc".to_string()));
        assert!(args.contains(&"--no-session".to_string()));
        assert!(args.contains(&"--no-context-files".to_string()));
        assert!(args.contains(&"--thinking".to_string()));
        assert!(args.contains(&"max".to_string()));
        assert!(args.contains(&"read,grep,find,ls".to_string()));
        assert!(args.contains(&"-e".to_string()));
        assert!(args.contains(&ext.to_string_lossy().to_string()));
        assert!(args.contains(&"--append-system-prompt".to_string()));
        assert!(!args.contains(&"-p".to_string()));

        // Persistent multi-turn session passes --session-dir and --session <id> on follow-up turns
        let mem = SessionMemory {
            pi_session_id: Some("abc-123".into()),
            ..Default::default()
        };
        let dir = Path::new("C:/tmp/pi-sessions");
        let resume_args =
            build_pi_args(&node, Some(&mem), Some(dir), Some(ext), true, "", "anthropic");
        assert!(!resume_args.contains(&"--no-session".to_string()));
        assert!(resume_args.contains(&"--session".to_string()));
        assert!(resume_args.contains(&"abc-123".to_string()));
    }

    #[test]
    fn build_pi_args_carries_google_ai_ultra_provider() {
        let mut node = AgentNode::new_subagent();
        node.model.provider = Provider::Google;
        let args = build_pi_args(&node, None, None, None, true, "", "google-ai-ultra");
        let i = args.iter().position(|a| a == "--provider").unwrap();
        assert_eq!(args[i + 1], "google-ai-ultra");
    }

    #[test]
    fn ultra_bridge_config_has_no_agy_and_ultra_worker_provider() {
        let mut cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        cfg.providers.gemini_route = crate::config::GeminiRoute::PiGoogleAiUltra;
        cfg.providers.gemini_bin = "agy".into();
        let mut worker = AgentNode::new_subagent();
        worker.kind = AgentRoleKind::Worker;
        worker.model.provider = Provider::Google;
        let bc = build_bridge_config("s1", Path::new("C:/repo"), &[worker], &cfg);
        assert!(!bc.ultra_route, "set per stage by run_pi_stage, not by the config builder");
        assert!(bc.agy_bin.is_none());
        assert_eq!(bc.workers.len(), 1);
        assert_eq!(bc.workers[0].provider, "google-ai-ultra");
        // mu-side flag is not part of the serialised bridge config.
        assert!(!serde_json::to_string(&bc).unwrap().contains("ultraRoute"));
    }

    #[test]
    fn worker_snapshot_maps_google_ai_ultra_to_google() {
        let details = json!({"workers": [{"role": "R", "model": "m", "provider": "google-ai-ultra", "status": "running"}]});
        let snaps = extract_worker_snapshots(&details);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].provider, Provider::Google);
    }

    #[test]
    fn worker_snapshot_without_provider_goes_by_model_name() {
        let details = json!({"workers": [
            {"role": "R", "model": "Gemini 4 Neon", "status": "done"},
            {"role": "R", "model": "GPT-6.3 Astra", "status": "done"},
            {"role": "R", "model": "Claude Haiku 5.5", "status": "done"}
        ]});
        let snaps = extract_worker_snapshots(&details);
        assert_eq!(snaps[0].provider, Provider::Google);
        assert_eq!(snaps[1].provider, Provider::OpenAI);
        assert_eq!(snaps[2].provider, Provider::Anthropic);
    }

    #[test]
    fn ultra_route_is_per_node_provider() {
        let mut cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        assert!(!stage_on_ultra(Provider::Google, &cfg));
        cfg.providers.gemini_route = crate::config::GeminiRoute::PiGoogleAiUltra;
        // Anthropic/OpenAI stages through Pi keep their errors untouched.
        for p in [Provider::Anthropic, Provider::OpenAI] {
            let on = stage_on_ultra(p, &cfg);
            assert!(!on);
            assert_eq!(ultra_text(on, "invalid_grant"), "invalid_grant");
        }
        let on = stage_on_ultra(Provider::Google, &cfg);
        assert!(on);
        assert!(ultra_text(on, "invalid_grant").contains("Google AI Ultra"));
    }

    #[test]
    fn ultra_text_only_rewrites_on_the_ultra_route() {
        assert_eq!(ultra_text(false, "invalid_grant"), "invalid_grant");
        assert!(ultra_text(true, "invalid_grant").contains("sign-in expired"));
    }

    #[test]
    fn builds_bridge_config_from_visual_chain_and_safety_settings() {
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let worker = AgentNode::new_subagent();
        let mut reviewer = AgentNode::new_subagent();
        reviewer.role = "Reviewer".into();
        reviewer.kind = AgentRoleKind::Reviewer;
        reviewer.trigger = HandoffTrigger::AutoOnDiff;
        reviewer.sandbox = SandboxMode::ReadOnly;

        let bridge = build_bridge_config("test-sess", Path::new("C:/repo"), &[worker, reviewer], &cfg);
        assert_eq!(bridge.workers.len(), 2);
        assert_eq!(bridge.workers[0].role, "Subagent");
        assert_eq!(bridge.workers[0].sandbox, "worktree");
        assert_eq!(bridge.workers[1].role, "Reviewer");
        assert_eq!(bridge.workers[1].trigger, "auto_on_diff");
        assert_eq!(bridge.workers[1].sandbox, "read-only");
        assert!(bridge.require_shell_approval);
        assert!(!bridge.protected_globs.is_empty());
        assert_eq!(bridge.role, "lead");
    }

    #[test]
    fn bridge_config_serialises_role_extension_path_and_builtin_protected() {
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge = build_bridge_config("s", Path::new("C:/repo"), &[], &cfg);
        bridge.extension_path = "C:/cfg/extensions/mu-bridge.ts".into();
        let v = serde_json::to_value(&bridge).unwrap();
        assert_eq!(v["role"], "lead");
        assert_eq!(v["extensionPath"], "C:/cfg/extensions/mu-bridge.ts");
        let builtin = v["builtinProtected"].as_array().expect("builtinProtected array");
        assert!(!builtin.is_empty());
        assert!(
            builtin
                .iter()
                .any(|p| p.as_str() == Some(MuConfig::config_dir().to_string_lossy().as_ref())),
            "mu's own config dir must be listed: {builtin:?}"
        );
        assert!(v["protectedGlobs"].is_array());
    }

    #[test]
    fn require_bridge_extension_turns_install_failure_into_an_error() {
        let ok = require_bridge_extension(Ok(PathBuf::from("C:/cfg/mu-bridge.ts")));
        assert_eq!(ok.unwrap(), PathBuf::from("C:/cfg/mu-bridge.ts"));
        let err = require_bridge_extension(Err(anyhow::anyhow!("access denied"))).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("permission extension"), "{text}");
        assert!(text.contains("access denied"), "{text}");
    }

    #[test]
    fn card_ids_are_namespaced_and_round_trip() {
        let card = pi_card_id("node-1", "ui-9");
        assert_eq!(card, "node-1/ui-9");
        assert_eq!(pi_raw_id_from_card("node-1", &card), Some("ui-9"));
        // same Pi id in two parallel Pi processes never collides
        assert_ne!(pi_card_id("node-1-w1", "ui-9"), pi_card_id("node-1-w2", "ui-9"));
        // another node's card is not ours, nor is a bare / prefix-only id
        assert_eq!(pi_raw_id_from_card("node-2", &card), None);
        assert_eq!(pi_raw_id_from_card("node-1", "node-1-w1/ui-9"), None);
        assert_eq!(pi_raw_id_from_card("node-1", "ui-9"), None);
        // ids containing separators survive
        let odd = pi_card_id("n/1", "a/b~c");
        assert_eq!(pi_raw_id_from_card("n/1", &odd), Some("a/b~c"));
        // composes with the review tag (the review registry strips its `rv{id}~` prefix first)
        let tagged = crate::backend::review::tag_review_request_id(4, &card);
        let (rid, inner) = crate::backend::review::parse_review_request_id(&tagged).unwrap();
        assert_eq!(rid, 4);
        assert_eq!(pi_raw_id_from_card("node-1", inner), Some("ui-9"));
    }

    fn test_policy_ctx() -> PiPolicyCtx {
        PiPolicyCtx {
            bypass: false,
            require_shell_approval: true,
            auto_approve_readonly: true,
            sandbox: SandboxMode::MainWorkspace,
            protected_globs: vec![".env*".into(), "*.pem".into(), ".git/*".into()],
            builtin_protected: vec![PathBuf::from("C:/mucfg")],
            host: policy::HostEnv::default(),
        }
    }

    fn policy_confirm(id: &str, payload: Value) -> Value {
        json!({
            "type": "extension_ui_request", "id": id, "method": "confirm",
            "title": "mu:policy", "message": payload.to_string()
        })
    }

    /// Runs the loop against `lines`, then lets `drive` answer on the Pi side. Returns the Pi
    /// replies seen before `agent_settled`, plus every event.
    async fn run_policy_script(
        ctx: PiPolicyCtx,
        with_inbox: bool,
        lines: Vec<Value>,
        decisions: Vec<(&'static str, bool)>,
        expected_replies: usize,
    ) -> (Vec<Value>, Vec<AgentEvent>) {
        run_policy_script_dir(ctx, "C:/repo", with_inbox, lines, decisions, expected_replies).await
    }

    async fn run_policy_script_in(
        ctx: PiPolicyCtx,
        working_dir: &str,
        lines: Vec<Value>,
        decisions: Vec<(&'static str, bool)>,
        expected_replies: usize,
    ) -> (Vec<Value>, Vec<AgentEvent>) {
        run_policy_script_dir(ctx, working_dir, true, lines, decisions, expected_replies).await
    }

    /// Feeds `lines` to the loop with no approval channel and then settles; returns the events
    /// and the loop outcome. For tests about what the loop does with Pi's own events.
    async fn run_marker_script(lines: Vec<Value>) -> (Vec<AgentEvent>, RpcLoopOutcome) {
        let (mut cli_in, pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let (mut lead_key, mut pi_sid) = (None, None);
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;
        let mock = tokio::spawn(async move {
            let _keep_reader_open = pi_in;
            for line in lines {
                let _ = pi_out.write_all(format!("{line}\n").as_bytes()).await;
            }
            let _ = pi_out
                .write_all(format!("{}\n", json!({"type": "agent_settled"})).as_bytes())
                .await;
            pi_out
        });
        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            None,
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        let _ = mock.await;
        drop(tx);
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        (events, out)
    }

    async fn run_policy_script_dir(
        ctx: PiPolicyCtx,
        working_dir: &str,
        with_inbox: bool,
        lines: Vec<Value>,
        decisions: Vec<(&'static str, bool)>,
        expected_replies: usize,
    ) -> (Vec<Value>, Vec<AgentEvent>) {
        let (mut cli_in, pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (app_tx, app_rx) = tokio::sync::mpsc::unbounded_channel::<crate::backend::ApprovalDecision>();
        let app_inbox = crate::backend::ApprovalInbox::new(app_rx);
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from(working_dir);
        let mut next_id = 2u64;

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            for line in lines {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
            let mut replies = Vec::new();
            // A card is answered by the user only after the loop emitted it: give it a moment.
            if !decisions.is_empty() {
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            for (id, approved) in decisions {
                app_tx
                    .send(crate::backend::ApprovalDecision {
                        request_id: id.into(),
                        approved,
                    })
                    .unwrap();
            }
            while replies.len() < expected_replies {
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                replies.push(serde_json::from_str::<Value>(&l).unwrap());
            }
            pi_out
                .write_all(format!("{}\n", json!({"type": "agent_settled"})).as_bytes())
                .await
                .unwrap();
            replies
        });

        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            with_inbox.then_some(&*app_inbox),
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &ctx,
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        let replies = mock_pi.await.unwrap();
        drop(tx);
        assert!(out.settled_cleanly);
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        (replies, events)
    }

    fn approvals(events: &[AgentEvent]) -> Vec<&ApprovalRequest> {
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::ApprovalNeeded { request, .. } => Some(request),
                _ => None,
            })
            .collect()
    }

    fn notices(events: &[AgentEvent]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::SystemNotice { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn policy_allow_replies_confirmed_immediately_without_a_card() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![policy_confirm(
                "p1",
                json!({"v": 1, "tool": "bash", "command": "ls -la"}),
            )],
            vec![],
            1,
        )
        .await;
        assert_eq!(replies[0]["type"], "extension_ui_response");
        assert_eq!(replies[0]["id"], "p1");
        assert_eq!(replies[0]["confirmed"], true);
        assert!(approvals(&events).is_empty(), "{events:?}");
        assert!(notices(&events).is_empty());
    }

    #[tokio::test]
    async fn policy_bypass_allows_everything_including_mu_data_without_cards() {
        let mut ctx = test_policy_ctx();
        ctx.bypass = true;
        let (replies, events) = run_policy_script(
            ctx,
            true,
            vec![
                policy_confirm("p1", json!({"v": 1, "tool": "bash", "command": "rm -rf build"})),
                policy_confirm("p2", json!({"v": 1, "tool": "write", "path": ".env"})),
                policy_confirm("p3", json!({"v": 1, "tool": "write", "path": "C:/mucfg/config.toml"})),
            ],
            vec![],
            3,
        )
        .await;
        assert!(replies.iter().all(|r| r["confirmed"] == true), "{replies:?}");
        assert!(approvals(&events).is_empty(), "{events:?}");
    }

    #[tokio::test]
    async fn policy_without_bypass_still_raises_a_dangerous_card_for_builtin_protected() {
        let ctx = test_policy_ctx();
        assert!(!ctx.bypass);
        let (replies, events) = run_policy_script(
            ctx,
            true,
            vec![policy_confirm("p3", json!({"v": 1, "tool": "write", "path": "C:/mucfg/config.toml"}))],
            vec![("n1/p3", false)],
            1,
        )
        .await;
        assert_eq!(replies[0]["id"], "p3");
        assert_eq!(replies[0]["confirmed"], false);
        let cards = approvals(&events);
        assert_eq!(cards.len(), 1);
        assert!(cards[0].dangerous);
        assert!(cards[0].title.contains("Protected Mu data"), "{}", cards[0].title);
        assert_eq!(cards[0].command, "C:/mucfg/config.toml");
    }

    #[tokio::test]
    async fn policy_ask_shows_a_card_with_title_origin_and_relays_the_decision() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![policy_confirm(
                "p7",
                json!({"v": 1, "tool": "fastsh_batch", "cmds": ["ls", "rm -rf build"],
                       "worker": "Worker 2 \u{b7} Coder"}),
            )],
            vec![("n1/p7", true)],
            1,
        )
        .await;
        let cards = approvals(&events);
        assert_eq!(cards.len(), 1, "{events:?}");
        assert_eq!(cards[0].id, "n1/p7");
        assert_eq!(cards[0].title, "Dangerous fastsh batch (2 commands)");
        assert_eq!(cards[0].command, "ls\nrm -rf build");
        assert!(cards[0].dangerous);
        assert_eq!(cards[0].origin, "Worker 2 \u{b7} Coder");
        assert_eq!(replies[0]["id"], "p7");
        assert_eq!(replies[0]["confirmed"], true);
    }

    #[tokio::test]
    async fn policy_ask_declined_by_user_replies_false() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![policy_confirm("p8", json!({"v": 1, "tool": "bash", "command": "make deploy"}))],
            vec![("n1/p8", false)],
            1,
        )
        .await;
        let cards = approvals(&events);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Approve shell command");
        assert_eq!(cards[0].origin, "");
        assert_eq!(replies[0]["confirmed"], false);
    }

    #[tokio::test]
    async fn policy_deny_replies_false_with_one_notice_per_reason() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![
                policy_confirm("d1", json!({"v": 1, "tool": "write", "path": "a.txt", "sandbox": "read-only"})),
                policy_confirm("d2", json!({"v": 1, "tool": "write", "path": "b.txt", "sandbox": "read-only"})),
                policy_confirm("d3", json!({"v": 1, "tool": "bash", "command": "rm x", "sandbox": "read-only"})),
            ],
            vec![],
            3,
        )
        .await;
        assert!(replies.iter().all(|r| r["confirmed"] == false));
        assert!(approvals(&events).is_empty());
        let n = notices(&events);
        assert_eq!(n.len(), 2, "same category twice -> one notice: {n:?}");
        assert!(n[0].contains("blocked write"), "{n:?}");
        assert!(n[1].contains("blocked mutating"), "{n:?}");
    }

    #[tokio::test]
    async fn policy_protected_glob_file_access_is_a_plain_card_not_a_refusal() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![
                policy_confirm("g1", json!({"v": 1, "tool": "write", "path": ".env"})),
                policy_confirm("g2", json!({"v": 1, "tool": "read", "path": "keys/a.pem"})),
            ],
            vec![("n1/g1", true), ("n1/g2", false)],
            2,
        )
        .await;
        let cards = approvals(&events);
        assert_eq!(cards.len(), 2, "{events:?}");
        assert!(cards.iter().all(|c| !c.dangerous));
        assert!(cards[0].title.starts_with("Protected path edit"), "{}", cards[0].title);
        assert!(cards[1].title.starts_with("Protected path read"), "{}", cards[1].title);
        let by_id = |id: &str| replies.iter().find(|r| r["id"] == id).unwrap()["confirmed"].clone();
        assert_eq!(by_id("g1"), true);
        assert_eq!(by_id("g2"), false);
        assert!(notices(&events).is_empty());
    }

    #[tokio::test]
    async fn policy_read_only_unknown_card_is_not_dangerous_and_mu_data_is_dangerous_only_without_bypass() {
        let mut ctx = test_policy_ctx();
        ctx.sandbox = SandboxMode::ReadOnly;
        ctx.bypass = true;
        let (replies, events) = run_policy_script(
            ctx,
            true,
            vec![policy_confirm("r1", json!({"v": 1, "tool": "bash", "command": "make deploy"}))],
            vec![("n1/r1", false)],
            1,
        )
        .await;
        let cards = approvals(&events);
        assert_eq!(cards.len(), 1);
        assert!(!cards[0].dangerous, "{:?}", cards[0]);
        assert!(cards[0].title.contains("Read-only"), "{}", cards[0].title);
        assert_eq!(replies[0]["confirmed"], false);

        // Under read-only + bypass, reading mu's own config is auto-allowed (full access).
        let mut ctx = test_policy_ctx();
        ctx.sandbox = SandboxMode::ReadOnly;
        ctx.bypass = true;
        let (replies, events) = run_policy_script(
            ctx,
            true,
            vec![policy_confirm("r2", json!({"v": 1, "tool": "read", "path": "C:/mucfg/config.toml"}))],
            vec![],
            1,
        )
        .await;
        assert!(approvals(&events).is_empty(), "{events:?}");
        assert_eq!(replies[0]["confirmed"], true);

        // Without bypass it stays a dangerous card.
        let mut ctx = test_policy_ctx();
        ctx.sandbox = SandboxMode::ReadOnly;
        ctx.bypass = false;
        let (replies, events) = run_policy_script(
            ctx,
            true,
            vec![policy_confirm("r2", json!({"v": 1, "tool": "read", "path": "C:/mucfg/config.toml"}))],
            vec![("n1/r2", false)],
            1,
        )
        .await;
        let cards = approvals(&events);
        assert_eq!(cards.len(), 1, "{events:?}");
        assert!(cards[0].dangerous, "{:?}", cards[0]);
        assert_eq!(replies[0]["confirmed"], false);
    }

    #[tokio::test]
    async fn policy_paths_are_resolved_against_the_stage_working_directory() {
        // The stage runs in C:/mucfg/sub (inside mu's config), so a relative write is protected.
        let (replies, events) = run_policy_script_in(
            test_policy_ctx(),
            "C:/mucfg/sub",
            vec![
                policy_confirm("c1", json!({"v": 1, "tool": "write", "path": "x.txt"})),
                policy_confirm("c2", json!({"v": 1, "tool": "write", "path": "../../repo/x.txt"})),
            ],
            vec![("n1/c1", false)],
            2,
        )
        .await;
        let cards = approvals(&events);
        assert_eq!(cards.len(), 1, "{events:?}");
        assert!(cards[0].dangerous);
        assert!(cards[0].title.contains("Protected Mu data"), "{}", cards[0].title);
        let by_id = |id: &str| replies.iter().find(|r| r["id"] == id).unwrap()["confirmed"].clone();
        assert_eq!(by_id("c1"), false);
        assert_eq!(by_id("c2"), true);
    }

    #[test]
    fn denial_notices_are_keyed_by_category_and_capped() {
        let mut seen = HashSet::new();
        assert!(should_announce_denial(&mut seen, "Blocked edit on \"a\" (x)"));
        assert!(!should_announce_denial(&mut seen, "Blocked edit on \"b\" (y)"));
        for i in 0..100 {
            let reason = format!("category {i} (detail)");
            let _ = should_announce_denial(&mut seen, &reason);
        }
        assert_eq!(seen.len(), MAX_ANNOUNCED_DENIALS);
        assert!(!should_announce_denial(&mut seen, "one more brand new category"));
    }

    #[tokio::test]
    async fn a_gated_tool_that_runs_without_the_extension_ever_speaking_aborts_the_stage() {
        let ended_ok = json!({"type": "tool_execution_end", "toolCallId": "t1", "toolName": "bash",
                              "result": {"content": []}, "isError": false});
        let (events, out) = run_marker_script(vec![ended_ok.clone()]).await;
        assert!(!out.settled_cleanly);
        assert!(!out.handle_healthy);
        assert!(
            events.iter().any(|e| matches!(e, AgentEvent::StageError { message, .. } if message.contains("permission extension"))),
            "{events:?}"
        );

        // The ready marker, or any policy question, proves the extension is loaded.
        let ready = json!({"type": "extension_ui_request", "id": "s1", "method": "setStatus",
                           "statusKey": "mu-guard", "statusText": "mu-guard:ready"});
        let (events, out) = run_marker_script(vec![ready, ended_ok.clone()]).await;
        assert!(out.settled_cleanly, "{events:?}");
        let ask = policy_confirm("q1", json!({"v": 1, "tool": "bash", "command": "ls"}));
        let (events, out) = run_marker_script(vec![ask, ended_ok.clone()]).await;
        assert!(out.settled_cleanly, "{events:?}");
        // A failed tool, or a tool that is not gated, never triggers it.
        let failed = json!({"type": "tool_execution_end", "toolCallId": "t2", "toolName": "bash",
                            "result": {}, "isError": true});
        let other = json!({"type": "tool_execution_end", "toolCallId": "t3", "toolName": "grep",
                           "result": {}, "isError": false});
        let (events, out) = run_marker_script(vec![failed, other]).await;
        assert!(out.settled_cleanly, "{events:?}");
        // A spoofed marker in some other UI request does not count.
        let spoof = json!({"type": "extension_ui_request", "id": "s2", "method": "notify",
                           "message": "mu-guard:ready", "statusKey": "mu-guard"});
        let (_, out) = run_marker_script(vec![spoof, ended_ok]).await;
        assert!(!out.settled_cleanly);
    }

    #[tokio::test]
    async fn policy_worker_read_only_sandbox_claim_denies_mutations() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![policy_confirm(
                "w1",
                json!({"v": 1, "tool": "bash", "command": "rm x", "sandbox": "read-only",
                       "worker": "Worker 1 \u{b7} Reviewer"}),
            )],
            vec![],
            1,
        )
        .await;
        assert_eq!(replies[0]["confirmed"], false);
        assert!(approvals(&events).is_empty());
        assert!(notices(&events)[0].starts_with("Worker 1 \u{b7} Reviewer: "), "{:?}", notices(&events));
    }

    #[tokio::test]
    async fn policy_without_an_approval_channel_denies_asks_but_still_allows_allows() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            false,
            vec![
                policy_confirm("a1", json!({"v": 1, "tool": "bash", "command": "make deploy"})),
                policy_confirm("a2", json!({"v": 1, "tool": "bash", "command": "ls"})),
            ],
            vec![],
            2,
        )
        .await;
        assert_eq!(replies[0]["confirmed"], false);
        assert_eq!(replies[1]["confirmed"], true);
        assert!(approvals(&events).is_empty());
    }

    #[tokio::test]
    async fn malformed_policy_payload_is_refused_without_a_card() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![
                json!({"type": "extension_ui_request", "id": "m1", "method": "confirm",
                       "title": "mu:policy", "message": "rm -rf /"}),
                policy_confirm("m2", json!({"v": 1, "tool": "teleport", "path": "x"})),
            ],
            vec![],
            2,
        )
        .await;
        assert_eq!(replies[0]["confirmed"], false);
        assert_eq!(replies[1]["confirmed"], false);
        assert!(approvals(&events).is_empty());
    }

    #[tokio::test]
    async fn legacy_confirm_titles_still_show_cards_unchanged() {
        let (replies, events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![json!({"type": "extension_ui_request", "id": "ui-3", "method": "confirm",
                        "title": "Computer Use: Desktop Click", "message": "left click at (1, 2)"})],
            vec![("n1/ui-3", true)],
            1,
        )
        .await;
        let cards = approvals(&events);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, "n1/ui-3");
        assert_eq!(cards[0].title, "Computer Use: Desktop Click");
        assert_eq!(cards[0].command, "left click at (1, 2)");
        assert!(!cards[0].dangerous);
        assert_eq!(replies[0]["id"], "ui-3");
        assert_eq!(replies[0]["confirmed"], true);
    }

    #[tokio::test]
    async fn parallel_pi_processes_with_the_same_pi_id_get_distinct_cards() {
        // Same raw id "ui-1" from two stages: their cards differ, and a decision for one node's
        // card never answers the other node's pending request.
        assert_ne!(pi_card_id("a", "ui-1"), pi_card_id("b", "ui-1"));
        let (replies, _events) = run_policy_script(
            test_policy_ctx(),
            true,
            vec![json!({"type": "extension_ui_request", "id": "ui-1", "method": "confirm",
                        "title": "Run", "message": "ls"})],
            // first a decision for another node's card (ignored), then ours
            vec![("other/ui-1", false), ("n1/ui-1", true)],
            1,
        )
        .await;
        assert_eq!(replies[0]["confirmed"], true);
    }

    #[tokio::test]
    async fn cancel_with_a_pending_policy_card_answers_it_cancelled() {
        let (mut cli_in, pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_app_tx, app_rx) = tokio::sync::mpsc::unbounded_channel::<crate::backend::ApprovalDecision>();
        let app_inbox = crate::backend::ApprovalInbox::new(app_rx);
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;
        let ctx = test_policy_ctx();

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            let line = policy_confirm("c1", json!({"v": 1, "tool": "bash", "command": "make deploy"}));
            pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            let mut l = String::new();
            r.read_line(&mut l).await.unwrap();
            let v: Value = serde_json::from_str(&l).unwrap();
            assert_eq!(v["type"], "extension_ui_response");
            assert_eq!(v["id"], "c1");
            assert_eq!(v["cancelled"], true);
            let mut l2 = String::new();
            r.read_line(&mut l2).await.unwrap();
            let v2: Value = serde_json::from_str(&l2).unwrap();
            assert_eq!(v2["type"], "abort");
        });

        let cancel_tx = std::sync::Arc::new(cancel_tx);
        let cancel_for_driver = cancel_tx.clone();
        let driver = tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if matches!(ev, AgentEvent::ApprovalNeeded { .. }) {
                    cancel_for_driver.send(true).unwrap();
                    return;
                }
            }
        });
        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            Some(&*app_inbox),
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &ctx,
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        assert!(out.was_cancelled);
        mock_pi.await.unwrap();
        drop(tx);
        driver.await.unwrap();
    }

    #[test]
    fn formats_rpc_extension_ui_responses() {
        let confirm = PendingUiRequest {
            id: "req-1".into(),
            kind: PendingUiKind::Confirm,
        };
        let ok = format_ui_response(&confirm, true, false);
        assert_eq!(ok["type"], "extension_ui_response");
        assert_eq!(ok["id"], "req-1");
        assert_eq!(ok["confirmed"], true);

        let denied = format_ui_response(&confirm, false, false);
        assert_eq!(denied["confirmed"], false);

        let cancelled = format_ui_response(&confirm, false, true);
        assert_eq!(cancelled["cancelled"], true);
    }

    #[test]
    fn parses_pi_streaming_text_workers_and_token_usage() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

        parse_pi_json(
            &json!({"type":"session","id":"sess-42"}),
            "s1",
            "n1",
            true,
            &tx,
        );
        parse_pi_json(
            &json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"hello "}}),
            "s1",
            "n1",
            true,
            &tx,
        );
        parse_pi_json(
            &json!({"type":"tool_execution_start","toolCallId":"call_1","toolName":"spawn_workers","args":{"tasks":[{"task":"a"},{"task":"b"}]}}),
            "s1",
            "n1",
            true,
            &tx,
        );
        parse_pi_json(
            &json!({
                "type":"tool_execution_end",
                "toolCallId":"call_1",
                "toolName":"spawn_workers",
                "result":{
                    "details":{
                        "summaryLines":["#1 Worker [done · 300 tok] — a","#2 Worker [done · 250 tok] — b"],
                        "usage":{"input":400,"output":150,"cacheRead":50}
                    }
                }
            }),
            "s1",
            "n1",
            true,
            &tx,
        );

        assert!(matches!(rx.try_recv(), Ok(AgentEvent::MemoryBound { handle: MemoryHandle::Pi(id), .. }) if id == "sess-42"));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::TextDelta { delta, .. }) if delta == "hello "));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::ToolUpsert { tool_id, verb, auto_expand, .. }) if tool_id == "call_1" && verb == "Workers" && auto_expand));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::ToolUpsert { tool_id, preview, .. }) if tool_id == "call_1" && preview.len() == 2));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::TokenUsage { usage, .. }) if usage.total() == 550 && usage.cache_read_tokens == 50));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::ToolEnded { tool_id, node_id, .. }) if tool_id == "call_1" && node_id == "n1"));
    }

    #[test]
    fn tool_execution_end_emits_tool_ended_after_blocked_upsert() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        parse_pi_json(
            &json!({"type":"tool_execution_end","toolCallId":"c9","toolName":"bash","isError":true,
                "result":{"content":[{"text":"blocked by policy"}]}}),
            "s1", "n1", true, &tx,
        );
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::ToolUpsert { verb, .. }) if verb == "bash (blocked)"));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::ToolEnded { tool_id, .. }) if tool_id == "c9"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn serializes_image_attachments_for_pi_rpc() {
        let imgs = vec![ImageAttachment {
            name: "image-1.png".into(),
            mime_type: "image/png".into(),
            base64_data: "AAAA".into(),
            file_path: None,
        }];
        let json = pi_images_json(&imgs);
        assert_eq!(json.len(), 1);
        assert_eq!(json[0]["type"], "image");
        assert_eq!(json[0]["mimeType"], "image/png");
        assert_eq!(json[0]["data"], "AAAA");
    }

    #[test]
    fn builds_prompt_commands_with_optional_streaming_behavior_and_images() {
        let plain = build_prompt_command("p1", "hello", &[], None);
        assert_eq!(plain["id"], "p1");
        assert_eq!(plain["type"], "prompt");
        assert_eq!(plain["message"], "hello");
        assert!(plain.get("streamingBehavior").is_none());
        assert!(plain.get("images").is_none());

        let steer = build_prompt_command("p2", "pivot", &[], Some("steer"));
        assert_eq!(steer["streamingBehavior"], "steer");

        let imgs = vec![ImageAttachment {
            name: "a.png".into(),
            mime_type: "image/png".into(),
            base64_data: "BBBB".into(),
            file_path: None,
        }];
        let fu = build_prompt_command("p3", "next", &imgs, Some("followUp"));
        assert_eq!(fu["streamingBehavior"], "followUp");
        assert_eq!(fu["images"][0]["data"], "BBBB");
    }

    #[test]
    fn pop_matching_mid_cmd_handles_out_of_order_steer_and_fifo_fallback() {
        let mut pending = VecDeque::new();
        pending.push_back((
            "mu-fu-1".to_string(),
            true,
            RpcUserCommand::FollowUp {
                message: "later".into(),
                images: vec![],
            },
        ));
        pending.push_back((
            "mu-steer-2".to_string(),
            false,
            RpcUserCommand::Steer {
                message: "now".into(),
                images: vec![],
            },
        ));

        let steer_msg = json!({
            "type": "message_start",
            "message": {
                "role": "user",
                "content": [{"type": "text", "text": "now"}]
            }
        });
        let popped = pop_matching_mid_cmd(&mut pending, &steer_msg).unwrap();
        assert_eq!(popped.0, "mu-steer-2");
        assert!(!popped.1);

        let fallback_msg = json!({"type": "message_start", "message": {"role": "user"}});
        let popped2 = pop_matching_mid_cmd(&mut pending, &fallback_msg).unwrap();
        assert_eq!(popped2.0, "mu-fu-1");
        assert!(popped2.1);
    }

    #[tokio::test]
    async fn prepare_warm_stream_handles_model_thinking_and_failure_fallback() {
        // 1. Model + thinking mismatch sends set_model and set_thinking_level before prompt
        let (mut cli_in, pi_in) = tokio::io::duplex(4096);
        let (mut pi_out, cli_out) = tokio::io::duplex(4096);
        let mut reader = BufReader::new(cli_out);
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            let mut line = String::new();
            r.read_line(&mut line).await.unwrap();
            let req1: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req1["type"], "set_model");
            assert_eq!(req1["provider"], "openai-codex");
            assert_eq!(req1["modelId"], "gpt-6.2-sol");
            let resp1 = json!({"type": "response", "id": req1["id"], "success": true});
            pi_out
                .write_all(format!("{resp1}\n").as_bytes())
                .await
                .unwrap();

            line.clear();
            r.read_line(&mut line).await.unwrap();
            let req2: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req2["type"], "set_thinking_level");
            assert_eq!(req2["level"], "xhigh");
            let resp2 = json!({"type": "response", "id": req2["id"], "success": true});
            pi_out
                .write_all(format!("{resp2}\n").as_bytes())
                .await
                .unwrap();

            line.clear();
            r.read_line(&mut line).await.unwrap();
            let req3: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req3["type"], "prompt");
            assert_eq!(req3["message"], "hi warm");
        });

        let mut prov = "anthropic".to_string();
        let mut model = "claude-opus-5-5".to_string();
        let mut thinking = "high".to_string();
        let mut next_id = 10u64;
        let res = prepare_warm_stream(
            &mut cli_in,
            &mut reader,
            &mut prov,
            &mut model,
            &mut thinking,
            &mut next_id,
            "openai-codex",
            "gpt-6.2-sol",
            "xhigh",
            "hi warm",
            &[],
            &mut cancel_rx,
        )
        .await;
        assert!(matches!(res, WarmPrepareResult::Ready(_)));
        assert_eq!(prov, "openai-codex");
        assert_eq!(model, "gpt-6.2-sol");
        assert_eq!(thinking, "xhigh");
        mock_pi.await.unwrap();

        // 2. set_model returning success: false returns WarmPrepareResult::Failed
        let (mut cli_in2, pi_in2) = tokio::io::duplex(4096);
        let (mut pi_out2, cli_out2) = tokio::io::duplex(4096);
        let mut reader2 = BufReader::new(cli_out2);
        let mock_pi2 = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in2);
            let mut line = String::new();
            r.read_line(&mut line).await.unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            let resp = json!({"type": "response", "id": req["id"], "success": false});
            pi_out2
                .write_all(format!("{resp}\n").as_bytes())
                .await
                .unwrap();
        });
        let mut prov2 = "anthropic".to_string();
        let mut model2 = "claude-opus-5-5".to_string();
        let mut thinking2 = "high".to_string();
        let mut next_id2 = 1u64;
        let res2 = prepare_warm_stream(
            &mut cli_in2,
            &mut reader2,
            &mut prov2,
            &mut model2,
            &mut thinking2,
            &mut next_id2,
            "openai-codex",
            "gpt-6.2-sol",
            "high",
            "hi",
            &[],
            &mut cancel_rx,
        )
        .await;
        assert_eq!(res2, WarmPrepareResult::Failed);
        mock_pi2.await.unwrap();
    }

    #[tokio::test]
    async fn steer_cancels_pending_ui_dialog_and_rotates_turn_nodes() {
        let (mut cli_in, pi_in) = tokio::io::duplex(8192);
        let (mut pi_out, cli_out) = tokio::io::duplex(8192);
        let mut reader = BufReader::new(cli_out);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_app_tx, app_rx) = tokio::sync::mpsc::unbounded_channel::<crate::backend::ApprovalDecision>();
        let app_inbox = crate::backend::ApprovalInbox::new(app_rx);
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);

        let mut base_node = AgentNode::new_subagent();
        base_node.id = "node-1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = Some("pi-s1".to_string());
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            // Initial user message + text + blocking confirm UI dialog
            for line in [
                json!({"type": "message_start", "message": {"role": "user", "content": "start"}}),
                json!({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": "working..."}}),
                json!({"type": "extension_ui_request", "id": "ui-9", "method": "confirm", "title": "Run shell", "message": "rm -rf tmp"}),
            ] {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }

            // Must receive cancelled UI response BEFORE steer prompt!
            let mut l1 = String::new();
            r.read_line(&mut l1).await.unwrap();
            let v1: Value = serde_json::from_str(&l1).unwrap();
            assert_eq!(v1["type"], "extension_ui_response");
            assert_eq!(v1["id"], "ui-9");
            assert_eq!(v1["cancelled"], true);

            let mut l2 = String::new();
            r.read_line(&mut l2).await.unwrap();
            let v2: Value = serde_json::from_str(&l2).unwrap();
            assert_eq!(v2["type"], "prompt");
            assert_eq!(v2["streamingBehavior"], "steer");
            assert_eq!(v2["message"], "stop and pivot");

            for line in [
                json!({"type": "response", "id": v2["id"], "success": true, "data": {"disposition": "queued"}}),
                json!({"type": "message_start", "message": {"role": "user", "content": "stop and pivot"}}),
                json!({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": "pivoted!"}}),
                json!({"type": "agent_settled"}),
            ] {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
        });

        let (out, events) = tokio::join!(
            async {
                let out = run_pi_rpc_loop(
                    &mut cli_in,
                    &mut reader,
                    "s1",
                    &base_node,
                    true,
                    &tx,
                    Some(&*app_inbox),
                    Some(&mut cmd_rx),
                    &mut cancel_rx,
                    None,
                    "mu-prompt-2",
                    &mut next_id,
                    &mut pi_sid,
                    &mut wd,
                    &mut lead_key,
                    &mut bridge_cfg,
                    &test_policy_ctx(),
                    IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
                )
                .await;
                drop(tx);
                out
            },
            async move {
                let mut collected = Vec::new();
                while let Some(ev) = rx.recv().await {
                    if matches!(ev, AgentEvent::ApprovalNeeded { .. }) {
                        cmd_tx
                            .send(RpcUserCommand::Steer {
                                message: "stop and pivot".into(),
                                images: vec![],
                            })
                            .unwrap();
                    }
                    collected.push(ev);
                }
                collected
            }
        );

        mock_pi.await.unwrap();
        assert_eq!(out.active_node_id, "node-1-m1");
        assert!(out.settled_cleanly);
        assert!(out.handle_healthy);
        assert!(!out.was_cancelled);
        assert!(out.unconsumed_commands.is_empty());

        assert!(matches!(events[0], AgentEvent::TextDelta { ref node_id, ref delta, .. } if node_id == "node-1" && delta == "working..."));
        assert!(matches!(events[1], AgentEvent::ApprovalNeeded { .. }));
        assert!(matches!(events[2], AgentEvent::StageFinished { ref node_id, .. } if node_id == "node-1"));
        assert!(!events.iter().any(|e| matches!(e, AgentEvent::QueueConsumed { .. })));
        assert!(matches!(events[3], AgentEvent::StageStarted { ref node, .. } if node.id == "node-1-m1"));
        assert!(matches!(events[4], AgentEvent::TextDelta { ref node_id, ref delta, .. } if node_id == "node-1-m1" && delta == "pivoted!"));
    }

    #[tokio::test]
    async fn followup_clears_queue_on_agent_settled_and_handles_workspace_switch() {
        let (mut cli_in, pi_in) = tokio::io::duplex(8192);
        let (mut pi_out, cli_out) = tokio::io::duplex(8192);
        let mut reader = BufReader::new(cli_out);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);

        let mut base_node = AgentNode::new_subagent();
        base_node.id = "lead-1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repoA"), &[], &cfg);
        let initial_hash = hash_str(&serde_json::to_string(&bridge_cfg).unwrap());
        let mut lead_key = Some(PiLeadKey {
            bin: "pi".into(),
            working_dir: PathBuf::from("C:/repoA"),
            read_only: false,
            no_context_files: false,
            ultracode: false,
            bridge_cfg_hash: initial_hash,
            extra_flags: String::new(),
        });
        let mut pi_sid = Some("pi-s1".to_string());
        let mut wd = PathBuf::from("C:/repoA");
        let mut next_id = 2u64;

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            pi_out
                .write_all(
                    format!(
                        "{}\n",
                        json!({"type": "message_start", "message": {"role": "user", "content": "init"}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();

            // Send FollowUp #1 (rejected -> unconsumed)
            cmd_tx
                .send(RpcUserCommand::FollowUp {
                    message: "fu-rejected".into(),
                    images: vec![],
                })
                .unwrap();
            let mut l1 = String::new();
            r.read_line(&mut l1).await.unwrap();
            let v1: Value = serde_json::from_str(&l1).unwrap();
            pi_out
                .write_all(
                    format!(
                        "{}\n",
                        json!({"type": "response", "id": v1["id"], "success": false, "error": "busy"})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();

            // Send FollowUp #2 (handled immediately)
            cmd_tx
                .send(RpcUserCommand::FollowUp {
                    message: "/compact".into(),
                    images: vec![],
                })
                .unwrap();
            let mut l2 = String::new();
            r.read_line(&mut l2).await.unwrap();
            let v2: Value = serde_json::from_str(&l2).unwrap();
            pi_out
                .write_all(
                    format!(
                        "{}\n",
                        json!({"type": "response", "id": v2["id"], "success": true, "data": {"disposition": "handled"}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();

            // Send FollowUp #3 (queued and actually executed via message_start)
            cmd_tx
                .send(RpcUserCommand::FollowUp {
                    message: "fu-run".into(),
                    images: vec![],
                })
                .unwrap();
            let mut l3 = String::new();
            r.read_line(&mut l3).await.unwrap();
            let v3: Value = serde_json::from_str(&l3).unwrap();
            for line in [
                json!({"type": "response", "id": v3["id"], "success": true, "data": {"disposition": "queued"}}),
                json!({"type": "message_start", "message": {"role": "user", "content": "fu-run"}}),
                json!({
                    "type": "tool_execution_end",
                    "toolCallId": "t-ws",
                    "toolName": "switch_workspace",
                    "result": {"details": {"workspaceSwitched": "C:/repoB"}}
                }),
            ] {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }

            // Send FollowUp #4 right before agent_settled
            cmd_tx
                .send(RpcUserCommand::FollowUp {
                    message: "fu-leftover".into(),
                    images: vec![],
                })
                .unwrap();
            let mut l4 = String::new();
            r.read_line(&mut l4).await.unwrap();
            let v4: Value = serde_json::from_str(&l4).unwrap();
            assert_eq!(v4["streamingBehavior"], "followUp");

            pi_out
                .write_all(
                    format!(
                        "{}\n{}\n",
                        json!({"type": "response", "id": v4["id"], "success": true, "data": {"disposition": "queued"}}),
                        json!({"type": "agent_settled"})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();

            let mut l5 = String::new();
            r.read_line(&mut l5).await.unwrap();
            let v5: Value = serde_json::from_str(&l5).unwrap();
            assert_eq!(v5["type"], "clear_queue");
            pi_out
                .write_all(
                    format!(
                        "{}\n",
                        json!({"type": "response", "id": v5["id"], "success": true})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });

        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            true,
            &tx,
            None,
            Some(&mut cmd_rx),
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;

        mock_pi.await.unwrap();
        assert_eq!(out.active_node_id, "lead-1-m1");
        assert!(out.settled_cleanly);
        assert!(out.handle_healthy);
        assert_eq!(wd, PathBuf::from("C:/repoB"));
        let key = lead_key.unwrap();
        assert_eq!(key.working_dir, PathBuf::from("C:/repoB"));
        let expected_cfg = build_bridge_config("s1", Path::new("C:/repoB"), &[], &cfg);
        let expected_hash = hash_str(&serde_json::to_string(&expected_cfg).unwrap());
        assert_eq!(key.bridge_cfg_hash, expected_hash);

        // Both fu-rejected and fu-leftover were returned without loss
        assert_eq!(out.unconsumed_commands.len(), 2);
        assert!(matches!(&out.unconsumed_commands[0], RpcUserCommand::FollowUp { message, .. } if message == "fu-rejected"));
        assert!(matches!(&out.unconsumed_commands[1], RpcUserCommand::FollowUp { message, .. } if message == "fu-leftover"));

        // FollowUp #2 (handled) and FollowUp #3 (message_start) each emitted QueueConsumed
        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        let queue_consumed_count = events
            .iter()
            .filter(|e| matches!(e, AgentEvent::QueueConsumed { .. }))
            .count();
        assert_eq!(queue_consumed_count, 2);
        assert!(events.iter().any(|e| matches!(e, AgentEvent::StageStarted { node, .. } if node.id == "lead-1-m1")));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::WorkspaceChanged { path, .. } if path == "C:/repoB")));
    }

    /// Feeds `lines` (one JSON object per line) to `run_pi_rpc_loop` and returns every event.
    async fn run_script(lines: Vec<Value>) -> Vec<AgentEvent> {
        let (mut cli_in, _pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;
        for line in lines {
            pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        }
        let _ = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            None,
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        drop(tx);
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        events
    }

    #[test]
    fn pi_pool_state_truth_table() {
        assert_eq!(pi_pool_state(true, true), PoolState::Warm);
        assert_eq!(pi_pool_state(true, false), PoolState::Warm);
        assert_eq!(pi_pool_state(false, true), PoolState::Cold);
        assert_eq!(pi_pool_state(false, false), PoolState::NotPooled);
    }

    #[tokio::test]
    async fn rpc_loop_records_first_line_and_first_text_marks() {
        async fn run(lines: Vec<Value>) -> RpcLoopOutcome {
            let (mut cli_in, _pi_in) = tokio::io::duplex(65536);
            let (mut pi_out, cli_out) = tokio::io::duplex(65536);
            let mut reader = BufReader::new(cli_out);
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let (_cancel_tx, mut cancel_rx) = watch::channel(false);
            let mut base_node = AgentNode::new_subagent();
            base_node.id = "n1".into();
            let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
            let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
            let mut lead_key = None;
            let mut pi_sid = None;
            let mut wd = PathBuf::from("C:/repo");
            let mut next_id = 2u64;
            for line in lines {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
            run_pi_rpc_loop(
                &mut cli_in,
                &mut reader,
                "s1",
                &base_node,
                false,
                &tx,
                None,
                None,
                &mut cancel_rx,
                None,
                "mu-prompt-2",
                &mut next_id,
                &mut pi_sid,
                &mut wd,
                &mut lead_key,
                &mut bridge_cfg,
                &test_policy_ctx(),
                IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
            )
            .await
        }

        let with_text = run(vec![
            json!({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": "hi"}}),
            json!({"type": "agent_settled"}),
        ])
        .await;
        let line = with_text.first_line_at.expect("first line mark");
        let text = with_text.first_text_at.expect("first text mark");
        assert!(text >= line);

        let no_text = run(vec![json!({"type": "agent_settled"})]).await;
        assert!(no_text.first_line_at.is_some());
        assert!(no_text.first_text_at.is_none());
    }

    /// Runs the loop over `lines` followed by EOF (Pi exiting), optionally already cancelled.
    async fn run_until_eof(lines: Vec<Value>, cancelled: bool) -> (RpcLoopOutcome, Vec<AgentEvent>) {
        let (mut cli_in, _pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        if cancelled {
            cancel_tx.send(true).unwrap();
        }
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;
        for line in lines {
            pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        }
        drop(pi_out);
        let outcome = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            None,
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        (outcome, events)
    }

    #[tokio::test]
    async fn loop_ending_with_no_output_is_flagged_silent() {
        let (outcome, events) = run_until_eof(vec![], false).await;
        assert!(outcome.ended_silently);
        assert!(stage_errors(&events).is_empty(), "the stage reports it, not the loop");
        // Handshake chatter alone is still silence.
        let (outcome, _) = run_until_eof(
            vec![
                json!({"type": "response", "id": "mu-state-1", "success": true, "data": {"sessionId": "x"}}),
                json!({"type": "agent_start"}),
            ],
            false,
        )
        .await;
        assert!(outcome.ended_silently);
    }

    #[tokio::test]
    async fn silent_flag_is_off_after_settle_cancel_text_or_error() {
        let (settled, _) = run_until_eof(vec![json!({"type": "agent_settled"})], false).await;
        assert!(!settled.ended_silently);

        let (cancelled, _) = run_until_eof(vec![], true).await;
        assert!(!cancelled.ended_silently);

        let (texted, _) = run_until_eof(
            vec![json!({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": "hi"}})],
            false,
        )
        .await;
        assert!(!texted.ended_silently);

        let (tooled, _) = run_until_eof(
            vec![json!({"type": "tool_execution_start", "toolCallId": "c1", "toolName": "read", "args": {}})],
            false,
        )
        .await;
        assert!(!tooled.ended_silently);

        let (errored, events) = run_until_eof(
            vec![json!({"type": "response", "id": "mu-prompt-2", "success": false, "error": "bad"})],
            false,
        )
        .await;
        assert!(!errored.ended_silently);
        assert_eq!(stage_errors(&events).len(), 1);
    }

    #[test]
    fn silent_exit_message_covers_exit_zero_nonzero_and_stderr_tail() {
        let zero = pi_silent_exit_message(Some("exit code: 0"), "boom line", false);
        assert!(zero.contains("status exit code: 0") && zero.contains("before producing any output"));
        assert!(zero.ends_with(": boom line"));
        let nonzero = pi_silent_exit_message(Some("exit code: 3"), "oops", false);
        assert!(nonzero.contains("exit code: 3") && nonzero.contains("oops"));
        assert!(pi_silent_exit_message(None, "", false).contains("before producing any output"));
        let mismatch = pi_silent_exit_message(
            Some("exit code: 0"),
            "Session found in different project: C:\\x\nFork this session into current directory? [y/N]\nAborted.",
            false,
        );
        assert!(mismatch.contains("different project folder"));
        assert!(mismatch.contains("Aborted."));
    }

    #[test]
    fn working_dir_comparison_normalises_spelling() {
        assert!(same_working_dir(Path::new("C:/a/b"), Path::new("C:\\a\\b\\")));
        assert!(same_working_dir(Path::new(r"\\?\C:\a\b"), Path::new("C:/a/b")));
        assert!(!same_working_dir(Path::new("C:/a/b"), Path::new("C:/a/c")));
        assert!(!same_working_dir(Path::new("C:/a/b"), Path::new("C:/a/b/c")));
        if cfg!(windows) {
            assert!(same_working_dir(Path::new("C:/Users/X"), Path::new("c:/users/x")));
        }
        // Existing folders compare by their canonical form.
        let dir = std::env::temp_dir();
        assert!(same_working_dir(&dir, &dir.join(".")));
    }

    #[test]
    fn resume_decision_follows_recorded_session_cwd() {
        let root = std::env::temp_dir().join(format!("mu-pi-resume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let write = |sid: &str, header: &str| {
            std::fs::write(root.join(format!("2026-01-01T00-00-00Z_{sid}.jsonl")), format!("{header}\n{{}}\n")).unwrap();
        };
        write("same", r#"{"type":"session","id":"same","cwd":"C:\\proj\\a"}"#);
        write("moved", r#"{"type":"session","id":"moved","cwd":"C:\\Users\\x\\scratch"}"#);
        write("garbage", "not json");
        write("nocwd", r#"{"type":"session","id":"nocwd"}"#);

        let wd = Path::new("C:/proj/a/");
        assert!(pi_session_resumable(&root, "same", wd));
        assert!(!pi_session_resumable(&root, "moved", wd));
        assert!(!pi_session_resumable(&root, "garbage", wd));
        assert!(!pi_session_resumable(&root, "nocwd", wd));
        assert!(!pi_session_resumable(&root, "missing", wd));
        assert!(!pi_session_resumable(&root, "", wd));
        assert!(!pi_session_resumable(&root.join("nope"), "same", wd));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fresh_session_drops_session_arg_and_carries_recap_and_notice() {
        let node = AgentNode::new_subagent();
        let dir = PathBuf::from("sessions");
        let mut mem = SessionMemory::default();
        mem.pi_session_id = Some("old".into());
        let resumed = build_pi_args(&node, Some(&mem), Some(&dir), None, false, "", "anthropic");
        assert!(resumed.contains(&"--session".to_string()));
        // The fallback hands `spawn_cold_pi_session` a memory without the id.
        mem.pi_session_id = None;
        let fresh = build_pi_args(&node, Some(&mem), Some(&dir), None, false, "", "anthropic");
        assert!(!fresh.contains(&"--session".to_string()));
        assert!(fresh.contains(&"--session-dir".to_string()));

        let p = pi_fresh_session_prompt("do it", Some("  user: hi\nlead: hello "));
        assert!(p.starts_with("[Recent conversation recap after provider session reset:]\nuser: hi"));
        assert!(p.ends_with("\n\ndo it"));
        assert_eq!(pi_fresh_session_prompt("do it", Some("  ")), "do it");
        assert_eq!(pi_fresh_session_prompt("do it", None), "do it");
        assert!(pi_folder_changed_notice(true).contains("with a recap"));
        assert!(!pi_folder_changed_notice(false).contains("recap"));
    }

    #[test]
    fn pool_key_differs_by_working_dir() {
        let key = |wd: &str| crate::backend::pool::PiLeadKey {
            bin: "pi".into(),
            working_dir: PathBuf::from(wd),
            read_only: false,
            no_context_files: false,
            ultracode: false,
            bridge_cfg_hash: 1,
            extra_flags: String::new(),
        };
        assert_eq!(key("C:/a"), key("C:/a"));
        assert_ne!(key("C:/a"), key("C:/b"));
    }

    fn error_end(msg: &str) -> Value {
        json!({"type": "message_end", "message": {"role": "assistant", "stopReason": "error", "errorMessage": msg}})
    }

    fn stage_errors(events: &[AgentEvent]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::StageError { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn message_end_error_is_dropped_when_auto_retry_succeeds() {
        let events = run_script(vec![
            error_end("overloaded"),
            json!({"type": "auto_retry_start", "attempt": 1, "maxAttempts": 3, "errorMessage": "overloaded"}),
            json!({"type": "auto_retry_end", "success": true, "attempt": 1}),
            json!({"type": "agent_settled"}),
        ])
        .await;
        assert!(stage_errors(&events).is_empty(), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolActivity { verb, .. } if verb.starts_with("Retry"))));
    }

    #[tokio::test]
    async fn message_end_error_without_retry_is_flushed_at_settle() {
        let events = run_script(vec![error_end("bad request"), json!({"type": "agent_settled"})]).await;
        assert_eq!(stage_errors(&events), vec!["bad request".to_string()]);
    }

    #[tokio::test]
    async fn failed_auto_retry_reports_only_the_final_error() {
        let events = run_script(vec![
            error_end("first"),
            json!({"type": "auto_retry_start", "attempt": 1, "maxAttempts": 2, "errorMessage": "first"}),
            error_end("second"),
            json!({"type": "auto_retry_end", "success": false, "attempt": 2}),
            json!({"type": "agent_settled"}),
        ])
        .await;
        assert_eq!(stage_errors(&events), vec!["second".to_string()]);
    }

    #[tokio::test]
    async fn failed_auto_retry_without_message_end_error_uses_final_error() {
        let events = run_script(vec![
            error_end("first"),
            json!({"type": "auto_retry_start", "attempt": 1, "maxAttempts": 1, "errorMessage": "first"}),
            json!({"type": "auto_retry_end", "success": false, "attempt": 1, "finalError": "gave up"}),
            json!({"type": "agent_settled"}),
        ])
        .await;
        assert_eq!(stage_errors(&events), vec!["gave up".to_string()]);

        let events = run_script(vec![
            error_end("first"),
            json!({"type": "auto_retry_start", "attempt": 1, "maxAttempts": 1}),
            json!({"type": "auto_retry_end", "success": false, "finalError": {"message": "nested"}}),
            json!({"type": "agent_settled"}),
        ])
        .await;
        assert_eq!(stage_errors(&events), vec!["nested".to_string()]);

        let events = run_script(vec![
            error_end("first"),
            json!({"type": "auto_retry_start", "attempt": 1, "maxAttempts": 1}),
            json!({"type": "auto_retry_end", "success": false}),
            json!({"type": "agent_settled"}),
        ])
        .await;
        assert_eq!(stage_errors(&events), vec!["Pi auto-retry failed".to_string()]);
    }

    #[tokio::test]
    async fn partial_line_survives_steer_arriving_mid_line() {
        let (mut cli_in, pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;

        let delta = format!("{}{}", "A".repeat(5000), "B".repeat(5000));
        let full = json!({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": delta}})
            .to_string();
        let mid = full.len() / 2;
        let (first, second) = (full[..mid].to_string(), full[mid..].to_string());

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            pi_out
                .write_all(
                    format!("{}\n", json!({"type": "message_start", "message": {"role": "user", "content": "go"}}))
                        .as_bytes(),
                )
                .await
                .unwrap();
            // Half a line, then a Steer arrives while the loop is mid-line.
            pi_out.write_all(first.as_bytes()).await.unwrap();
            pi_out.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            cmd_tx
                .send(RpcUserCommand::Steer { message: "hey".into(), images: vec![] })
                .unwrap();
            let mut l = String::new();
            r.read_line(&mut l).await.unwrap();
            let steer: Value = serde_json::from_str(&l).unwrap();
            assert_eq!(steer["streamingBehavior"], "steer");
            tokio::time::sleep(Duration::from_millis(50)).await;
            pi_out.write_all(format!("{second}\n").as_bytes()).await.unwrap();
            for line in [
                json!({"type": "response", "id": steer["id"], "success": true, "data": {"disposition": "handled"}}),
                json!({"type": "agent_settled"}),
            ] {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
        });

        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            None,
            Some(&mut cmd_rx),
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        mock_pi.await.unwrap();
        drop(tx);
        assert!(out.settled_cleanly);
        let mut deltas = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let AgentEvent::TextDelta { delta, .. } = ev {
                deltas.push(delta);
            }
        }
        assert_eq!(deltas.len(), 1, "line must be parsed intact, got {deltas:?}");
        assert_eq!(deltas[0].len(), 10_000);
        assert!(deltas[0].starts_with("AAAA") && deltas[0].ends_with("BBBB"));
    }

    #[tokio::test]
    async fn pending_approval_is_not_idle_but_silence_is() {
        let (mut cli_in, pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (app_tx, app_rx) = tokio::sync::mpsc::unbounded_channel::<crate::backend::ApprovalDecision>();
        let app_inbox = crate::backend::ApprovalInbox::new(app_rx);
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            pi_out
                .write_all(
                    format!(
                        "{}\n",
                        json!({"type": "extension_ui_request", "id": "ui-1", "method": "confirm", "title": "Run", "message": "ls"})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            // Human takes far longer than the 40 ms notice threshold: must not count as idle.
            tokio::time::sleep(Duration::from_millis(250)).await;
            app_tx
                .send(crate::backend::ApprovalDecision { request_id: "n1/ui-1".into(), approved: true })
                .unwrap();
            let mut l = String::new();
            r.read_line(&mut l).await.unwrap();
            let resp: Value = serde_json::from_str(&l).unwrap();
            assert_eq!(resp["type"], "extension_ui_response");
            pi_out
                .write_all(format!("{}\n", json!({"type": "agent_settled"})).as_bytes())
                .await
                .unwrap();
        });

        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            Some(&*app_inbox),
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(Some(Duration::from_millis(40)), Duration::from_secs(600), None),
        )
        .await;
        mock_pi.await.unwrap();
        drop(tx);
        assert!(out.settled_cleanly);
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ApprovalNeeded { .. })));
        assert!(
            !events.iter().any(|e| matches!(e, AgentEvent::SystemNotice { .. })),
            "waiting on a human must never count as idle: {events:?}"
        );
    }

    #[tokio::test]
    async fn silence_emits_one_idle_notice_without_killing() {
        let (mut cli_in, _pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        base_node.role = "Builder".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;

        let mock_pi = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            pi_out
                .write_all(format!("{}\n", json!({"type": "agent_settled"})).as_bytes())
                .await
                .unwrap();
        });
        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            None,
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(Some(Duration::from_millis(40)), Duration::from_secs(600), None),
        )
        .await;
        mock_pi.await.unwrap();
        drop(tx);
        assert!(out.settled_cleanly);
        let mut notices = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let AgentEvent::SystemNotice { text, is_error, .. } = ev {
                assert!(!is_error);
                notices.push(text);
            }
        }
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].starts_with("No output from Builder for "), "{}", notices[0]);
    }

    #[tokio::test]
    async fn hard_idle_timeout_ends_the_loop_with_stage_error() {
        let (mut cli_in, _pi_in) = tokio::io::duplex(65536);
        let (_pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;
        let out = tokio::time::timeout(
            Duration::from_secs(5),
            run_pi_rpc_loop(
                &mut cli_in,
                &mut reader,
                "s1",
                &base_node,
                false,
                &tx,
                None,
                None,
                &mut cancel_rx,
                None,
                "mu-prompt-2",
                &mut next_id,
                &mut pi_sid,
                &mut wd,
                &mut lead_key,
                &mut bridge_cfg,
                &test_policy_ctx(),
                IdleWatch::new(None, Duration::from_secs(600), Some(Duration::from_millis(60))),
            ),
        )
        .await
        .expect("hard timeout must end the loop");
        drop(tx);
        assert!(!out.settled_cleanly && !out.handle_healthy);
        let mut errs = Vec::new();
        while let Some(ev) = rx.recv().await {
            if let AgentEvent::StageError { message, .. } = ev {
                errs.push(message);
            }
        }
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("cancelled by idle timeout"), "{}", errs[0]);
    }

    #[tokio::test]
    async fn hard_idle_timeout_drops_held_message_end_error() {
        let (mut cli_in, _pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;
        pi_out.write_all(format!("{}\n", error_end("held")).as_bytes()).await.unwrap();
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            run_pi_rpc_loop(
                &mut cli_in,
                &mut reader,
                "s1",
                &base_node,
                false,
                &tx,
                None,
                None,
                &mut cancel_rx,
                None,
                "mu-prompt-2",
                &mut next_id,
                &mut pi_sid,
                &mut wd,
                &mut lead_key,
                &mut bridge_cfg,
                &test_policy_ctx(),
                IdleWatch::new(None, Duration::from_secs(600), Some(Duration::from_millis(60))),
            ),
        )
        .await
        .expect("hard timeout must end the loop");
        drop(tx);
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        let errs = stage_errors(&events);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("cancelled by idle timeout"), "{}", errs[0]);
    }

    #[tokio::test]
    async fn held_error_is_flushed_when_a_steer_starts_a_new_turn() {
        let (mut cli_in, pi_in) = tokio::io::duplex(65536);
        let (mut pi_out, cli_out) = tokio::io::duplex(65536);
        let mut reader = BufReader::new(cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "n1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = None;
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;

        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            for line in [
                json!({"type": "message_start", "message": {"role": "user", "content": "go"}}),
                error_end("held"),
            ] {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            cmd_tx
                .send(RpcUserCommand::Steer { message: "hey".into(), images: vec![] })
                .unwrap();
            let mut l = String::new();
            r.read_line(&mut l).await.unwrap();
            let steer: Value = serde_json::from_str(&l).unwrap();
            for line in [
                json!({"type": "message_start", "message": {"role": "user", "content": "hey"}}),
                json!({"type": "response", "id": steer["id"], "success": true, "data": {"disposition": "handled"}}),
                json!({"type": "agent_settled"}),
            ] {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
        });

        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            None,
            Some(&mut cmd_rx),
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        mock_pi.await.unwrap();
        drop(tx);
        assert!(out.settled_cleanly);
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        let err_pos = events
            .iter()
            .position(|e| matches!(e, AgentEvent::StageError { node_id, message, .. } if node_id == "n1" && message == "held"))
            .expect("held error flushed against the old turn");
        let start_pos = events
            .iter()
            .position(|e| matches!(e, AgentEvent::StageStarted { node, .. } if node.id == "n1-m1"))
            .expect("new turn started");
        assert!(err_pos < start_pos);
        assert_eq!(stage_errors(&events).len(), 1);
    }

    #[test]
    fn sanitize_line_strips_controls_collapses_and_caps_by_chars() {
        assert_eq!(sanitize_line("  a \n\t b\x1b[31m  c ", 50), "a b [31m c");
        assert_eq!(sanitize_line("", 10), "");
        assert_eq!(sanitize_line("abc", 0), "");
        assert_eq!(sanitize_line("abcdef", 6), "abcdef");
        assert_eq!(sanitize_line("abcdefg", 6), "abcde…");
        // Multi-byte chars at the cap: cut by chars, never inside a char.
        assert_eq!(sanitize_line("ééééééé", 4), "ééé…");
        assert_eq!(sanitize_line("日本語日本語", 4), "日本語…");
        assert_eq!(sanitize_line("日本語日本語", 6), "日本語日本語");
        assert_eq!(sanitize_line("ab \u{1F600} cd", 5).chars().count(), 5);
        // Trailing space before the ellipsis is dropped.
        assert_eq!(sanitize_line("ab cd ef", 4), "ab…");
    }

    #[test]
    fn worker_snapshot_without_activity_gets_default_activity() {
        let details = json!({"workers": [{"role": "Coder", "status": "running"}]});
        let snaps = extract_worker_snapshots(&details);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].activity, WorkerActivity::default());
    }

    #[test]
    fn worker_snapshot_parses_activity() {
        let details = json!({"workers": [{
            "role": "Coder", "status": "running",
            "activity": {
                "phase": "tool", "tool": "bash", "arg": "cargo test",
                "toolStartedAt": 1700000000500u64, "phaseStartedAt": 1700000000500u64,
                "startedAt": 1700000000000u64, "lastEventAt": 1700000000600u64,
                "steps": 4, "modelMs": 1200, "toolMs": 3400,
                "recent": [{"tool": "read", "arg": "src/a.rs", "ok": true, "ms": 12}],
                "slowest": [{"tool": "bash", "arg": "cargo build", "ok": false, "ms": 9000}]
            }
        }]});
        let a = &extract_worker_snapshots(&details)[0].activity;
        assert_eq!(a.phase, WorkerWait::Tool);
        assert_eq!(a.tool, "bash");
        assert_eq!(a.arg, "cargo test");
        assert_eq!(a.tool_started_ms, 1_700_000_000_500);
        assert_eq!(a.started_ms, 1_700_000_000_000);
        assert_eq!(a.last_event_ms, 1_700_000_000_600);
        assert_eq!((a.steps, a.model_ms, a.tool_ms), (4, 1200, 3400));
        assert_eq!(a.recent.len(), 1);
        assert!(a.recent[0].ok);
        assert_eq!(a.slowest[0].ms, 9000);
        assert!(!a.slowest[0].ok);
    }

    #[test]
    fn worker_activity_malformed_types_fall_back_to_defaults() {
        let details = json!({"workers": [
            {"activity": "nope"},
            {"activity": {"phase": 5, "tool": 7, "arg": [1], "steps": "many", "modelMs": -3,
                          "toolMs": null, "recent": "x", "slowest": {"a": 1}}},
            {"activity": {"phase": "weird", "recent": [1, "s", null, {"tool": 9, "ms": "x"}]}}
        ]});
        let snaps = extract_worker_snapshots(&details);
        assert_eq!(snaps.len(), 3);
        assert_eq!(snaps[0].activity, WorkerActivity::default());
        assert_eq!(snaps[1].activity, WorkerActivity::default());
        let third = &snaps[2].activity;
        assert_eq!(third.phase, WorkerWait::Starting);
        assert_eq!(third.recent, vec![WorkerAction::default()]);
    }

    #[test]
    fn worker_activity_sanitizes_long_multiline_arg_with_escape_codes() {
        let nasty = format!("echo hi\n\x1b[2J\x1b[31m{}\nend", "x".repeat(5000));
        let details = json!({"workers": [{"activity": {
            "phase": "tool", "tool": "b".repeat(200), "arg": nasty
        }}]});
        let a = &extract_worker_snapshots(&details)[0].activity;
        assert!(!a.arg.contains('\n'));
        assert!(!a.arg.contains('\x1b'));
        assert_eq!(a.arg.chars().count(), 120);
        assert!(a.arg.ends_with('…'));
        assert!(a.arg.starts_with("echo hi"));
        assert_eq!(a.tool.chars().count(), 40);
    }

    #[test]
    fn worker_activity_truncates_long_action_lists() {
        let recent: Vec<Value> = (0..9)
            .map(|i| json!({"tool": format!("t{i}"), "arg": "", "ok": true, "ms": i}))
            .collect();
        let slowest: Vec<Value> = (0..9)
            .map(|i| json!({"tool": format!("s{i}"), "arg": "", "ok": true, "ms": 100 - i}))
            .collect();
        let details = json!({"workers": [{"activity": {"recent": recent, "slowest": slowest}}]});
        let a = &extract_worker_snapshots(&details)[0].activity;
        assert_eq!(a.recent.len(), 5);
        // Oldest first: the newest five are kept.
        assert_eq!(a.recent[0].tool, "t4");
        assert_eq!(a.recent[4].tool, "t8");
        assert_eq!(a.slowest.len(), 3);
        assert_eq!(a.slowest[0].tool, "s0");
        assert_eq!(a.slowest[2].tool, "s2");
    }

    // ---- delegated worker bubbles ----

    fn ws_base() -> AgentNode {
        AgentNode::default_chain().remove(0)
    }

    fn ws_feed(st: &mut WorkerStreamState, details: &Value) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        st.on_details("c1", details, &ws_base(), "s1", &mut out);
        out
    }

    fn bw(st: &mut WorkerStreamState, lead: &str) {
        st.begin_wave("c1", lead, "s1", &mut Vec::new());
    }

    fn started_ids(evs: &[AgentEvent]) -> Vec<String> {
        evs.iter()
            .filter_map(|e| match e {
                AgentEvent::StageStarted { node, .. } => Some(node.id.clone()),
                _ => None,
            })
            .collect()
    }

    fn count_finished(evs: &[AgentEvent]) -> usize {
        evs.iter().filter(|e| matches!(e, AgentEvent::StageFinished { .. })).count()
    }

    #[test]
    fn worker_stream_opens_one_bubble_per_worker_with_numbered_roles() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let d = json!({"workers": [
            {"role": "Scout", "status": "running", "model": "claude-haiku-4-5", "provider": "anthropic", "effort": "low",
             "stream": {"seq": 1, "text": "a"}},
            {"role": "Scout", "status": "queued"},
        ]});
        let evs = ws_feed(&mut st, &d);
        assert_eq!(started_ids(&evs), vec!["lead~dw1-0".to_string()]);
        let again = ws_feed(&mut st, &d);
        assert!(started_ids(&again).is_empty());
        let AgentEvent::StageStarted { node, .. } = &evs[0] else { panic!() };
        assert_eq!(node.role, "Scout #1");
        assert_eq!(node.kind, AgentRoleKind::Worker);
        assert_eq!((node.min_workers, node.max_workers), (1, 1));
        assert_eq!(node.effort, EffortLevel::Low);
        // Queued worker starts once it runs.
        let d2 = json!({"workers": [
            {"role": "Scout", "status": "running", "stream": {"seq": 2}},
            {"role": "Scout", "status": "running", "stream": {"seq": 1, "text": "b"}},
        ]});
        assert_eq!(started_ids(&ws_feed(&mut st, &d2)), vec!["lead~dw1-1".to_string()]);
    }

    #[test]
    fn worker_stream_single_worker_role_has_no_number() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let evs = ws_feed(&mut st, &json!({"workers": [{"role": "Reviewer", "status": "running", "stream": {"seq": 1}}]}));
        let AgentEvent::StageStarted { node, .. } = &evs[0] else { panic!() };
        assert_eq!(node.role, "Reviewer");
    }

    #[test]
    fn worker_stream_chunk_order_and_tool_ids() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let d = json!({"workers": [{"status": "running", "stream": {"seq": 1, "think": "hmm", "text": "hi",
            "tools": [
                {"id": "t1", "name": "read", "arg": "a.rs", "ev": "start"},
                {"id": "t1", "name": "read", "arg": "a.rs", "ev": "end", "ok": true},
                {"id": "t2", "name": "bash", "arg": "ls", "ev": "start"},
                {"id": "t2", "name": "bash", "arg": "ls", "ev": "end", "ok": false}
            ]}}]});
        let evs = ws_feed(&mut st, &d);
        let kinds: Vec<&str> = evs
            .iter()
            .map(|e| match e {
                AgentEvent::StageStarted { .. } => "started",
                AgentEvent::ThinkingState { .. } => "think",
                AgentEvent::TextDelta { .. } => "text",
                AgentEvent::ToolUpsert { .. } => "upsert",
                AgentEvent::ToolEnded { .. } => "ended",
                _ => "other",
            })
            .collect();
        assert_eq!(
            kinds,
            ["started", "think", "text", "upsert", "ended", "upsert", "upsert", "ended"]
        );
        let verbs: Vec<String> = evs
            .iter()
            .filter_map(|e| match e {
                AgentEvent::ToolUpsert { verb, tool_id, .. } => {
                    assert!(tool_id.starts_with("lead~dw1-0~t"));
                    Some(verb.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(verbs, ["read", "bash", "bash (failed)"]);
    }

    #[test]
    fn worker_stream_duplicate_seq_ignored_gap_tolerated() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let mk = |seq: u64| json!({"workers": [{"status": "running", "stream": {"seq": seq, "text": "x"}}]});
        let texts = |evs: &[AgentEvent]| evs.iter().filter(|e| matches!(e, AgentEvent::TextDelta { .. })).count();
        assert_eq!(texts(&ws_feed(&mut st, &mk(1))), 1);
        assert_eq!(texts(&ws_feed(&mut st, &mk(1))), 0);
        assert_eq!(texts(&ws_feed(&mut st, &mk(5))), 1);
        assert_eq!(texts(&ws_feed(&mut st, &mk(3))), 0);
    }

    #[test]
    fn worker_stream_silent_without_stream_field() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let d = json!({"workers": [{"status": "running"}, {"status": "done"}]});
        assert!(ws_feed(&mut st, &d).is_empty());
        let mut out = Vec::new();
        assert!(!st.end_wave("c1", Some(&d), &ws_base(), "s1", &mut out));
        assert!(out.is_empty());
    }

    #[test]
    fn worker_stream_done_emits_usage_and_finish_once() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let d = json!({"workers": [{"status": "done", "durationMs": 1234,
            "usage": {"input": 10, "output": 5}, "stream": {"seq": 1, "text": "bye", "done": true}}]});
        let evs = ws_feed(&mut st, &d);
        assert_eq!(evs.iter().filter(|e| matches!(e, AgentEvent::TokenUsage { .. })).count(), 1);
        assert_eq!(count_finished(&evs), 1);
        assert!(matches!(evs.last(), Some(AgentEvent::StageFinished { duration_ms: 1234, .. })));
        let text_pos = evs.iter().position(|e| matches!(e, AgentEvent::TextDelta { .. })).unwrap();
        let usage_pos = evs.iter().position(|e| matches!(e, AgentEvent::TokenUsage { .. })).unwrap();
        assert!(text_pos < usage_pos);
        assert!(ws_feed(&mut st, &d).is_empty());
        let mut out = Vec::new();
        st.close_all("s1", &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn worker_stream_failed_errors_before_finishing() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let d = json!({"workers": [
            {"status": "failed", "error": "boom\u{1b}[31m  bad", "stream": {"seq": 1, "done": true}},
            {"status": "failed", "stream": {"seq": 1, "done": true}},
            {"status": "aborted", "stream": {"seq": 1, "done": true}},
        ]});
        let evs = ws_feed(&mut st, &d);
        let errs: Vec<&String> = evs
            .iter()
            .filter_map(|e| match e {
                AgentEvent::StageError { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        assert_eq!(errs.len(), 2);
        assert!(!errs[0].contains('\u{1b}'));
        assert_eq!(errs[1], "Worker failed");
        // The aborted worker (a user stop) finishes without an error.
        assert_eq!(count_finished(&evs), 3);
        let e_pos = evs.iter().position(|e| matches!(e, AgentEvent::StageError { .. })).unwrap();
        let f_pos = evs.iter().position(|e| matches!(e, AgentEvent::StageFinished { .. })).unwrap();
        assert!(e_pos < f_pos);
    }

    #[test]
    fn worker_stream_close_all_only_open_and_idempotent() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let d = json!({"workers": [
            {"status": "done", "stream": {"seq": 1, "done": true}},
            {"status": "running", "stream": {"seq": 1}},
            {"status": "running", "stream": {"seq": 1}},
        ]});
        let evs = ws_feed(&mut st, &d);
        assert_eq!(count_finished(&evs), 1);
        let mut out = Vec::new();
        st.close_all("s1", &mut out);
        assert_eq!(count_finished(&out), 2);
        let mut again = Vec::new();
        st.close_all("s1", &mut again);
        assert!(again.is_empty());
    }

    #[test]
    fn worker_stream_waves_get_distinct_ids() {
        let mut st = WorkerStreamState::default();
        let d = json!({"workers": [{"status": "running", "stream": {"seq": 1}}]});
        bw(&mut st, "lead");
        let a = started_ids(&ws_feed(&mut st, &d));
        bw(&mut st, "lead");
        let b = started_ids(&ws_feed(&mut st, &d));
        assert_eq!(a.len(), 1);
        assert_eq!(b.len(), 1);
        assert_ne!(a, b);
    }

    #[test]
    fn worker_stream_end_wave_splits_only_when_bubbles_opened() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let mut out = Vec::new();
        assert!(!st.end_wave("c1", Some(&json!({"workers": [{"status": "done"}]})), &ws_base(), "s1", &mut out));
        bw(&mut st, "lead");
        let d = json!({"workers": [{"status": "running", "stream": {"seq": 1}}]});
        assert!(st.end_wave("c1", Some(&d), &ws_base(), "s1", &mut out));
        assert_eq!(count_finished(&out), 1);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let base = ws_base();
        let mut active = base.id.clone();
        let mut started = Instant::now();
        let mut seq = 0usize;
        let mut held = None;
        split_lead_turn(&tx, "s1", &base, &mut held, &mut active, &mut started, &mut seq, false);
        split_lead_turn(&tx, "s1", &base, &mut held, &mut active, &mut started, &mut seq, false);
        assert_eq!(active, format!("{}-m2", base.id));
        drop(tx);
        let mut ids = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            match ev {
                AgentEvent::StageFinished { node_id, .. } => ids.push(format!("fin:{node_id}")),
                AgentEvent::StageStarted { node, .. } => ids.push(format!("start:{}", node.id)),
                _ => {}
            }
        }
        assert_eq!(
            ids,
            [
                format!("fin:{}", base.id),
                format!("start:{}-m1", base.id),
                format!("fin:{}-m1", base.id),
                format!("start:{}-m2", base.id),
            ]
        );
    }

    #[test]
    fn worker_stream_malformed_and_oversized_fields_do_not_panic() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let big = "é".repeat(50_000);
        let tools: Vec<Value> = (0..40)
            .map(|i| json!({"id": format!("t{i}"), "name": big, "arg": big, "ev": "start"}))
            .collect();
        let d = json!({"workers": [
            {"status": "running", "stream": {"seq": 1, "text": big, "think": big, "tools": tools}},
            {"status": 7, "stream": "nope"},
            {"status": "running", "stream": {"seq": "x", "text": 3, "tools": [1, null, {"id": 5}, {"id": "", "ev": "start"}]}},
            null,
        ]});
        let evs = ws_feed(&mut st, &d);
        for e in &evs {
            match e {
                AgentEvent::TextDelta { delta, .. } => assert_eq!(delta.chars().count(), WORKER_STREAM_TEXT_MAX),
                AgentEvent::ToolUpsert { verb, target, .. } => {
                    assert!(verb.chars().count() <= 40 && target.chars().count() <= 160);
                }
                _ => {}
            }
        }
        let upserts = evs.iter().filter(|e| matches!(e, AgentEvent::ToolUpsert { .. })).count();
        assert_eq!(upserts, WORKER_STREAM_TOOLS_MAX);
        assert!(ws_feed(&mut st, &json!({"workers": "x"})).is_empty());
        assert!(ws_feed(&mut st, &json!(null)).is_empty());
    }

    fn texts_of(evs: &[AgentEvent]) -> Vec<String> {
        evs.iter()
            .filter_map(|e| match e {
                AgentEvent::TextDelta { delta, .. } => Some(delta.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn worker_stream_terminal_chunks_all_applied_then_one_finish() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let mk = |seq: u64, done: bool| {
            let mut s = json!({"seq": seq, "text": format!("c{seq}")});
            if done {
                s["done"] = json!(true);
            }
            json!({"workers": [{"status": "done", "usage": {"input": 3, "output": 2}, "stream": s}]})
        };
        let mut all = Vec::new();
        for (seq, done) in [(1, false), (2, false), (3, true)] {
            let evs = ws_feed(&mut st, &mk(seq, done));
            if !done {
                assert_eq!(count_finished(&evs), 0);
            }
            all.extend(evs);
        }
        assert_eq!(texts_of(&all), ["c1", "c2", "c3"]);
        assert_eq!(count_finished(&all), 1);
        assert_eq!(all.iter().filter(|e| matches!(e, AgentEvent::TokenUsage { .. })).count(), 1);
        assert!(matches!(all.last(), Some(AgentEvent::StageFinished { .. })));
        // Same terminal chunk again, or a later update: nothing more.
        assert!(ws_feed(&mut st, &mk(3, true)).is_empty());
        // end_wave applies a final chunk with a new seq before closing, without a second finish.
        let mut st2 = WorkerStreamState::default();
        bw(&mut st2, "lead");
        let mut out = Vec::new();
        assert!(ws_feed(&mut st2, &mk(1, false)).iter().all(|e| !matches!(e, AgentEvent::StageFinished { .. })));
        assert!(st2.end_wave("c1", Some(&mk(2, false)), &ws_base(), "s1", &mut out));
        assert_eq!(texts_of(&out), ["c2"]);
        assert_eq!(count_finished(&out), 1);
    }

    #[test]
    fn worker_stream_terminal_update_without_chunk_finishes_immediately() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let run = json!({"workers": [{"status": "running", "stream": {"seq": 1, "text": "a"}}]});
        assert_eq!(count_finished(&ws_feed(&mut st, &run)), 0);
        let done = json!({"workers": [{"status": "done"}]});
        let evs = ws_feed(&mut st, &done);
        assert_eq!(count_finished(&evs), 1);
        assert!(ws_feed(&mut st, &done).is_empty());
    }

    #[test]
    fn worker_stream_abort_finishes_without_error() {
        let mut st = WorkerStreamState::default();
        bw(&mut st, "lead");
        let d = json!({"workers": [{"status": "aborted", "stream": {"seq": 1, "done": true}}]});
        let evs = ws_feed(&mut st, &d);
        assert_eq!(count_finished(&evs), 1);
        assert!(!evs.iter().any(|e| matches!(e, AgentEvent::StageError { .. })));
        // The Subagents panel still sees it as failed.
        assert_eq!(extract_worker_snapshots(&d)[0].status, WorkerRunStatus::Failed);
    }

    #[test]
    fn worker_stream_concurrent_waves_stay_separate_and_split_once() {
        let mut st = WorkerStreamState::default();
        let base = ws_base();
        let mut out = Vec::new();
        st.begin_wave("A", "lead", "s1", &mut out);
        st.begin_wave("B", "lead", "s1", &mut out);
        let run = |seq: u64, t: &str| json!({"workers": [{"status": "running", "stream": {"seq": seq, "text": t}}]});
        let mut a = Vec::new();
        st.on_details("A", &run(1, "a1"), &base, "s1", &mut a);
        let mut b = Vec::new();
        st.on_details("B", &run(1, "b1"), &base, "s1", &mut b);
        // Same idx and seq in both waves must not collide.
        assert_eq!(texts_of(&a), ["a1"]);
        assert_eq!(texts_of(&b), ["b1"]);
        assert_ne!(started_ids(&a), started_ids(&b));
        let mut b2 = Vec::new();
        st.on_details("B", &run(2, "b2"), &base, "s1", &mut b2);
        assert_eq!(texts_of(&b2), ["b2"]);
        // A ends first: only its bubble closes, no split while B is open.
        let mut ea = Vec::new();
        assert!(!st.end_wave("A", Some(&run(1, "a1")), &base, "s1", &mut ea));
        assert_eq!(count_finished(&ea), 1);
        let mut eb = Vec::new();
        assert!(st.end_wave("B", None, &base, "s1", &mut eb));
        assert_eq!(count_finished(&eb), 1);
        assert!(st.waves.is_empty());
        // Nothing left to split afterwards.
        let mut ec = Vec::new();
        assert!(!st.end_wave("C", None, &base, "s1", &mut ec));
    }

    #[test]
    fn pi_message_update_fast_path_matches_dom_parser_and_skips_heavy_payloads() {
        let huge = "x".repeat(64 * 1024);
        let cases = vec![
            json!({
                "type": "message_update",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": huge }] },
                "assistantMessageEvent": {
                    "type": "text_delta",
                    "delta": "hello ",
                    "partial": { "content": [{ "type": "text", "text": huge }] }
                }
            })
            .to_string(),
            json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "thinking_start", "delta": "" }
            })
            .to_string(),
            json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "thinking_delta", "delta": "plan..." }
            })
            .to_string(),
            json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "toolcall_delta", "delta": "ignored", "partial": { "blob": huge } }
            })
            .to_string(),
        ];

        for line in cases {
            let fast = try_parse_pi_message_update_fast(&line).expect("handled by fast path");
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let val: Value = serde_json::from_str(&line).unwrap();
            let meta = parse_pi_json_with_meta(&val, "s1", "n1", true, &tx);
            let dom_ev = rx.try_recv().ok();
            match (fast, dom_ev) {
                (
                    PiMessageUpdateEvent::TextDelta(fd),
                    Some(AgentEvent::TextDelta { delta, .. }),
                ) => {
                    assert_eq!(fd, delta);
                    assert!(meta.emitted_text);
                }
                (
                    PiMessageUpdateEvent::Thinking { delta: fd },
                    Some(AgentEvent::ThinkingState { active: true, delta, .. }),
                ) => {
                    assert_eq!(fd, delta);
                    assert!(!meta.emitted_text);
                }
                (PiMessageUpdateEvent::Other, None) => {
                    assert!(!meta.emitted_text);
                }
                (f, d) => panic!("fast/DOM mismatch: fast={f:?}, dom={d:?}"),
            }
        }

        // Non-message_update JSON that merely mentions "message_update" inside stdout falls back cleanly.
        let tool_line = json!({
            "type": "tool_execution_end",
            "toolName": "grep",
            "result": { "content": [{ "type": "text", "text": "\"type\":\"message_update\"" }] }
        })
        .to_string();
        assert!(try_parse_pi_message_update_fast(&tool_line).is_none());
        assert!(try_parse_pi_message_update_fast("not json \"message_update\"").is_none());
    }

    #[test]
    fn peek_pi_event_type_extracts_leading_type_and_rejects_non_leading_or_escaped() {
        assert_eq!(
            peek_pi_event_type(r#"{"type":"tool_execution_end","toolName":"read"}"#),
            Some("tool_execution_end")
        );
        assert_eq!(
            peek_pi_event_type(r#"{"id":"mu-prompt-2","type":"response","success":true}"#),
            Some("response")
        );
        assert_eq!(
            peek_pi_event_type(r#"{ "type" : "agent_settled" }"#),
            Some("agent_settled")
        );
        assert_eq!(
            peek_pi_event_type(r#"{"type":"bad\"escape"}"#),
            None
        );
        assert_eq!(
            peek_pi_event_type(r#"{"assistantMessageEvent":{"type":"text_delta"},"type":"message_update"}"#),
            None
        );
        assert_eq!(peek_pi_event_type("plain text"), None);
    }

    #[test]
    fn pi_rpc_fast_parser_matches_dom_for_tool_roundtrip_and_lifecycle_events() {
        let huge = "line with \"message_update\" text\n".repeat(2048);
        let huge_escaped = serde_json::to_string(&huge).unwrap();

        // Ignored heavy lifecycle lines (Node-ordered JSON with leading "type").
        assert_eq!(
            try_parse_pi_rpc_line_fast(r#"{"type":"agent_start"}"#, false),
            Some(PiRpcFastEvent::Ignored)
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(r#"{"type":"turn_start"}"#, false),
            Some(PiRpcFastEvent::Ignored)
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                &format!(r#"{{"type":"turn_end","message":{{}},"toolResults":[{{"content":[{{"type":"text","text":{huge_escaped}}}]}}]}}"#),
                true,
            ),
            Some(PiRpcFastEvent::Ignored)
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                &format!(r#"{{"type":"agent_end","messages":[{{"role":"toolResult","content":[{{"type":"text","text":{huge_escaped}}}]}}]}}"#),
                true,
            ),
            Some(PiRpcFastEvent::Ignored)
        );
        // Tiny `agent_settled` delegates to the existing JSON path without duplicating logic.
        assert_eq!(try_parse_pi_rpc_line_fast(r#"{"type":"agent_settled"}"#, true), None);
        assert!(matches!(
            parse_pi_rpc_line_for_loop(r#"{"type":"agent_settled"}"#, true),
            ParsedPiRpcLine::Json(v) if v.get("type").and_then(|t| t.as_str()) == Some("agent_settled")
        ));

        // Truncated/invalid JSON never falsely matches the fast path; it falls back to PlainText.
        assert!(matches!(
            parse_pi_rpc_line_for_loop(r#"{"type":"agent_end","messages":["#, true),
            ParsedPiRpcLine::PlainText(_)
        ));
        assert!(matches!(
            parse_pi_rpc_line_for_loop(r#"{"type":"agent_settled""#, true),
            ParsedPiRpcLine::PlainText(_)
        ));

        // message_start: toolResult/assistant ignored; initial user returns slim JSON omitting content;
        // mid-turn user falls back to DOM for Steer/FollowUp text matching.
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                &format!(r#"{{"type":"message_start","message":{{"role":"toolResult","content":[{{"type":"text","text":{huge_escaped}}}]}}}}"#),
                true,
            ),
            Some(PiRpcFastEvent::Ignored)
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                &format!(r#"{{"type":"message_start","message":{{"role":"user","content":{huge_escaped}}}}}"#),
                false,
            ),
            Some(PiRpcFastEvent::SlimJson(json!({
                "type": "message_start",
                "message": { "role": "user" }
            })))
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                r#"{"type":"message_start","message":{"role":"user","content":"steer now"}}"#,
                true,
            ),
            None
        );

        // message_end: toolResult without usage/error is ignored; assistant usage/error produces slim JSON
        // (omitting massive content) that routes identically through `parse_pi_json_with_meta`.
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                &format!(r#"{{"type":"message_end","message":{{"role":"toolResult","content":[{{"type":"text","text":{huge_escaped}}}]}}}}"#),
                true,
            ),
            Some(PiRpcFastEvent::Ignored)
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let Some(PiRpcFastEvent::SlimJson(slim_usage)) = try_parse_pi_rpc_line_fast(
            &format!(r#"{{"type":"message_end","message":{{"role":"assistant","content":[{{"type":"text","text":{huge_escaped}}}],"stopReason":"stop","usage":{{"input":4200,"output":310,"cacheRead":2100,"cacheWrite":400}}}}}}"#),
            true,
        ) else {
            panic!("expected SlimJson for message_end with usage");
        };
        assert!(slim_usage.pointer("/message/content").is_none());
        let usage_meta = parse_pi_json_with_meta(&slim_usage, "s1", "n1", false, &tx);
        assert!(usage_meta.deferred_error.is_none());
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::TokenUsage { usage, .. })
                if usage == TokenUsage {
                    input_tokens: 4200,
                    output_tokens: 310,
                    cache_read_tokens: 2100,
                }
        ));
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::ContextSize { tokens: 7010, .. })));
        assert!(rx.try_recv().is_err());

        let Some(PiRpcFastEvent::SlimJson(slim_err)) = try_parse_pi_rpc_line_fast(
            r#"{"type":"message_end","message":{"role":"assistant","stopReason":"error","errorMessage":"overloaded"}}"#,
            true,
        ) else {
            panic!("expected SlimJson for message_end with error");
        };
        let err_meta = parse_pi_json_with_meta(&slim_err, "s1", "n1", false, &tx);
        assert_eq!(err_meta.deferred_error.as_deref(), Some("overloaded"));
        assert!(rx.try_recv().is_err());

        // tool_execution_update: non-spawn_workers without `result` ignored; spawn_workers falls back to DOM.
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                &format!(r#"{{"type":"tool_execution_update","toolCallId":"b1","toolName":"bash","partialResult":{{"content":[{{"type":"text","text":{huge_escaped}}}]}}}}"#),
                true,
            ),
            Some(PiRpcFastEvent::Ignored)
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                r#"{"type":"tool_execution_update","toolCallId":"w1","toolName":"spawn_workers","partialResult":{"details":{"summaryLines":[]}}}"#,
                true,
            ),
            None
        );

        // tool_execution_end: simple read/bash returns slim JSON (skipping huge content) routed through
        // existing guard + `ToolEnded` dispatch, while errors, spawn_workers, and side-effecting details
        // fall back to the full DOM parser.
        let Some(PiRpcFastEvent::SlimJson(slim_tool_end)) = try_parse_pi_rpc_line_fast(
            &format!(r#"{{"type":"tool_execution_end","toolCallId":"t1","toolName":"read","result":{{"content":[{{"type":"text","text":{huge_escaped}}}],"details":{{"truncation":{{"truncated":false}}}}}},"isError":false,"durationMs":8}}"#),
            true,
        ) else {
            panic!("expected SlimJson for simple tool_execution_end");
        };
        assert_eq!(
            slim_tool_end,
            json!({
                "type": "tool_execution_end",
                "toolCallId": "t1",
                "toolName": "read",
                "isError": false
            })
        );
        let _ = parse_pi_json_with_meta(&slim_tool_end, "s1", "n1", false, &tx);
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::ToolEnded { tool_id, .. }) if tool_id == "t1"
        ));
        assert!(rx.try_recv().is_err());
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                r#"{"type":"tool_execution_end","toolCallId":"t2","toolName":"bash","result":{"content":[{"type":"text","text":"denied"}]},"isError":true}"#,
                true,
            ),
            None
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                r#"{"type":"tool_execution_end","toolCallId":"t3","toolName":"spawn_workers","result":{"details":{"summaryLines":[]}},"isError":false}"#,
                true,
            ),
            None
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                r#"{"type":"tool_execution_end","toolCallId":"t4","toolName":"switch_workspace","result":{"details":{"workspaceSwitched":"C:/other"}},"isError":false}"#,
                true,
            ),
            None
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                r#"{"type":"tool_execution_end","toolCallId":"t5","toolName":"update_checklist","result":{"details":{"checklist":[{"title":"Step 1","status":"done"}]}},"isError":false}"#,
                true,
            ),
            None
        );
        assert_eq!(
            try_parse_pi_rpc_line_fast(
                r#"{"type":"tool_execution_end","toolCallId":"t6","toolName":"browser_open","result":{"details":{"liveFrame":{"path":"a.png"}}},"isError":false}"#,
                true,
            ),
            None
        );
    }

    #[tokio::test]
    async fn rpc_loop_fast_path_handles_node_ordered_tool_roundtrip_and_guard() {
        let (mut cli_in, pi_in) = tokio::io::duplex(256 * 1024);
        let (mut pi_out, cli_out) = tokio::io::duplex(256 * 1024);
        let mut reader = BufReader::with_capacity(PI_STDOUT_BUF_CAPACITY, cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "lead-1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = Some("pi-s1".to_string());
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;

        let big_body = serde_json::to_string(&"fn demo() {}\n".repeat(2000)).unwrap();
        let mock_pi = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in);
            let pre_policy = [
                r#"{"type":"extension_ui_request","id":"st1","method":"setStatus","statusKey":"mu-guard","statusText":"mu-guard:ready"}"#.to_string(),
                r#"{"type":"agent_start"}"#.to_string(),
                r#"{"type":"turn_start"}"#.to_string(),
                r#"{"type":"message_start","message":{"role":"user","content":"inspect file"}}"#.to_string(),
                r#"{"type":"message_end","message":{"role":"user","content":"inspect file"}}"#.to_string(),
                r#"{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{"command":"ls -la"}}"#.to_string(),
                r#"{"type":"extension_ui_request","id":"pol1","method":"confirm","title":"mu:policy","message":"{\"v\":1,\"tool\":\"bash\",\"command\":\"ls -la\"}"}"#.to_string(),
            ];
            for line in pre_policy {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
            let mut reply = String::new();
            r.read_line(&mut reply).await.unwrap();
            let resp: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(resp["type"], "extension_ui_response");
            assert_eq!(resp["id"], "pol1");
            assert_eq!(resp["confirmed"], true);

            let post_policy = [
                format!(r#"{{"type":"tool_execution_update","toolCallId":"c1","toolName":"bash","partialResult":{{"content":[{{"type":"text","text":{big_body}}}]}}}}"#),
                format!(r#"{{"type":"tool_execution_end","toolCallId":"c1","toolName":"bash","result":{{"content":[{{"type":"text","text":{big_body}}}],"details":{{}}}},"isError":false,"durationMs":9}}"#),
                format!(r#"{{"type":"message_start","message":{{"role":"toolResult","toolCallId":"c1","content":[{{"type":"text","text":{big_body}}}]}}}}"#),
                format!(r#"{{"type":"message_end","message":{{"role":"toolResult","toolCallId":"c1","content":[{{"type":"text","text":{big_body}}}]}}}}"#),
                format!(r#"{{"type":"turn_end","message":{{}},"toolResults":[{{"content":[{{"type":"text","text":{big_body}}}]}}]}}"#),
                r#"{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"done"}}"#.to_string(),
                r#"{"type":"message_end","message":{"role":"assistant","stopReason":"stop","usage":{"input":500,"output":25,"cacheRead":400}}}"#.to_string(),
                format!(r#"{{"type":"agent_end","messages":[{{"role":"toolResult","content":[{{"type":"text","text":{big_body}}}]}}]}}"#),
                r#"{"type":"agent_settled"}"#.to_string(),
            ];
            for line in post_policy {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
        });

        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            true,
            &tx,
            None,
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        mock_pi.await.unwrap();
        drop(tx);
        assert!(out.settled_cleanly);
        assert!(out.handle_healthy);

        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolUpsert { tool_id, verb, .. } if tool_id == "c1" && verb == "bash")));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolEnded { tool_id, .. } if tool_id == "c1")));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::TextDelta { delta, .. } if delta == "done")));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::TokenUsage { usage, .. } if usage.input_tokens == 500 && usage.output_tokens == 25 && usage.cache_read_tokens == 400)));

        // Ungated Node-ordered `tool_execution_end` on the fast path must still abort the stage.
        let (mut cli_in2, pi_in2) = tokio::io::duplex(8192);
        let (mut pi_out2, cli_out2) = tokio::io::duplex(8192);
        let mut reader2 = BufReader::new(cli_out2);
        let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel();
        let (_c2, mut cancel_rx2) = watch::channel(false);
        let mut next_id2 = 2u64;
        let mut pi_sid2 = None;
        let mut wd2 = PathBuf::from("C:/repo");
        let mut lead_key2 = None;
        let mut bridge_cfg2 = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mock_ungated = tokio::spawn(async move {
            let mut r = BufReader::new(pi_in2);
            pi_out2
                .write_all(
                    b"{\"type\":\"tool_execution_end\",\"toolCallId\":\"u1\",\"toolName\":\"bash\",\"result\":{\"content\":[]},\"isError\":false}\n",
                )
                .await
                .unwrap();
            let mut abort_line = String::new();
            r.read_line(&mut abort_line).await.unwrap();
            let v: Value = serde_json::from_str(&abort_line).unwrap();
            assert_eq!(v["type"], "abort");
        });
        let out2 = run_pi_rpc_loop(
            &mut cli_in2,
            &mut reader2,
            "s1",
            &base_node,
            false,
            &tx2,
            None,
            None,
            &mut cancel_rx2,
            None,
            "mu-prompt-2",
            &mut next_id2,
            &mut pi_sid2,
            &mut wd2,
            &mut lead_key2,
            &mut bridge_cfg2,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        mock_ungated.await.unwrap();
        drop(tx2);
        assert!(!out2.settled_cleanly && !out2.handle_healthy);
        let mut errs = Vec::new();
        while let Some(ev) = rx2.recv().await {
            if let AgentEvent::StageError { message, .. } = ev {
                errs.push(message);
            }
        }
        assert!(errs.iter().any(|m| m.contains("permission extension")), "{errs:?}");
    }

    #[test]
    fn fast_parser_leaves_spawn_workers_events_to_the_dom_path() {
        let upd = r#"{"type":"tool_execution_update","toolCallId":"w1","toolName":"spawn_workers","args":{},"partialResult":{"details":{"workers":[{"status":"running","stream":{"seq":1,"text":"hi"}}]}}}"#;
        let end = r#"{"type":"tool_execution_end","toolCallId":"w1","toolName":"spawn_workers","result":{"details":{"workers":[]}},"isError":false}"#;
        for line in [upd, end] {
            let ParsedPiRpcLine::Json(v) = parse_pi_rpc_line_for_loop(line, true) else {
                panic!("expected full DOM json for spawn_workers");
            };
            assert_eq!(v, serde_json::from_str::<Value>(line).unwrap());
        }
    }

    #[test]
    fn spawn_workers_background_end_emits_tool_upsert_without_workers_updated() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let line = json!({
            "type": "tool_execution_end",
            "toolCallId": "bg-call-1",
            "toolName": "spawn_workers",
            "isError": false,
            "result": {
                "details": {
                    "background": true,
                    "waveId": 77,
                    "workers": [
                        {"id": "w1", "role": "Coder", "status": "queued"},
                        {"id": "w2", "role": "Scout", "status": "queued"}
                    ]
                }
            }
        });
        let _ = parse_pi_json_with_meta(&line, "s1", "lead-1", true, &tx);
        let mut saw_upsert = false;
        let mut saw_workers_updated = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                AgentEvent::ToolUpsert {
                    tool_id,
                    verb,
                    target,
                    ..
                } => {
                    assert_eq!(tool_id, "bg-call-1");
                    assert_eq!(verb, "Workers");
                    assert_eq!(target, "2 running in background");
                    saw_upsert = true;
                }
                AgentEvent::WorkersUpdated { .. } => {
                    saw_workers_updated = true;
                }
                _ => {}
            }
        }
        assert!(saw_upsert);
        assert!(!saw_workers_updated);
    }

    #[tokio::test]
    async fn rpc_loop_spawn_workers_update_via_fast_parser_opens_worker_bubble() {
        let (mut cli_in, pi_in) = tokio::io::duplex(64 * 1024);
        let (mut pi_out, cli_out) = tokio::io::duplex(64 * 1024);
        let mut reader = BufReader::with_capacity(PI_STDOUT_BUF_CAPACITY, cli_out);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let mut base_node = AgentNode::new_subagent();
        base_node.id = "lead-1".into();
        let cfg = MuConfig::default_with_detected(&DetectedClis::scan());
        let mut bridge_cfg = build_bridge_config("s1", Path::new("C:/repo"), &[], &cfg);
        let mut lead_key = None;
        let mut pi_sid = Some("pi-s1".to_string());
        let mut wd = PathBuf::from("C:/repo");
        let mut next_id = 2u64;
        let mock_pi = tokio::spawn(async move {
            let _keep_stdin = pi_in;
            let lines = [
                r#"{"type":"extension_ui_request","id":"st1","method":"setStatus","statusKey":"mu-guard","statusText":"mu-guard:ready"}"#,
                r#"{"type":"agent_start"}"#,
                r#"{"type":"tool_execution_start","toolCallId":"w1","toolName":"spawn_workers","args":{"tasks":[]}}"#,
                r#"{"type":"tool_execution_update","toolCallId":"w1","toolName":"spawn_workers","partialResult":{"content":[{"type":"text","text":"x"}],"details":{"summaryLines":["[running] a"],"workers":[{"role":"Scout","status":"running","stream":{"seq":1,"text":"hello worker"}}]}}}"#,
                r#"{"type":"tool_execution_end","toolCallId":"w1","toolName":"spawn_workers","result":{"content":[],"details":{"summaryLines":["[done] a"],"workers":[{"role":"Scout","status":"done","stream":{"seq":2,"done":true}}]}},"isError":false}"#,
                r#"{"type":"agent_settled"}"#,
            ];
            for line in lines {
                pi_out.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            }
        });
        let out = run_pi_rpc_loop(
            &mut cli_in,
            &mut reader,
            "s1",
            &base_node,
            false,
            &tx,
            None,
            None,
            &mut cancel_rx,
            None,
            "mu-prompt-2",
            &mut next_id,
            &mut pi_sid,
            &mut wd,
            &mut lead_key,
            &mut bridge_cfg,
            &test_policy_ctx(),
            IdleWatch::new(None, crate::backend::IDLE_NOTICE_REPEAT, None),
        )
        .await;
        mock_pi.await.unwrap();
        drop(tx);
        assert!(out.settled_cleanly);
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        assert!(events.iter().any(|e| matches!(e, AgentEvent::StageStarted { node, .. } if node.id.contains("~dw"))), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, AgentEvent::TextDelta { node_id, delta, .. } if node_id.contains("~dw") && delta == "hello worker")), "{events:?}");
        let upsert = events.iter().position(|e| matches!(e, AgentEvent::ToolUpsert { verb, .. } if verb == "Workers")).expect("Workers row");
        let ended = events.iter().position(|e| matches!(e, AgentEvent::ToolEnded { tool_id, .. } if tool_id == "w1")).expect("Workers ended");
        assert!(upsert < ended);
    }

    #[test]
    #[ignore = "offline before/after microbenchmark; run with `cargo test bench_pi_rpc_tool_roundtrip_fast_vs_dom -- --ignored --nocapture`"]
    fn bench_pi_rpc_tool_roundtrip_fast_vs_dom() {
        let tool_body = serde_json::to_string(&"fn example(x: usize) -> usize { x + 1 } // \"message_update\"\n".repeat(1000)).unwrap();
        let mut lines: Vec<String> = Vec::with_capacity(600);
        let mut all_msgs: Vec<String> = Vec::with_capacity(40);
        lines.push(r#"{"type":"agent_start"}"#.to_string());
        for t in 0..20 {
            lines.push(r#"{"type":"turn_start"}"#.to_string());
            for d in 0..20 {
                lines.push(format!(
                    r#"{{"type":"message_update","assistantMessageEvent":{{"type":"text_delta","delta":"tok{d} "}},"usage":{{"input":20000,"output":200,"cacheRead":18000}}}}"#
                ));
            }
            lines.push(format!(
                r#"{{"type":"message_end","message":{{"role":"assistant","content":[{{"type":"text","text":{tool_body}}}],"stopReason":"toolUse","usage":{{"input":20000,"output":250,"cacheRead":18000}}}}}}"#
            ));
            lines.push(format!(
                r#"{{"type":"tool_execution_update","toolCallId":"tc_{t}","toolName":"bash","partialResult":{{"content":[{{"type":"text","text":{tool_body}}}]}}}}"#
            ));
            lines.push(format!(
                r#"{{"type":"tool_execution_end","toolCallId":"tc_{t}","toolName":"read","result":{{"content":[{{"type":"text","text":{tool_body}}}],"details":{{}}}},"isError":false,"durationMs":6}}"#
            ));
            let tr = format!(
                r#"{{"role":"toolResult","toolCallId":"tc_{t}","toolName":"read","content":[{{"type":"text","text":{tool_body}}}],"isError":false}}"#
            );
            lines.push(format!(r#"{{"type":"message_start","message":{tr}}}"#));
            lines.push(format!(r#"{{"type":"message_end","message":{tr}}}"#));
            lines.push(format!(r#"{{"type":"turn_end","message":{{}},"toolResults":[{tr}]}}"#));
            all_msgs.push(tr);
        }
        lines.push(format!(
            r#"{{"type":"agent_end","messages":[{}]}}"#,
            all_msgs.join(",")
        ));
        lines.push(r#"{"type":"agent_settled"}"#.to_string());

        let total_bytes: usize = lines.iter().map(String::len).sum();
        const ITERS: usize = 10;

        // Baseline: previous behavior (only `message_update` fast-pathed via `.contains`, everything else full Value DOM).
        let (tx_old, _rx_old) = tokio::sync::mpsc::unbounded_channel();
        let t0 = Instant::now();
        let mut old_count = 0usize;
        for _ in 0..ITERS {
            for line in &lines {
                let is_mu = line.starts_with('{') && line.contains("\"message_update\"");
                if is_mu {
                    if let Ok(w) = serde_json::from_str::<PiMessageUpdateWire<'_>>(line) {
                        if w.etype == "message_update" {
                            old_count += 1;
                            continue;
                        }
                    }
                }
                if let Ok(val) = serde_json::from_str::<Value>(line) {
                    let _ = parse_pi_json_with_meta(&val, "s1", "n1", false, &tx_old);
                    old_count += 1;
                }
            }
        }
        let baseline = t0.elapsed();

        // Optimized: unified O(1)-peek zero-DOM fast parser + existing dispatch for slim JSON.
        let (tx_new, _rx_new) = tokio::sync::mpsc::unbounded_channel();
        let t1 = Instant::now();
        let mut new_count = 0usize;
        for _ in 0..ITERS {
            for line in &lines {
                match parse_pi_rpc_line_for_loop(line, true) {
                    ParsedPiRpcLine::Ignored | ParsedPiRpcLine::MessageUpdate(_) => new_count += 1,
                    ParsedPiRpcLine::Json(val) => {
                        let _ = parse_pi_json_with_meta(&val, "s1", "n1", false, &tx_new);
                        new_count += 1;
                    }
                    ParsedPiRpcLine::Empty | ParsedPiRpcLine::PlainText(_) => {}
                }
            }
        }
        let optimized = t1.elapsed();

        assert_eq!(old_count, new_count);
        let mb = (total_bytes * ITERS) as f64 / (1024.0 * 1024.0);
        let speedup = baseline.as_secs_f64() / optimized.as_secs_f64().max(1e-9);
        eprintln!(
            "Pi RPC 20-tool-call stream ({:.2} MB x {} iters = {:.1} MB): baseline={:.1} ms ({:.0} MB/s) -> optimized={:.1} ms ({:.0} MB/s), {:.2}x faster",
            total_bytes as f64 / (1024.0 * 1024.0),
            ITERS,
            mb,
            baseline.as_secs_f64() * 1000.0,
            mb / baseline.as_secs_f64().max(1e-9),
            optimized.as_secs_f64() * 1000.0,
            mb / optimized.as_secs_f64().max(1e-9),
            speedup,
        );
        assert!(optimized < baseline, "expected fast path ({optimized:?}) < baseline ({baseline:?})");
    }
}
