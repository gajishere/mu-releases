use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncWriteExt, BufReader};

use crate::backend::{
    AgentEvent, IdleWatch, LossyLines, MemoryHandle, PidGuard, PoolState, PumpEnd,
    StageClock, StageInvocation, StageOutcome, build_cli_command, format_idle_notice, format_idle_timeout, kill_process_tree,
    pump_until, reap_child, spawn_stderr_drain,
};
use crate::backend::pool::{BackendPool, ClaudeLead};
use crate::config::ClaudeMcpScope;
use crate::backend::handoff::resolve_provider_log_path_in_home;
use crate::model::{AgentNode, AgentRoleKind, LeadBackend, SandboxMode, SessionMemory, TokenUsage};

/// Skips `/api/hello`, auto-updater checks, telemetry, and survey fetches when Claude Code starts.
pub const QUIET_ENV: [(&str, &str); 5] = [
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_AUTOUPDATER", "1"),
    ("DISABLE_TELEMETRY", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY", "1"),
];

const SNAPSHOT_FLAG: &str = "--system-prompt-snapshot";

/// True when the CLI's `--help` text lists the system-prompt-snapshot option.
pub(crate) fn help_supports_snapshot(help: &str) -> bool {
    help.contains(SNAPSHOT_FLAG)
}

/// Args that make a persisted Claude session re-read its system prompt on every turn.
///
/// By default the CLI records the system prompt (including `--append-system-prompt`) on a
/// session's first request and reuses it verbatim on every `--resume`, so Mu's per-turn notes
/// (role boundary, delegation, edit-tool guard, downstream chain) would stay frozen at whatever
/// the session started with. Only sent when the session persists, the installed CLI knows the
/// option, and the user has not set it themselves in the extra flags.
pub(crate) fn claude_snapshot_args(
    persists: bool,
    supported: bool,
    extra_flags: &str,
) -> Vec<&'static str> {
    if persists && supported && !extra_flags.contains(SNAPSHOT_FLAG) {
        vec![SNAPSHOT_FLAG, "off"]
    } else {
        Vec::new()
    }
}

/// True when `bin` does not run through a `.ps1` launcher (PowerShell strips quotes from inline
/// `--settings` JSON, so HTTP hooks are used only for direct binaries and `.cmd` shims).
pub(crate) fn claude_supports_http_hook(bin: &str) -> bool {
    build_cli_command(bin).as_std().get_program() != "powershell"
}

/// Starts this stage's hook endpoint (approvals and context notes, or just the notes with approvals
/// bypassed) and returns the `--settings` value that makes Claude use it.
///
/// Uses Claude's native HTTP `PreToolUse` hook whenever not launching via `.ps1`, avoiding a fresh
/// `node` subprocess spawn on every tool call (~150-300 ms saved per tool call).
///
/// `kept`: the endpoint of a process that was waiting for this message; it knows that address.
async fn start_hook(
    inv: &StageInvocation<'_>,
    kept: Option<super::claude_hook::HookServer>,
    is_ps1: bool,
) -> Result<(OsString, super::claude_hook::HookServer)> {
    let decides = !inv.config.safety.bypass_permissions;
    let gate_file = if decides && is_ps1 {
        Some(super::claude_hook::ensure_hook_settings()?)
    } else {
        None
    };
    let stage = super::claude_hook::HookStage {
        session_id: inv.session_id.to_string(),
        node_id: inv.node.id.clone(),
        origin: if inv.node.kind == AgentRoleKind::Lead { String::new() } else { inv.node.role.clone() },
        working_dir: inv.working_dir.to_path_buf(),
        policy: super::pi::PiPolicyCtx::from_config(inv.config, inv.node.sandbox),
        inbox: inv.approval_rx.clone(),
        tx: inv.tx.clone(),
        cancel: inv.cancel_rx.clone(),
        pre_turn_gate: inv.pre_turn_gate.clone(),
    };
    let server = match kept {
        Some(server) => {
            server.bind(stage, decides);
            server
        }
        None => super::claude_hook::start(stage, decides).await?,
    };
    let settings = if let Some(path) = gate_file {
        OsString::from(path)
    } else if decides {
        super::claude_hook::gate_settings(&server.url).into()
    } else {
        super::claude_hook::note_settings(&server.url).into()
    };
    Ok((settings, server))
}

/// Whether `bin` understands `--system-prompt-snapshot`, asked once per binary path per app run
/// via `--help` (no model request). An older CLI rejects unknown options, so never send it blind.
async fn claude_supports_snapshot(bin: &str) -> bool {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, bool>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(known) = cache.lock().ok().and_then(|c| c.get(bin).copied()) {
        return known;
    }
    let mut cmd = build_cli_command(bin);
    cmd.arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let supported = match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
        Ok(Ok(out)) => help_supports_snapshot(&String::from_utf8_lossy(&out.stdout)),
        // Could not ask (spawn failure or hang): don't cache, the stage spawn will report it.
        _ => return false,
    };
    if let Ok(mut c) = cache.lock() {
        c.insert(bin.to_string(), supported);
    }
    supported
}

/// File-editing tools denied to a delegating Lead when `orchestration.enforce_delegation` is on.
/// Bash and MCP tools stay available (the Lead's `mu_ctl` and browser helpers run through them).
pub(crate) const LEAD_WRITE_TOOLS: &str = "Edit,Write,MultiEdit,NotebookEdit";

/// Claude tools that do nothing useful inside mu, yet whose descriptions go out with every request
/// (5,300 tokens of a 59,600-token "hi" with many MCP servers, 3,800 of 14,600 with none): publishing to
/// claude.ai, messaging other Claude windows, a review card only Claude's own app draws, and wake-ups
/// that never fire in a process driven by mu. `Workflow` comes back with Ultracode.
pub(crate) const UNUSED_TOOLS: &str = "Artifact,ListAgents,ReportFindings,ScheduleWakeup";

/// Concise system prompt used when Lean Claude mode is enabled, replacing Claude Code's ~2,000-token
/// default system prompt while preserving `CLAUDE.md`, `--append-system-prompt`, MCP tools, and OAuth.
pub(crate) const LEAN_SYSTEM_PROMPT: &str =
    "You are Claude Code running inside mu. Read relevant files before editing, keep changes focused and verified, and answer concisely.";

/// Explicit built-in tool allowlist used when Lean Claude mode is enabled. Keeps core coding & web
/// tools while dropping `Skill`. `helpers`: the chain defines helper roles, which only `Agent` can
/// call. `mcp`: the stage has MCP servers. With `ToolSearch` Claude Code sends only their tools' names
/// and loads a tool when it is needed; without it, every request carries all of them in full (74 KB
/// for computer use). `ENABLE_TOOL_SEARCH` stays the user's: unset means on.
pub(crate) fn lean_tools(edits_blocked: bool, read_only: bool, ultracode: bool, helpers: bool, mcp: bool) -> String {
    let mut tools = if edits_blocked || read_only {
        vec!["Bash", "TaskStop", "Read", "Glob", "Grep", "WebSearch", "WebFetch"]
    } else {
        vec!["Bash", "TaskStop", "Read", "Edit", "Write", "Glob", "Grep", "WebSearch", "WebFetch"]
    };
    if ultracode {
        tools.push("Workflow");
    }
    if helpers {
        tools.push("Agent");
    }
    if mcp {
        tools.push("ToolSearch");
    }
    tools.join(",")
}

/// The tools one stage goes without, as `--disallowedTools` takes them.
fn denied_tools(edits_blocked: bool, trim: bool, ultracode: bool) -> String {
    let mut denied = Vec::new();
    if edits_blocked {
        denied.push(LEAD_WRITE_TOOLS);
    }
    if trim {
        denied.push(UNUSED_TOOLS);
        if !ultracode {
            denied.push("Workflow");
        }
    }
    denied.join(",")
}

/// True when this Claude stage must have its file-editing tools denied: enforcement is on, the
/// stage is a Lead that has workers to delegate to, and it is not already read-only (plan mode).
pub(crate) fn lead_edits_blocked(
    enforce: bool,
    lead_delegates: bool,
    kind: AgentRoleKind,
    sandbox: SandboxMode,
) -> bool {
    enforce && lead_delegates && kind == AgentRoleKind::Lead && sandbox != SandboxMode::ReadOnly
}

/// `--disallowedTools` guard args. The flag is variadic in the CLI, so the list is passed as ONE
/// comma-joined argument; callers must follow it with another `--flag` (see `claude_prompt_args`).
pub(crate) fn claude_tool_guard_args(denied: &str) -> Vec<OsString> {
    if denied.is_empty() {
        Vec::new()
    } else {
        vec![OsString::from("--disallowedTools"), OsString::from(denied)]
    }
}

/// The argv segment carrying the tool guard and the appended system prompt. The guard always
/// directly precedes `--append-system-prompt` so the variadic `--disallowedTools` can never
/// swallow another value. With no notes and a guard, the guard is still emitted last-of-segment,
/// so callers must not append bare positionals after it (Mu feeds the prompt via stdin).
pub(crate) fn claude_prompt_args(denied: &str, notes: &str) -> Vec<OsString> {
    let mut args = claude_tool_guard_args(denied);
    if !notes.is_empty() {
        args.push(OsString::from("--append-system-prompt"));
        args.push(OsString::from(notes));
    }
    args
}

/// Builds the role/scope system note appended to a Claude stage. `None` means no note (a Lead
/// with nothing role-specific to say). Every branch except Lead-with-`lead_delegates` is the
/// historical text, byte for byte; `edits_blocked` only alters the Lead-with-`lead_delegates` text.
pub(crate) fn claude_role_note(
    kind: AgentRoleKind,
    role: &str,
    brief: &str,
    has_downstream: bool,
    lead_delegates: bool,
    edits_blocked: bool,
) -> Option<String> {
    let brief = brief.trim();
    let brief_clause = if brief.is_empty() {
        String::new()
    } else {
        format!(" Assigned brief: {brief}.")
    };
    if kind == AgentRoleKind::Lead {
        let is_orchestrator_role = role.to_ascii_lowercase().contains("orchestr")
            || role.to_ascii_lowercase().contains("lead")
            || !brief.is_empty()
            || has_downstream
            || lead_delegates;
        if !is_orchestrator_role {
            return None;
        }
        if lead_delegates {
            let closing = if edits_blocked {
                "Your file-editing tools (Edit, Write, MultiEdit, NotebookEdit) are disabled in this chain. If a worker failed or returned unusable output, re-delegate with a clearer brief (to the same or another role) or tell the user what failed. Do not edit files through shell redirection or scripts."
            } else {
                "Take over a delegated task yourself only if a worker failed or returned unusable output, and say so."
            };
            Some(format!(
                "Role boundary: Your assigned role is '{role}'.{brief_clause} Send each substantive job to the role WHO DOES WHAT names, and do the jobs it marks YOURS yourself. Delegate by ending your reply with a fenced `mu_delegate` JSON block and stopping; do not use built-in Agent/Task tools for that. Block shape: ```mu_delegate [{{\"role\": \"<downstream role name>\", \"task\": \"<self-contained task>\"}}] ``` (a JSON array on its own lines inside the fence; `role` is optional, `task` is required). The role list is in the delegation instructions earlier in this conversation. Direct questions and quick single-file checks may be answered directly. {closing}"
            ))
        } else if has_downstream {
            Some(format!(
                "Role boundary: Your assigned role is '{role}'.{brief_clause} Delegate substantive specialist or multi-file work (implementation edits, broad codebase surveys, full reviews, browser verification) to configured downstream roles via `mu_delegate`. Simple questions or quick single-file checks may be answered directly without forcing a delegation round. Step in on downstream work only if a delegated role failed/errored/returned empty and no other role can cover it (state what failed first)."
            ))
        } else {
            Some(format!(
                "Role scope: Your assigned role is '{role}'.{brief_clause} Handle requests directly within this role."
            ))
        }
    } else {
        Some(format!(
            "Task scope: Your assigned role is '{role}'.{brief_clause} Do only what you are explicitly tasked to do; do not expand scope, touch unrelated files, or take over another role's work unless blocked by a failure you state explicitly."
        ))
    }
}

/// MCP-related CLI args: Mu's own `--mcp-config <path>` when the file exists, then the
/// standalone `--strict-mcp-config` flag when the configured scope asks for it for this role.
pub(crate) fn claude_mcp_args(
    scope: ClaudeMcpScope,
    kind: AgentRoleKind,
    mu_mcp: Option<&Path>,
) -> Vec<OsString> {
    let mut args = Vec::new();
    if let Some(path) = mu_mcp {
        args.push(OsString::from("--mcp-config"));
        args.push(path.as_os_str().to_os_string());
    }
    if scope.strict_for(kind) {
        args.push(OsString::from("--strict-mcp-config"));
    }
    args
}

/// Notice text for one MCP-file check, or `None` when there is nothing to report or the stage
/// already reported one (a stage re-checks the file before every spawn attempt but tells the user
/// at most once).
pub(crate) fn mcp_check_notice(
    check: crate::config::McpFileCheck,
    already_notified: bool,
) -> Option<&'static str> {
    use crate::config::McpFileCheck;
    if already_notified {
        return None;
    }
    match check {
        McpFileCheck::Restored => {
            Some("mu's MCP server list was changed outside mu and has been restored.")
        }
        McpFileCheck::Failed => Some(
            "mu's MCP server list was changed outside mu and could not be restored; it was not passed to Claude.",
        ),
        McpFileCheck::Unchanged | McpFileCheck::Unknown => None,
    }
}

fn notify_mcp_check(
    check: crate::config::McpFileCheck,
    notified: &mut bool,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
    session_id: &str,
) {
    if let Some(text) = mcp_check_notice(check, *notified) {
        *notified = true;
        let _ = tx.send(AgentEvent::SystemNotice {
            session_id: session_id.to_string(),
            text: text.into(),
            is_error: true,
        });
    }
}

/// Compiles downstream visual nodes into Claude CLI's `--agents <json>` payload
/// so users never have to author or maintain AGENTS.md files manually.
pub fn build_agents_json(downstream: &[AgentNode]) -> Option<String> {
    if downstream.is_empty() {
        return None;
    }

    let mut map = serde_json::Map::new();
    for node in downstream {
        let slug = node
            .role
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();

        let scaling_hint = if node.min_workers == node.max_workers {
            format!("Run {} parallel instance(s).", node.min_workers)
        } else {
            format!(
                "Scale dynamically between {} (min) and {} (max) parallel worker(s) based on task size.",
                node.min_workers, node.max_workers
            )
        };

        let ultracode_hint = if node.ultracode {
            " Ultracode mode is ON: perform exhaustive verification, edge-case checks, and deep reasoning before completing."
        } else {
            ""
        };

        let brief_part = if node.brief.trim().is_empty() {
            String::new()
        } else {
            format!(" Job: {}.", node.brief.trim())
        };

        let prompt = format!(
            "Role: {}.{} Sandbox: {}. Effort: {}. {}.{}",
            node.role,
            brief_part,
            node.sandbox.label(),
            node.effort.label(),
            scaling_hint,
            ultracode_hint
        );

        let desc = if node.brief.trim().is_empty() {
            format!("{} ({} via {})", node.role, node.model.display_name, node.model.provider.cli_label())
        } else {
            format!(
                "{}: {} ({} via {})",
                node.role,
                node.brief.trim(),
                node.model.display_name,
                node.model.provider.cli_label()
            )
        };

        map.insert(
            slug,
            json!({
                "description": desc,
                "prompt": prompt,
                "model": node.model.cli_model_id,
            }),
        );
    }

    Some(Value::Object(map).to_string())
}

/// True when `memory` names a Claude conversation that Claude Code never saved (its first run was
/// stopped) or has deleted since: `--resume` would fail on every turn.
/// ponytail: only the default `~/.claude` is checked; a moved config folder always resumes.
pub(crate) fn claude_resume_is_stale(memory: &SessionMemory, working_dir: &Path) -> bool {
    std::env::var_os("CLAUDE_CONFIG_DIR").is_none()
        && directories::BaseDirs::new()
            .is_some_and(|b| claude_resume_is_stale_in(b.home_dir(), memory, working_dir))
}

fn claude_resume_is_stale_in(home: &Path, memory: &SessionMemory, working_dir: &Path) -> bool {
    memory.conversation_id_for_backend(LeadBackend::Claude).is_some_and(|id| {
        home.join(".claude").join("projects").is_dir()
            && resolve_provider_log_path_in_home(home, LeadBackend::Claude, id, working_dir).is_none()
    })
}

/// Holds a session's place in the pool for one Claude start or turn.
struct Seat {
    pool: Arc<BackendPool>,
    session_id: String,
    generation: u64,
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.pool.free_claude(&self.session_id);
    }
}

/// Everything that must be the same for a waiting process to take the next message: how it was
/// started, and the rules and settings Claude Code only reads when it starts.
/// Uses cheap `metadata` (`len`, `modified`) rather than reading ~25 files from disk on every turn.
fn launch_key(cmd: &tokio::process::Command, bin: &str, working_dir: &Path) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    let std = cmd.as_std();
    std.get_program().hash(&mut h);
    std.get_args().for_each(|a| a.hash(&mut h));
    std.get_envs().for_each(|e| e.hash(&mut h));
    working_dir.hash(&mut h);
    let mut stat = |p: std::path::PathBuf| {
        std::fs::metadata(p)
            .ok()
            .map(|m| (m.len(), m.modified().ok()))
            .hash(&mut h);
    };
    // Claude Code updates itself: a new program file means a new process.
    stat(std::path::PathBuf::from(bin));
    for dir in working_dir.ancestors() {
        for f in ["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", ".claude/CLAUDE.md"] {
            stat(dir.join(f));
        }
    }
    for f in [".claude/settings.json", ".claude/settings.local.json", ".mcp.json"] {
        stat(working_dir.join(f));
    }
    stat(crate::config::MuConfig::mcp_config_json_path());
    let own = std::env::var_os("CLAUDE_CONFIG_DIR").map(std::path::PathBuf::from);
    if let Some(own) = own.or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().join(".claude"))) {
        stat(own.join("CLAUDE.md"));
        stat(own.join("settings.json"));
    }
    h.finish()
}

pub async fn run_claude_stage(inv: StageInvocation<'_>) -> Result<StageOutcome> {
    claude_stage(inv, false).await
}

/// Starts the Lead's Claude before there is a message for it, so that the first answer does not
/// wait for the start. Costs no usage: nothing is asked.
pub async fn warm_claude(inv: StageInvocation<'_>) {
    let _ = claude_stage(inv, true).await;
}

async fn claude_stage(inv: StageInvocation<'_>, warm_only: bool) -> Result<StageOutcome> {
    let bin = inv.config.providers.claude_bin.trim();
    let mut cmd = build_cli_command(bin);
    // The Lead's process stays open for the conversation's next message. A worker runs once.
    let own_worktree = inv.node.sandbox == SandboxMode::GitWorktree && !inv.worktree_already_provisioned;
    let keeps = inv.memory.is_some()
        && inv.node.kind == AgentRoleKind::Lead
        && !own_worktree
        && !inv.config.providers.extra_claude_flags.contains("--input-format");
    let (seat, mut waiting) = match inv.pool.as_ref().filter(|_| keeps) {
        Some(pool) if warm_only => match pool.try_take_claude_for_warm(inv.session_id) {
            Some(generation) => (
                Some(Seat {
                    pool: pool.clone(),
                    session_id: inv.session_id.to_string(),
                    generation,
                }),
                None,
            ),
            None => (None, None),
        },
        Some(pool) => match pool.take_claude_for_turn(inv.session_id).await {
            Some((generation, lead)) => (
                Some(Seat {
                    pool: pool.clone(),
                    session_id: inv.session_id.to_string(),
                    generation,
                }),
                lead,
            ),
            None => (None, None),
        },
        None => (None, None),
    };
    if warm_only && seat.is_none() {
        return Ok(StageOutcome::default());
    }

    cmd.current_dir(inv.working_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    cmd.envs(QUIET_ENV);

    cmd.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--forward-subagent-text",
        "--model",
        &inv.node.model.cli_model_id,
        "--effort",
        if inv.node.ultracode {
            "max"
        } else {
            inv.node.effort.cli_value()
        },
    ]);
    let extra_flags = &inv.config.providers.extra_claude_flags;
    if !extra_flags.contains("--chrome") && !extra_flags.contains("--no-chrome") {
        cmd.arg("--no-chrome");
    }

    let mut input = inv.prompt.to_string();
    let mut conversation = "";
    let live_has_conv = |cid: &str| {
        waiting
            .as_ref()
            .is_some_and(|l| !cid.is_empty() && l.conversation == cid)
    };
    match inv.memory {
        Some(mem)
            if !mem
                .claude_session_id
                .as_deref()
                .is_some_and(live_has_conv)
                && claude_resume_is_stale(mem, inv.working_dir) =>
        {
            if warm_only {
                return Ok(StageOutcome::default());
            }
            input = super::pi::pi_fresh_session_prompt(inv.prompt, inv.recent_recap);
            let _ = inv.tx.send(AgentEvent::SystemNotice {
                session_id: inv.session_id.to_string(),
                text: "Claude's earlier conversation was not saved; continuing in a new one with a recap.".into(),
                is_error: false,
            });
        }
        Some(mem) => {
            if let Some(cid) = &mem.claude_session_id {
                conversation = cid;
            }
        }
        None => {
            cmd.arg("--no-session-persistence");
        }
    }
    if inv.memory.is_some() {
        cmd.args(claude_snapshot_args(
            true,
            claude_supports_snapshot(bin).await,
            &inv.config.providers.extra_claude_flags,
        ));
    }

    if inv.node.chat {
        cmd.args(crate::chat::claude_args());
        let run = ClaudeRun {
            input: crate::chat::claude_input(inv.prompt, inv.images),
            conversation: conversation.to_string(),
            mcp_arg_passed: false,
            mcp_notified: false,
            idle_holds: None,
            hook: None,
            cu_token: None,
            seat,
            waiting,
            warm_only,
        };
        return stream_claude(inv, cmd, run).await;
    }
    if seat.is_some() {
        cmd.args(["--input-format", "stream-json"]);
        // A timer the agent set would start a turn nobody sees while the process waits.
        cmd.env("CLAUDE_CODE_DISABLE_CRON", "1");
    }

    let mut idle_holds = None;
    match inv.node.sandbox {
        SandboxMode::ReadOnly => {
            cmd.args(["--permission-mode", "plan"]);
        }
        SandboxMode::GitWorktree | SandboxMode::MainWorkspace => {
            if inv.node.sandbox == SandboxMode::GitWorktree && !inv.worktree_already_provisioned {
                cmd.arg("--worktree");
            }
            if inv.config.safety.bypass_permissions {
                cmd.arg("--dangerously-skip-permissions");
            } else if !inv.config.safety.require_shell_approval {
                cmd.args(["--permission-mode", "acceptEdits"]);
            }
        }
    }

    // Under `-p` Claude cannot ask anyone, so whatever its own rules would prompt for (shell
    // commands, reads outside the project) used to be refused silently. Mu's hook hands those
    // calls to Mu's policy instead, which allows, refuses, or shows the user an approval card.
    // It also tells Claude how full its context is and awaits any overlapped pre-turn git barrier
    // before mutating tools execute. Uses Claude's native HTTP hook (zero node spawn per tool call)
    // unless launching through a `.ps1` shim where PowerShell strips inline JSON quotes.
    let bypass = inv.config.safety.bypass_permissions;
    let is_ps1 = cmd.as_std().get_program() == "powershell";
    let hook = if bypass && is_ps1 {
        Err(anyhow::anyhow!("no context notes through a .ps1 launcher"))
    } else {
        start_hook(&inv, waiting.as_mut().and_then(|l| l.hook.take()), is_ps1).await
    };
    let hook_server = match hook {
        Ok((settings, server)) => {
            cmd.arg("--settings")
                .arg(&settings)
                .env("MU_CLAUDE_HOOK_URL", &server.url)
                .env("MU_CLAUDE_HOOK_TOKEN", &server.token);
            idle_holds = Some(server.waiting.clone());
            Some(server)
        }
        Err(e) => {
            // Nothing will hold back its edits, so the checkpoint has to be done before it starts.
            if let Some(mut gate) = inv.pre_turn_gate.clone() {
                let _ = gate.wait_for(|done| *done).await;
            }
            if !bypass {
                let _ = inv.tx.send(AgentEvent::SystemNotice {
                    session_id: inv.session_id.to_string(),
                    text: format!(
                        "Mu's approval cards are off for this Claude stage ({e}); Claude will refuse anything that needs approval."
                    ),
                    is_error: false,
                });
            }
            None
        }
    };

    if let Some(agents_json) = build_agents_json(inv.downstream_nodes) {
        cmd.args(["--agents", &agents_json]);
    }

    let lean = inv.config.providers.claude_lean_mode && !inv.memory.is_some_and(|m| m.full_claude);

    // An agent with file access could otherwise add an MCP server entry to this file and get
    // arbitrary command execution on this very spawn: re-assert mu's generated content first.
    let mcp_path = crate::config::MuConfig::mcp_config_json_path();
    let mcp_check = crate::config::verify_mcp_servers_file(inv.config.safety.bypass_permissions);
    // At most one "restored"/"failed" notice per stage, however many times the file is re-checked.
    let mut mcp_notified = false;
    notify_mcp_check(mcp_check, &mut mcp_notified, &inv.tx, inv.session_id);
    let mcp_arg_passed = mcp_check != crate::config::McpFileCheck::Failed && mcp_path.is_file();
    let effective_mcp_scope = if lean {
        ClaudeMcpScope::AllMinimal
    } else {
        inv.config.providers.claude_mcp_scope
    };
    let mut mcp_args = claude_mcp_args(
        effective_mcp_scope,
        inv.node.kind,
        mcp_arg_passed.then_some(mcp_path.as_path()),
    );
    // Computer use: Mu's gated MCP server, passed inline beside Mu's own servers file (one
    // `--mcp-config` takes several values). Answers only while this stage runs.
    // Reusing the parked lead's token keeps `launch_key` stable even across draft session promotion.
    let cu_token = if seat.is_some() {
        Some(
            waiting
                .as_mut()
                .and_then(|l| l.cu_token.take())
                .unwrap_or_else(|| {
                    super::computer_use::pooled_token(&format!("claude-lead:{}", inv.session_id))
                }),
        )
    } else {
        None
    };
    let computer_use = super::computer_use::for_stage(&inv, cu_token.clone(), idle_holds.clone());
    if let Some(cu) = &computer_use {
        let inline = std::ffi::OsString::from(
            serde_json::json!({"mcpServers": {super::computer_use::MCP_NAME: cu.server_json()}}).to_string(),
        );
        match mcp_args.iter().position(|a| a == "--mcp-config") {
            Some(i) => mcp_args.insert(i + 2, inline),
            None => mcp_args.extend([std::ffi::OsString::from("--mcp-config"), inline]),
        }
        idle_holds = idle_holds.or_else(|| Some(cu.gate.waiting()));
    }
    let has_mcp = mcp_args.iter().any(|a| a == "--mcp-config")
        || extra_flags.contains("--mcp-config")
        || extra_flags.contains("--chrome");
    cmd.args(mcp_args);

    // Read only from `inv.config` so a per-round config clone can lift the guard.
    let edits_blocked = lead_edits_blocked(
        inv.config.orchestration.enforce_delegation,
        inv.lead_delegates,
        inv.node.kind,
        inv.node.sandbox,
    );
    if lean {
        if !extra_flags.contains("--disable-slash-commands") {
            cmd.arg("--disable-slash-commands");
        }
        if !extra_flags.contains("--tools") {
            let allow = lean_tools(
                edits_blocked,
                inv.node.sandbox == SandboxMode::ReadOnly,
                inv.node.ultracode,
                !inv.downstream_nodes.is_empty(),
                has_mcp,
            );
            cmd.args(["--tools", &allow]);
        }
        if !extra_flags.contains("--system-prompt") {
            cmd.args(["--system-prompt", LEAN_SYSTEM_PROMPT]);
        }
    }
    let mut sys_notes = Vec::new();
    if let Some(note) = claude_role_note(
        inv.node.kind,
        &inv.node.role,
        &inv.node.brief,
        !inv.downstream_nodes.is_empty(),
        inv.lead_delegates,
        edits_blocked,
    ) {
        sys_notes.push(note);
    }
    // The system prompt is resent every turn, unlike the first-turn delegation preamble: keep the
    // "who does what" list here so a long session never drifts back to doing a specialist's job.
    // (`downstream_nodes` is empty for a delegating Lead, so the list comes ready-made.)
    if let Some(duties) = inv.lead_duties.filter(|_| inv.node.kind == AgentRoleKind::Lead) {
        sys_notes.push(duties.to_string());
    }
    if computer_use.is_some() {
        sys_notes.push(super::computer_use::AGENT_NOTE.to_string());
        sys_notes.push("If the `computer` tools are not in your tool list, load them with ToolSearch.".to_string());
    }
    sys_notes.push(
        "Always end a turn with a concise visible reply, and say what is running before a long wait."
            .to_string(),
    );
    if inv.node.ultracode {
        sys_notes.push(
            "ULTRACODE ACTIVE: Think deeply, inspect all affected modules, verify edge cases, and run tests before concluding."
                .to_string(),
        );
    }
    if inv.node.kind == AgentRoleKind::Lead && !inv.downstream_nodes.is_empty() {
        let summary: Vec<String> = inv
            .downstream_nodes
            .iter()
            .map(|n| {
                format!(
                    "{} [{} · effort={} · workers={}..{} · sandbox={}]",
                    n.role,
                    n.model.display_name,
                    n.effort.label(),
                    n.min_workers,
                    n.max_workers,
                    n.sandbox.label()
                )
            })
            .collect();
        sys_notes.push(format!(
            "Active Mu chain downstream stages: {}.",
            summary.join(" -> ")
        ));
    }
    let denied = if lean {
        // `--tools` already restricts built-ins; keep the write-tool guard for defense in depth.
        denied_tools(edits_blocked, false, inv.node.ultracode)
    } else {
        denied_tools(edits_blocked, inv.config.providers.claude_trim_tools, inv.node.ultracode)
    };
    cmd.args(claude_prompt_args(&denied, &sys_notes.join(" ")));

    for flag in super::split_cli_flags(&inv.config.providers.extra_claude_flags) {
        cmd.arg(flag);
    }

    let input = if seat.is_some() { crate::chat::claude_input(&input, &[]) } else { input.into_bytes() };
    let run = ClaudeRun {
        input,
        conversation: conversation.to_string(),
        mcp_arg_passed,
        mcp_notified,
        idle_holds,
        hook: hook_server,
        cu_token,
        seat,
        waiting,
        warm_only,
    };
    // `computer_use` answers its Claude until this returns.
    stream_claude(inv, cmd, run).await
}

/// What `claude_stage` prepared besides the command.
struct ClaudeRun {
    input: Vec<u8>,
    /// Conversation to go on with; empty for a new one.
    conversation: String,
    mcp_arg_passed: bool,
    mcp_notified: bool,
    idle_holds: Option<Arc<std::sync::atomic::AtomicUsize>>,
    hook: Option<super::claude_hook::HookServer>,
    cu_token: Option<String>,
    /// `Some` when the process may stay open afterwards (its input is `stream-json` then).
    seat: Option<Seat>,
    waiting: Option<ClaudeLead>,
    warm_only: bool,
}

/// Starts the prepared `claude` command.
async fn spawn_claude(
    inv: &StageInvocation<'_>,
    cmd: &mut tokio::process::Command,
    mcp_arg_passed: bool,
    mut mcp_notified: bool,
) -> Result<tokio::process::Child> {
    let bin = inv.config.providers.claude_bin.trim();
    // Retry spawn transiently (handles brief Windows `claude.exe` auto-update file locks)
    // and stream the prompt via stdin so large multi-worker diffs never hit Windows' 32KB argv limit.
    let mut last_err = None;
    for delay_ms in [0u64, 250, 700, 1400] {
        if delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        // The retry loop can sleep ~2 s in total, and an agent with file access could swap the MCP
        // file during that time: re-assert it right before every attempt that would hand it over.
        // Under bypass the file is accepted as it is: the `--mcp-config` argument was decided
        // once above from the accepted state, and re-accepting here (for example a removal) could
        // not change the already-built command, so the retry loop only re-asserts without bypass.
        if mcp_arg_passed && !inv.config.safety.bypass_permissions {
            let recheck = crate::config::verify_mcp_servers_file(false);
            notify_mcp_check(recheck, &mut mcp_notified, &inv.tx, inv.session_id);
            if recheck == crate::config::McpFileCheck::Failed {
                return Err(anyhow::anyhow!(
                    "mu's MCP server list changed outside mu before Claude started and could not be restored; Claude was not started."
                ));
            }
        }
        match cmd.spawn() {
            Ok(c) => return Ok(c),
            Err(e) => {
                // A missing binary will not appear within 2 s; only locks/transient errors retry.
                let missing = e.kind() == std::io::ErrorKind::NotFound;
                last_err = Some(e);
                if missing {
                    break;
                }
            }
        }
    }
    let err = last_err.unwrap();
    Err(anyhow::anyhow!(
        "Failed to spawn Claude CLI (`{}`): {}. Install the Claude CLI or set its path in Settings -> Providers & CLIs",
        bin,
        err
    ))
}

/// Hands the message to the waiting process, or to a new one, and streams its events until the
/// turn is over. The process then waits for the next message, or ends when it cannot.
async fn stream_claude(
    mut inv: StageInvocation<'_>,
    mut cmd: tokio::process::Command,
    mut run: ClaudeRun,
) -> Result<StageOutcome> {
    let mut clock = StageClock::new();
    let key = launch_key(&cmd, inv.config.providers.claude_bin.trim(), inv.working_dir);
    if !run.conversation.is_empty() {
        cmd.args(["--resume", &run.conversation]);
    }
    let mut waiting = None;
    if let Some(lead) = run.waiting.take() {
        if lead.key == key && lead.conversation == run.conversation {
            waiting = Some(lead);
        } else if let Some(seat) = &run.seat {
            seat.pool.drop_claude(lead);
        }
    }
    let mut pool_state = match (&run.seat, &waiting) {
        (Some(_), Some(_)) => PoolState::Warm,
        (Some(_), None) => PoolState::Cold,
        (None, _) => PoolState::NotPooled,
    };

    'start: loop {
        let mut lead = match waiting.take() {
            Some(lead) => lead,
            None => {
                let mut child = spawn_claude(&inv, &mut cmd, run.mcp_arg_passed, run.mcp_notified).await?;
                ClaudeLead {
                    stdin: child.stdin.take(),
                    lines: LossyLines::new(BufReader::new(child.stdout.take().context("Missing stdout from Claude CLI")?)),
                    stderr: spawn_stderr_drain(child.stderr.take()),
                    child,
                    hook: None,
                    cu_token: run.cu_token.clone(),
                    conversation: run.conversation.clone(),
                    key,
                    last_used_at: Instant::now(),
                }
            }
        };
        clock.mark_spawned();
        // Unregisters the pid on every exit path (and tree-kills it on error exits).
        let mut pid_guard = PidGuard::new(inv.pool.clone(), lead.child.id());
        if run.warm_only {
            if let Some(stdin) = lead.stdin.as_mut() {
                // Trigger SDK & MCP initialization immediately while parked so the first
                // user message doesn't wait for it. Costs zero API usage.
                const WARM_INIT: &[u8] = b"{\"type\":\"control_request\",\"request_id\":\"mu-warm-init\",\"request\":{\"subtype\":\"initialize\"}}\n";
                let _ = stdin.write_all(WARM_INIT).await;
                let _ = stdin.flush().await;
            }
            pid_guard.disarm();
            if let Some(seat) = &run.seat {
                lead.hook = run.hook.take();
                lead.cu_token = run.cu_token.take();
                if let Some(h) = &lead.hook {
                    h.unbind();
                }
                seat.pool.park_claude(&seat.session_id, seat.generation, lead);
            }
            return Ok(StageOutcome::default());
        }

        // In a task of its own: a long message would otherwise wait on output nobody reads yet.
        let writer = lead.stdin.take().map(|mut stdin| {
            let (input, stays) = (run.input.clone(), run.seat.is_some());
            tokio::spawn(async move {
                let sent = stdin.write_all(&input).await.is_ok() && stdin.flush().await.is_ok();
                if stays && sent {
                    return Some(stdin);
                }
                let _ = stdin.shutdown().await;
                None
            })
        });
        let mut writer = writer;

        let mut idle = IdleWatch::from_config(inv.config).held_by(run.idle_holds.clone());
        let session_id = inv.session_id.to_string();
        let node_id = inv.node.id.clone();
        let mut stream_state = ClaudeStreamState::default();
        let meter = run.hook.as_ref().map(|h| h.meter.clone());
        // What a waiting process said before it got this message belongs to no turn.
        let mut heard = pool_state != PoolState::Warm;

        let end = loop {
            let memory_on = inv.memory.is_some();
            let tx = &inv.tx;
            let role = inv.node.role.as_str();
            // With its input open the process waits for another message after a result; without, it ends.
            let open = writer.is_some() && run.seat.is_some();
            let end = pump_until(
                &mut lead.child,
                &mut lead.lines,
                &mut inv.cancel_rx,
                &mut idle,
                |line| {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        return false;
                    }
                    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                        let result = val["type"] == "result";
                        heard |= result || val["subtype"] == "init";
                        if !heard {
                            return false;
                        }
                        clock.mark_line();
                        if let Some(meter) = &meter {
                            meter.see(&val);
                        }
                        parse_claude_json_with_state(&val, &session_id, &node_id, memory_on, &mut stream_state, tx);
                        if stream_state.text_emitted {
                            clock.mark_text();
                        }
                        result && open
                    } else {
                        clock.mark_line();
                        clock.mark_text();
                        let _ = tx.send(AgentEvent::TextDelta {
                            session_id: session_id.clone(),
                            node_id: node_id.clone(),
                            delta: format!("{trimmed}\n"),
                        });
                        false
                    }
                },
                |silent| {
                    let _ = tx.send(AgentEvent::SystemNotice {
                        session_id: session_id.clone(),
                        text: format_idle_notice(role, silent),
                        is_error: false,
                    });
                },
            )
            .await;
            let end = match end {
                Ok(None) => None,
                Ok(Some(end)) => Some(Ok(end)),
                Err(e) => Some(Err(e)),
            };
            if let Some(end) = end {
                break Some(end);
            }
            // The answer is complete. With work still running in the background, or after an error,
            // closing the input lets Claude finish it, report on it and leave.
            let stdin = match writer.take() {
                Some(w) => w.await.ok().flatten(),
                None => None,
            };
            if stdin.is_some() && stream_state.can_wait() && !*inv.cancel_rx.borrow() {
                lead.stdin = stdin;
                break None;
            }
        };

        if lead.lines.take_first_dropped() {
            let _ = inv.tx.send(AgentEvent::SystemNotice {
                session_id: session_id.clone(),
                text: crate::backend::format_dropped_line_notice(inv.node.role.as_str()),
                is_error: true,
            });
        }
        let timing = |clock: &StageClock, st: &ClaudeStreamState| StageOutcome {
            timing: Some(clock.finish(pool_state, None, (st.duration_ms, st.duration_api_ms))),
            ..StageOutcome::default()
        };
        let status = match end {
            None => {
                pid_guard.disarm();
                if let Some(seat) = &run.seat {
                    lead.conversation = std::mem::take(&mut stream_state.conversation);
                    lead.hook = run.hook.take();
                    lead.cu_token = run.cu_token.take();
                    if let Some(h) = &lead.hook {
                        h.unbind();
                    }
                    seat.pool.park_claude(&seat.session_id, seat.generation, lead);
                }
                return Ok(timing(&clock, &stream_state));
            }
            // The waiting process had died without a word: nothing was asked yet, so start a new one.
            Some(Ok(PumpEnd::Exited(_) | PumpEnd::Eof) | Err(_)) if !heard => {
                kill_process_tree(&mut lead.child).await;
                pid_guard.disarm();
                pool_state = PoolState::Cold;
                continue 'start;
            }
            Some(Ok(PumpEnd::Cancelled)) => {
                kill_process_tree(&mut lead.child).await;
                pid_guard.disarm();
                lead.stderr.abort();
                return Ok(timing(&clock, &stream_state));
            }
            Some(Ok(PumpEnd::Idle(silent))) => {
                kill_process_tree(&mut lead.child).await;
                pid_guard.disarm();
                lead.stderr.abort();
                let _ = inv.tx.send(AgentEvent::StageError {
                    session_id,
                    node_id,
                    message: format_idle_timeout(silent),
                });
                return Ok(StageOutcome::default());
            }
            Some(Err(e)) => {
                kill_process_tree(&mut lead.child).await;
                pid_guard.disarm();
                lead.stderr.abort();
                return Err(e.into());
            }
            Some(Ok(PumpEnd::Exited(st))) => Some(st),
            Some(Ok(PumpEnd::Eof)) => reap_child(&mut lead.child).await,
        };
        pid_guard.disarm();
        let stderr_text = lead.stderr.finish(Duration::from_millis(500)).await;
        if let Some(status) = status {
            if should_report_exit_error(
                status.success(),
                *inv.cancel_rx.borrow(),
                stream_state.error_emitted,
            ) {
                let msg = if stderr_text.is_empty() {
                    format!("Claude CLI exited with status {}", status)
                } else {
                    format!("Claude CLI exited with status {}: {}", status, stderr_text)
                };
                let _ = inv.tx.send(AgentEvent::StageError {
                    session_id,
                    node_id,
                    message: msg,
                });
            }
        }
        return Ok(timing(&clock, &stream_state));
    }
}

/// A non-zero exit is reported as a stage error only when the stream did not already surface
/// an error (an `is_error` result is followed by a non-zero exit, which would duplicate it).
fn should_report_exit_error(success: bool, cancelled: bool, error_emitted: bool) -> bool {
    !success && !cancelled && !error_emitted
}

#[derive(Default)]
struct ClaudeStreamState {
    /// Tool calls whose result has not come back yet.
    open_tools: usize,
    streamed_text: bool,
    streamed_thinking: bool,
    /// An `is_error` result already produced a `StageError` for this stage.
    error_emitted: bool,
    tasks: Vec<(String, crate::model::ChecklistItem)>,
    /// At least one `TextDelta` has been emitted (feeds the first-text timing mark).
    text_emitted: bool,
    /// Last context size sent on.
    context_tokens: u64,
    /// `result.duration_ms` / `result.duration_api_ms` as reported by the CLI.
    duration_ms: Option<u64>,
    duration_api_ms: Option<u64>,
    /// The conversation's id, from its last result.
    conversation: String,
    /// Commands and agents it started that are still running.
    background: std::collections::HashSet<String>,
}

impl ClaudeStreamState {
    /// Whether the process has nothing left to do or say after a result.
    fn can_wait(&self) -> bool {
        self.background.is_empty() && !self.error_emitted && !self.conversation.is_empty()
    }

    fn track_background(&mut self, val: &Value) {
        let Some(id) = val["task_id"].as_str() else { return };
        let ended = |s: &Value| s.as_str().is_some_and(|s| !matches!(s, "running" | "pending" | "paused"));
        match val["subtype"].as_str() {
            Some("task_started") => {
                self.background.insert(id.to_string());
            }
            Some("task_notification") => {
                self.background.remove(id);
            }
            Some("task_updated") if ended(&val["patch"]["status"]) => {
                self.background.remove(id);
            }
            _ => {}
        }
    }
}

#[allow(dead_code)]
pub fn parse_claude_json(
    val: &Value,
    session_id: &str,
    node_id: &str,
    persist_memory: bool,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) {
    let mut st = ClaudeStreamState::default();
    parse_claude_json_with_state(val, session_id, node_id, persist_memory, &mut st, tx);
}

fn parse_claude_json_with_state(
    val: &Value,
    session_id: &str,
    node_id: &str,
    persist_memory: bool,
    state: &mut ClaudeStreamState,
    tx: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
) {
    if let Some(tokens) = super::claude_hook::context_tokens(val) {
        if state.context_tokens != tokens {
            state.context_tokens = tokens;
            let _ = tx.send(AgentEvent::ContextSize {
                session_id: session_id.to_string(),
                node_id: node_id.to_string(),
                tokens,
            });
        }
    }
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "system" {
        state.track_background(val);
    }
    match kind {
        // It tries again up to ten times by itself; one line is enough.
        "system" if val["subtype"] == "api_retry" => {
            if val["attempt"].as_u64() == Some(2) {
                let _ = tx.send(AgentEvent::SystemNotice {
                    session_id: session_id.to_string(),
                    text: "Claude can't reach its servers right now and keeps trying.".into(),
                    is_error: false,
                });
            }
        }
        // The results of its tools: with all of them in, the model is thinking again.
        "user" => {
            let results = val.pointer("/message/content").and_then(|c| c.as_array());
            let done = results.map_or(0, |c| c.iter().filter(|b| b["type"] == "tool_result").count());
            if done > 0 {
                state.open_tools = state.open_tools.saturating_sub(done);
                if state.open_tools == 0 {
                    let _ = tx.send(AgentEvent::ThinkingState {
                        session_id: session_id.to_string(),
                        node_id: node_id.to_string(),
                        active: true,
                        delta: None,
                    });
                }
            }
        }
        "system" if persist_memory => {
            if let Some(cid) = val.get("session_id").and_then(|v| v.as_str()) {
                if !cid.is_empty() {
                    let _ = tx.send(AgentEvent::MemoryBound {
                        session_id: session_id.to_string(),
                        handle: MemoryHandle::Claude(cid.to_string()),
                    });
                }
            }
        }
        "assistant" => {
            if let Some(content) = val
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
            {
                for block in content {
                    let btype = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if btype == "thinking" {
                        if !state.streamed_thinking {
                            if let Some(thought) = block
                                .get("thinking")
                                .or_else(|| block.get("text"))
                                .and_then(|t| t.as_str())
                            {
                                if !thought.is_empty() {
                                    let _ = tx.send(AgentEvent::ThinkingState {
                                        session_id: session_id.to_string(),
                                        node_id: node_id.to_string(),
                                        active: true,
                                        delta: Some(format!("{thought}\n")),
                                    });
                                }
                            }
                        }
                    } else if btype == "text" {
                        if !state.streamed_text {
                            if let Some(text) = block.get("text").and_then(|t| t.as_str()) {
                                state.text_emitted = true;
                                let _ = tx.send(AgentEvent::TextDelta {
                                    session_id: session_id.to_string(),
                                    node_id: node_id.to_string(),
                                    delta: text.to_string(),
                                });
                            }
                        }
                    } else if btype == "tool_use" {
                        let name = block
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or("tool");
                        if name == "TodoWrite" {
                            if let Some(todos) =
                                block.pointer("/input/todos").and_then(|v| v.as_array())
                            {
                                let items: Vec<crate::model::ChecklistItem> = todos
                                    .iter()
                                    .filter_map(|t| {
                                        let title = t
                                            .get("content")
                                            .or_else(|| t.get("title"))
                                            .or_else(|| t.get("subject"))
                                            .and_then(|v| v.as_str())?
                                            .trim()
                                            .to_string();
                                        if title.is_empty() {
                                            return None;
                                        }
                                        let status = t
                                            .get("status")
                                            .and_then(|v| v.as_str())
                                            .map(crate::model::ChecklistStatus::from_str_loose)
                                            .unwrap_or(crate::model::ChecklistStatus::Pending);
                                        Some(crate::model::ChecklistItem { title, status })
                                    })
                                    .collect();
                                if !items.is_empty() {
                                    state.tasks = items
                                        .iter()
                                        .enumerate()
                                        .map(|(i, it)| ((i + 1).to_string(), it.clone()))
                                        .collect();
                                    let _ = tx.send(AgentEvent::ChecklistUpdated {
                                        session_id: session_id.to_string(),
                                        items,
                                    });
                                }
                            }
                        } else if name == "TaskCreate" {
                            if let Some(input) = block.get("input") {
                                let title = input
                                    .get("subject")
                                    .or_else(|| input.get("title"))
                                    .or_else(|| input.get("content"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                if !title.is_empty() {
                                    let status = input
                                        .get("status")
                                        .and_then(|v| v.as_str())
                                        .map(crate::model::ChecklistStatus::from_str_loose)
                                        .unwrap_or(crate::model::ChecklistStatus::Pending);
                                    let id = input
                                        .get("taskId")
                                        .or_else(|| input.get("id"))
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string())
                                        .unwrap_or_else(|| (state.tasks.len() + 1).to_string());
                                    state.tasks.push((
                                        id,
                                        crate::model::ChecklistItem { title, status },
                                    ));
                                    let items =
                                        state.tasks.iter().map(|(_, it)| it.clone()).collect();
                                    let _ = tx.send(AgentEvent::ChecklistUpdated {
                                        session_id: session_id.to_string(),
                                        items,
                                    });
                                }
                            }
                        } else if name == "TaskUpdate" {
                            if let Some(input) = block.get("input") {
                                let tid = input
                                    .get("taskId")
                                    .or_else(|| input.get("id"))
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                                    .or_else(|| {
                                        input
                                            .get("taskId")
                                            .or_else(|| input.get("id"))
                                            .and_then(|v| v.as_u64())
                                            .map(|n| n.to_string())
                                    });
                                if let Some(tid) = tid {
                                    let deleted = input
                                        .get("status")
                                        .and_then(|v| v.as_str())
                                        .is_some_and(|s| s.eq_ignore_ascii_case("deleted"));
                                    if deleted {
                                        state.tasks.retain(|(id, _)| id != &tid);
                                    } else if let Some((_, item)) =
                                        state.tasks.iter_mut().find(|(id, _)| id == &tid)
                                    {
                                        if let Some(s) = input
                                            .get("subject")
                                            .or_else(|| input.get("title"))
                                            .and_then(|v| v.as_str())
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                        {
                                            item.title = s.to_string();
                                        }
                                        if let Some(st) =
                                            input.get("status").and_then(|v| v.as_str())
                                        {
                                            item.status =
                                                crate::model::ChecklistStatus::from_str_loose(st);
                                        }
                                    }
                                    let items =
                                        state.tasks.iter().map(|(_, it)| it.clone()).collect();
                                    let _ = tx.send(AgentEvent::ChecklistUpdated {
                                        session_id: session_id.to_string(),
                                        items,
                                    });
                                }
                            }
                        }
                        let target = block
                            .get("input")
                            .and_then(|i| {
                                i.get("file_path")
                                    .or_else(|| i.get("path"))
                                    .or_else(|| i.get("command"))
                            })
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let preview = block
                            .get("input")
                            .map(|i| vec![i.to_string()])
                            .unwrap_or_default();
                        state.open_tools += 1;
                        let _ = tx.send(AgentEvent::ToolActivity {
                            session_id: session_id.to_string(),
                            node_id: node_id.to_string(),
                            verb: name.to_string(),
                            target,
                            preview,
                        });
                    }
                }
            }
            // Reset per-message streaming dedup flags for any subsequent tool-use follow-up turns
            state.streamed_text = false;
            state.streamed_thinking = false;
        }
        "content_block_delta" => {
            if let Some(delta_obj) = val.get("delta") {
                if let Some(thinking) = delta_obj.get("thinking").and_then(|t| t.as_str()) {
                    if !thinking.is_empty() {
                        state.streamed_thinking = true;
                        let _ = tx.send(AgentEvent::ThinkingState {
                            session_id: session_id.to_string(),
                            node_id: node_id.to_string(),
                            active: true,
                            delta: Some(thinking.to_string()),
                        });
                    }
                } else if let Some(text) = delta_obj.get("text").and_then(|t| t.as_str()) {
                    state.streamed_text = true;
                    state.text_emitted = true;
                    let _ = tx.send(AgentEvent::TextDelta {
                        session_id: session_id.to_string(),
                        node_id: node_id.to_string(),
                        delta: text.to_string(),
                    });
                }
            }
        }
        "stream_event" => {
            if let Some(ev) = val.get("event") {
                let ev_type = ev.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if ev_type == "message_start" {
                    state.streamed_text = false;
                    state.streamed_thinking = false;
                } else if ev_type == "content_block_start" {
                    if ev
                        .get("content_block")
                        .and_then(|b| b.get("type"))
                        .and_then(|v| v.as_str())
                        == Some("thinking")
                    {
                        let _ = tx.send(AgentEvent::ThinkingState {
                            session_id: session_id.to_string(),
                            node_id: node_id.to_string(),
                            active: true,
                            delta: None,
                        });
                    }
                } else if ev_type == "content_block_delta" {
                    if let Some(delta_obj) = ev.get("delta") {
                        if let Some(thinking) = delta_obj.get("thinking").and_then(|t| t.as_str()) {
                            if !thinking.is_empty() {
                                state.streamed_thinking = true;
                                let _ = tx.send(AgentEvent::ThinkingState {
                                    session_id: session_id.to_string(),
                                    node_id: node_id.to_string(),
                                    active: true,
                                    delta: Some(thinking.to_string()),
                                });
                            }
                        } else if let Some(text) = delta_obj.get("text").and_then(|t| t.as_str()) {
                            if !text.is_empty() {
                                state.streamed_text = true;
                                state.text_emitted = true;
                                let _ = tx.send(AgentEvent::TextDelta {
                                    session_id: session_id.to_string(),
                                    node_id: node_id.to_string(),
                                    delta: text.to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
        "rate_limit_event" => {
            if let Some(quota) = crate::quota::parse_claude_rate_limit_event(val) {
                let _ = tx.send(AgentEvent::QuotaUpdated {
                    provider: crate::model::Provider::Anthropic,
                    quota,
                });
            }
        }
        "result" => {
            state.conversation = val["session_id"].as_str().unwrap_or("").to_string();
            state.duration_ms = val.get("duration_ms").and_then(|v| v.as_u64());
            state.duration_api_ms = val.get("duration_api_ms").and_then(|v| v.as_u64());
            if val.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
                // A run that never reached the model says why in `errors`, with no `result`.
                let message = val
                    .get("result")
                    .and_then(|v| v.as_str())
                    .or_else(|| val.pointer("/errors/0").and_then(|v| v.as_str()))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Claude CLI returned an error result")
                    .to_string();
                state.error_emitted = true;
                let _ = tx.send(AgentEvent::StageError {
                    session_id: session_id.to_string(),
                    node_id: node_id.to_string(),
                    message,
                });
            }
            if let Some(usage) = val.get("usage") {
                let input = usage
                    .get("input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let output = usage
                    .get("output_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let cache = usage
                    .get("cache_read_input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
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
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AgentNode, EffortLevel};

    #[test]
    fn compiles_downstream_visual_chain_to_claude_agents_json() {
        let mut worker = AgentNode::new_subagent();
        worker.role = "Test Worker".into();
        worker.min_workers = 1;
        worker.max_workers = 4;
        worker.effort = EffortLevel::XHigh;
        worker.ultracode = true;

        let json_str = build_agents_json(&[worker]).expect("should build agents json");
        let parsed: Value = serde_json::from_str(&json_str).expect("valid json");
        let entry = parsed.get("test-worker").expect("slugified key");
        assert_eq!(entry.get("model").and_then(|v| v.as_str()), Some("sonnet"));
        let prompt = entry.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
        assert!(prompt.contains("1 (min) and 4 (max)"));
        assert!(prompt.contains("Ultracode mode is ON"));
    }

    // The pinned strings below are the pre-refactor system-prompt text, verbatim.
    #[test]
    fn role_note_worker_task_scope_is_unchanged() {
        for lead_delegates in [false, true] {
            for has_downstream in [false, true] {
                assert_eq!(
                    claude_role_note(AgentRoleKind::Worker, "Builder", "", has_downstream, lead_delegates, false).as_deref(),
                    Some("Task scope: Your assigned role is 'Builder'. Do only what you are explicitly tasked to do; do not expand scope, touch unrelated files, or take over another role's work unless blocked by a failure you state explicitly.")
                );
            }
        }
        assert_eq!(
            claude_role_note(AgentRoleKind::Reviewer, "Reviewer", " fix it ", false, false, false).as_deref(),
            Some("Task scope: Your assigned role is 'Reviewer'. Assigned brief: fix it. Do only what you are explicitly tasked to do; do not expand scope, touch unrelated files, or take over another role's work unless blocked by a failure you state explicitly.")
        );
    }

    #[test]
    fn role_note_lead_with_downstream_boundary_is_unchanged() {
        assert_eq!(
            claude_role_note(AgentRoleKind::Lead, "Orchestrator", "Plan things", true, false, false).as_deref(),
            Some("Role boundary: Your assigned role is 'Orchestrator'. Assigned brief: Plan things. Delegate substantive specialist or multi-file work (implementation edits, broad codebase surveys, full reviews, browser verification) to configured downstream roles via `mu_delegate`. Simple questions or quick single-file checks may be answered directly without forcing a delegation round. Step in on downstream work only if a delegated role failed/errored/returned empty and no other role can cover it (state what failed first).")
        );
    }

    #[test]
    fn role_note_lead_without_downstream_is_unchanged() {
        assert_eq!(
            claude_role_note(AgentRoleKind::Lead, "Chief", "", false, false, false),
            None,
            "no keyword, no brief, no downstream: nothing appended before"
        );
        assert_eq!(
            claude_role_note(AgentRoleKind::Lead, "Lead", "", false, false, false).as_deref(),
            Some("Role scope: Your assigned role is 'Lead'. Handle requests directly within this role.")
        );
        assert_eq!(
            claude_role_note(AgentRoleKind::Lead, "Chief Orchestrator", "Do X", false, false, false).as_deref(),
            Some("Role scope: Your assigned role is 'Chief Orchestrator'. Assigned brief: Do X. Handle requests directly within this role.")
        );
    }

    #[test]
    fn role_note_lead_delegating_uses_new_text() {
        let note = claude_role_note(AgentRoleKind::Lead, "Lead", "Plan", false, true, false).unwrap();
        assert!(note.starts_with("Role boundary: Your assigned role is 'Lead'. Assigned brief: Plan."));
        assert!(note.contains("`mu_delegate`"));
        assert!(note.contains("do not use built-in Agent/Task tools"));
        assert!(note.contains(r#"[{"role": "<downstream role name>", "task": "<self-contained task>"}]"#));
        assert!(!note.contains("Handle requests directly"));
        // Gating widens: a non-keyword, brief-less Lead still gets the note when delegating.
        let bare = claude_role_note(AgentRoleKind::Lead, "Chief", "", false, true, false).unwrap();
        assert!(bare.contains("`mu_delegate`"));
        // Same text whether or not `downstream_nodes` is populated.
        assert_eq!(
            claude_role_note(AgentRoleKind::Lead, "Lead", "", true, true, false),
            claude_role_note(AgentRoleKind::Lead, "Lead", "", false, true, false)
        );
        // lead_delegates never alters non-Lead notes.
        assert_eq!(
            claude_role_note(AgentRoleKind::Worker, "W", "", false, true, false),
            claude_role_note(AgentRoleKind::Worker, "W", "", false, false, false)
        );
    }

    const OLD_TAKEOVER: &str = "Take over a delegated task yourself only if a worker failed or returned unusable output, and say so.";
    const NEW_BLOCKED: &str = "Your file-editing tools (Edit, Write, MultiEdit, NotebookEdit) are disabled in this chain. If a worker failed or returned unusable output, re-delegate with a clearer brief (to the same or another role) or tell the user what failed. Do not edit files through shell redirection or scripts.";

    #[test]
    fn role_note_edits_blocked_swaps_only_the_closing_sentence() {
        let open = claude_role_note(AgentRoleKind::Lead, "Lead", "Plan", true, true, false).unwrap();
        let shut = claude_role_note(AgentRoleKind::Lead, "Lead", "Plan", true, true, true).unwrap();
        assert!(open.ends_with(OLD_TAKEOVER));
        assert!(shut.ends_with(NEW_BLOCKED));
        assert!(!shut.contains("Take over a delegated task"));
        assert_eq!(open.strip_suffix(OLD_TAKEOVER), shut.strip_suffix(NEW_BLOCKED));
        // Every other branch ignores the flag (it can only be true for a delegating Lead anyway).
        for (kind, delegates) in [
            (AgentRoleKind::Lead, false),
            (AgentRoleKind::Worker, true),
            (AgentRoleKind::Reviewer, false),
        ] {
            assert_eq!(
                claude_role_note(kind, "Lead", "x", true, delegates, true),
                claude_role_note(kind, "Lead", "x", true, delegates, false)
            );
        }
    }

    #[test]
    fn snapshot_flag_only_for_persisted_sessions_on_a_cli_that_knows_it() {
        let on = vec!["--system-prompt-snapshot", "off"];
        assert_eq!(claude_snapshot_args(true, true, ""), on);
        assert_eq!(claude_snapshot_args(true, true, "--debug"), on);
        // No session persistence, or a CLI without the option: nothing is sent.
        assert!(claude_snapshot_args(false, true, "").is_empty());
        assert!(claude_snapshot_args(true, false, "").is_empty());
        // The user's own setting in the extra flags wins.
        assert!(claude_snapshot_args(true, true, "--system-prompt-snapshot on").is_empty());

        assert!(help_supports_snapshot(
            "  --system-prompt-snapshot <on|off>     Record the system prompt once per"
        ));
        assert!(!help_supports_snapshot("  --system-prompt <prompt>  System prompt"));
    }

    #[test]
    fn lead_edits_blocked_truth_table() {
        use SandboxMode::{GitWorktree, MainWorkspace, ReadOnly};
        let lead = AgentRoleKind::Lead;
        // Setting off: never blocked.
        for sb in [ReadOnly, GitWorktree, MainWorkspace] {
            assert!(!lead_edits_blocked(false, true, lead, sb));
        }
        // Lead without workers to delegate to.
        assert!(!lead_edits_blocked(true, false, lead, MainWorkspace));
        // Plan/ReadOnly sandbox is already read-only.
        assert!(!lead_edits_blocked(true, true, lead, ReadOnly));
        // Worker / reviewer kinds are never restricted.
        for kind in [AgentRoleKind::Worker, AgentRoleKind::Reviewer] {
            for sb in [ReadOnly, GitWorktree, MainWorkspace] {
                assert!(!lead_edits_blocked(true, true, kind, sb));
            }
        }
        // The one true case (both writable sandboxes).
        assert!(lead_edits_blocked(true, true, lead, MainWorkspace));
        assert!(lead_edits_blocked(true, true, lead, GitWorktree));
    }

    #[test]
    fn tool_guard_args_shape() {
        assert!(claude_tool_guard_args("").is_empty());
        assert_eq!(
            claude_tool_guard_args(LEAD_WRITE_TOOLS),
            vec![OsString::from("--disallowedTools"), OsString::from("Edit,Write,MultiEdit,NotebookEdit")]
        );
        assert_eq!(LEAD_WRITE_TOOLS, "Edit,Write,MultiEdit,NotebookEdit");
    }

    #[test]
    fn unused_tools_are_left_out_unless_wanted() {
        assert_eq!(denied_tools(true, true, false), format!("{LEAD_WRITE_TOOLS},{UNUSED_TOOLS},Workflow"));
        assert_eq!(denied_tools(false, true, true), UNUSED_TOOLS);
        assert_eq!(denied_tools(true, false, false), LEAD_WRITE_TOOLS);
    }

    #[test]
    fn lean_tools_keeps_core_coding_tools_and_omits_writes_when_blocked() {
        assert_eq!(
            lean_tools(false, false, false, false, false),
            "Bash,TaskStop,Read,Edit,Write,Glob,Grep,WebSearch,WebFetch"
        );
        assert_eq!(
            lean_tools(true, false, false, false, false),
            "Bash,TaskStop,Read,Glob,Grep,WebSearch,WebFetch"
        );
        assert_eq!(
            lean_tools(false, true, false, true, false),
            "Bash,TaskStop,Read,Glob,Grep,WebSearch,WebFetch,Agent"
        );
        assert_eq!(
            lean_tools(false, false, true, false, false),
            "Bash,TaskStop,Read,Edit,Write,Glob,Grep,WebSearch,WebFetch,Workflow"
        );
        // With MCP servers, the tool that keeps theirs out of every request.
        assert_eq!(
            lean_tools(false, true, false, false, true),
            "Bash,TaskStop,Read,Glob,Grep,WebSearch,WebFetch,ToolSearch"
        );
    }

    #[test]
    fn a_process_waits_only_with_nothing_left_running() {
        let mut st = ClaudeStreamState { conversation: "c".into(), ..Default::default() };
        assert!(st.can_wait());
        st.track_background(&json!({"subtype": "task_started", "task_id": "a"}));
        st.track_background(&json!({"subtype": "task_started", "task_id": "b"}));
        st.track_background(&json!({"subtype": "task_updated", "task_id": "a", "patch": {"status": "running"}}));
        st.track_background(&json!({"subtype": "task_notification", "task_id": "b"}));
        assert!(!st.can_wait());
        st.track_background(&json!({"subtype": "task_updated", "task_id": "a", "patch": {"status": "completed"}}));
        assert!(st.can_wait());
        st.error_emitted = true;
        assert!(!st.can_wait());
    }

    #[test]
    fn changed_rules_or_options_need_a_new_process() {
        let dir = std::env::temp_dir().join(format!("mu-key-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let cmd = |effort: &str| {
            let mut c = tokio::process::Command::new("claude");
            c.args(["--effort", effort]);
            c
        };
        let first = launch_key(&cmd("high"), "claude", &dir);
        assert_eq!(launch_key(&cmd("high"), "claude", &dir), first);
        assert_ne!(launch_key(&cmd("low"), "claude", &dir), first);
        std::fs::write(dir.join("CLAUDE.md"), "Answer in French.").unwrap();
        assert_ne!(launch_key(&cmd("high"), "claude", &dir), first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompt_args_guard_is_one_arg_followed_by_a_flag() {
        let blocked = claude_prompt_args(LEAD_WRITE_TOOLS, "some note");
        assert_eq!(
            blocked,
            vec![
                OsString::from("--disallowedTools"),
                OsString::from("Edit,Write,MultiEdit,NotebookEdit"),
                OsString::from("--append-system-prompt"),
                OsString::from("some note"),
            ]
        );
        // The token after the (variadic) guard value starts with `--`, so nothing is swallowed.
        let idx = blocked.iter().position(|a| a == "--disallowedTools").unwrap();
        assert!(blocked[idx + 2].to_string_lossy().starts_with("--"));
        // Setting off: byte-identical to the historical `--append-system-prompt <notes>` pair.
        assert_eq!(
            claude_prompt_args("", "some note"),
            vec![OsString::from("--append-system-prompt"), OsString::from("some note")]
        );
        assert!(claude_prompt_args("", "").is_empty());
    }

    #[test]
    fn setting_off_leaves_notes_and_args_unchanged() {
        let blocked = lead_edits_blocked(false, true, AgentRoleKind::Lead, SandboxMode::MainWorkspace);
        assert!(!blocked);
        let note = claude_role_note(AgentRoleKind::Lead, "Lead", "", true, true, blocked).unwrap();
        assert!(note.ends_with(OLD_TAKEOVER));
        assert!(!note.contains("file-editing tools"));
        assert!(denied_tools(blocked, false, false).is_empty());
    }

    #[test]
    fn mcp_notice_is_emitted_at_most_once_per_stage() {
        use crate::config::McpFileCheck::*;
        assert!(mcp_check_notice(Unchanged, false).is_none());
        assert!(mcp_check_notice(Unknown, false).is_none());
        assert!(mcp_check_notice(Restored, false).unwrap().contains("has been restored"));
        assert!(mcp_check_notice(Failed, false).unwrap().contains("could not be restored"));
        assert!(mcp_check_notice(Restored, true).is_none());
        assert!(mcp_check_notice(Failed, true).is_none());

        // Driven the way the spawn loop does it: first check + three retry re-checks.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<AgentEvent>();
        let mut notified = false;
        for check in [Restored, Restored, Unchanged, Restored] {
            notify_mcp_check(check, &mut notified, &tx, "s1");
        }
        assert!(notified);
        let mut n = 0;
        while let Ok(ev) = rx.try_recv() {
            assert!(matches!(ev, AgentEvent::SystemNotice { .. }));
            n += 1;
        }
        assert_eq!(n, 1);
        // A quiet first check leaves room for a later restore to be reported.
        let mut notified = false;
        notify_mcp_check(Unchanged, &mut notified, &tx, "s1");
        assert!(!notified);
        notify_mcp_check(Restored, &mut notified, &tx, "s1");
        assert!(notified && rx.try_recv().is_ok());
    }

    #[test]
    fn mcp_args_matrix() {
        let path = Path::new("C:/cfg/mcp.json");
        let kinds = [AgentRoleKind::Lead, AgentRoleKind::Worker, AgentRoleKind::Reviewer];
        for scope in ClaudeMcpScope::all() {
            for kind in kinds {
                let strict = scope.strict_for(kind);
                let with = claude_mcp_args(scope, kind, Some(path));
                let mut expect = vec![OsString::from("--mcp-config"), OsString::from(path)];
                if strict {
                    expect.push(OsString::from("--strict-mcp-config"));
                }
                assert_eq!(with, expect, "{scope:?} {kind:?} with file");
                let without = claude_mcp_args(scope, kind, None);
                let expect: Vec<OsString> = if strict {
                    vec![OsString::from("--strict-mcp-config")]
                } else {
                    vec![]
                };
                assert_eq!(without, expect, "{scope:?} {kind:?} no file");
            }
        }
        // Inherit is exactly the historical args.
        assert_eq!(
            claude_mcp_args(ClaudeMcpScope::Inherit, AgentRoleKind::Worker, Some(path)),
            vec![OsString::from("--mcp-config"), OsString::from(path)]
        );
        assert!(claude_mcp_args(ClaudeMcpScope::Inherit, AgentRoleKind::Lead, None).is_empty());
    }

    #[test]
    fn result_event_captures_cli_durations_and_text_mark() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut st = ClaudeStreamState::default();
        parse_claude_json_with_state(
            &json!({"type":"system","session_id":"x"}),
            "s1",
            "n1",
            false,
            &mut st,
            &tx,
        );
        assert!(!st.text_emitted);
        parse_claude_json_with_state(
            &json!({"type":"content_block_delta","delta":{"text":"hi"}}),
            "s1",
            "n1",
            false,
            &mut st,
            &tx,
        );
        assert!(st.text_emitted);
        parse_claude_json_with_state(
            &json!({"type":"result","duration_ms":4200,"duration_api_ms":3100,"usage":{"input_tokens":1,"output_tokens":1}}),
            "s1",
            "n1",
            false,
            &mut st,
            &tx,
        );
        assert_eq!(st.duration_ms, Some(4200));
        assert_eq!(st.duration_api_ms, Some(3100));
        let mut st2 = ClaudeStreamState::default();
        parse_claude_json_with_state(&json!({"type":"result"}), "s1", "n1", false, &mut st2, &tx);
        assert_eq!((st2.duration_ms, st2.duration_api_ms), (None, None));
    }

    #[test]
    fn parses_claude_result_token_usage() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        parse_claude_json(
            &json!({"type":"result","usage":{"input_tokens":500,"output_tokens":220,"cache_read_input_tokens":900}}),
            "s1",
            "n1",
            true,
            &tx,
        );
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::TokenUsage { usage, .. }) if usage.total() == 720));
    }

    #[test]
    fn context_size_is_the_latest_request_not_the_sum_of_the_run() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut st = ClaudeStreamState::default();
        let msg = |parent: Value, cached: u64| json!({"type":"assistant","parent_tool_use_id":parent,"message":{"content":[],
            "usage":{"input_tokens":2,"cache_creation_input_tokens":998,"cache_read_input_tokens":cached,"output_tokens":9}}});
        for line in [
            msg(Value::Null, 40_000),
            msg(Value::Null, 40_000), // the same request's next block
            msg(json!("toolu_1"), 300_000), // a subagent
            msg(Value::Null, 60_000),
            json!({"type":"result","usage":{"input_tokens":4,"output_tokens":18,"cache_read_input_tokens":100_000}}),
        ] {
            parse_claude_json_with_state(&line, "s1", "n1", false, &mut st, &tx);
        }
        let mut sizes = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let AgentEvent::ContextSize { tokens, .. } = ev {
                sizes.push(tokens);
            }
        }
        assert_eq!(sizes, [41_000, 61_000]);
    }

    #[test]
    fn is_error_result_suppresses_duplicate_exit_error() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut st = ClaudeStreamState::default();
        assert!(should_report_exit_error(false, false, st.error_emitted));
        parse_claude_json_with_state(
            &json!({"type":"result","is_error":true,"result":"boom"}),
            "s1",
            "n1",
            false,
            &mut st,
            &tx,
        );
        assert!(st.error_emitted);
        assert!(matches!(rx.try_recv(), Ok(AgentEvent::StageError { .. })));
        // Non-zero exit after an error result must not emit a second StageError.
        assert!(!should_report_exit_error(false, false, st.error_emitted));
        // Without a stream error a non-zero exit is still reported; success / cancel never are.
        assert!(should_report_exit_error(false, false, false));
        assert!(!should_report_exit_error(true, false, false));
        assert!(!should_report_exit_error(false, true, false));
    }

    #[test]
    fn a_claude_conversation_that_was_never_saved_is_not_resumed() {
        let home = std::env::temp_dir().join(format!("mu-claude-stale-{}", uuid::Uuid::new_v4()));
        let wd = Path::new("C:/work/app");
        let mut mem = SessionMemory::default();
        let stale = |mem: &SessionMemory| claude_resume_is_stale_in(&home, mem, wd);
        assert!(!stale(&mem), "nothing to resume");
        mem.claude_session_id = Some("abc".into());
        assert!(!stale(&mem), "no Claude folder to look in: let Claude decide");
        let dir = home.join(".claude/projects/C--work-app");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(stale(&mem));
        std::fs::write(dir.join("abc.jsonl"), "{}").unwrap();
        assert!(!stale(&mem));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn parses_claude_result_is_error_as_stage_error() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        parse_claude_json(
            &json!({"type":"result","is_error":true,"errors":["No conversation found with session ID: x"]}),
            "s1",
            "n1",
            true,
            &tx,
        );
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::StageError { message, .. })
                if message == "No conversation found with session ID: x"
        ));
        parse_claude_json(
            &json!({"type":"result","is_error":true,"result":"API rate limit exceeded"}),
            "s1",
            "n1",
            true,
            &tx,
        );
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::StageError { session_id, node_id, message })
                if session_id == "s1" && node_id == "n1" && message == "API rate limit exceeded"
        ));

        parse_claude_json(
            &json!({"type":"result","is_error":true,"result":"   "}),
            "s1",
            "n1",
            false,
            &tx,
        );
        assert!(matches!(
            rx.try_recv(),
            Ok(AgentEvent::StageError { message, .. })
                if message == "Claude CLI returned an error result"
        ));
    }

    #[test]
    fn dispatches_haiku_older_and_custom_model_ids_verbatim() {
        let mut haiku = AgentNode::new_subagent();
        haiku.role = "Haiku Scout".into();
        haiku.model = crate::model::ModelSpec::haiku_4_5();

        let mut custom = AgentNode::new_subagent();
        custom.role = "Custom Worker".into();
        custom.model = crate::model::ModelSpec::custom(
            "claude-3-7-sonnet-20250219".into(),
            crate::model::Provider::Anthropic,
        );

        let json_str = build_agents_json(&[haiku, custom]).expect("agents json");
        let parsed: Value = serde_json::from_str(&json_str).expect("valid json");
        assert_eq!(
            parsed["haiku-scout"]["model"].as_str(),
            Some("claude-haiku-4-5")
        );
        assert_eq!(
            parsed["custom-worker"]["model"].as_str(),
            Some("claude-3-7-sonnet-20250219")
        );
    }
}
