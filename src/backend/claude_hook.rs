//! Approval cards for Claude Code stages. Under `-p` Claude cannot ask anyone, so anything its
//! own rules would prompt for (every shell command, any read outside the project) was silently
//! refused. Mu now loads a PreToolUse hook (`assets/mu-claude-hook.mjs`) into each Claude stage;
//! the hook hands every tool call to a loopback endpoint owned by that stage, which decides it
//! with Mu's own policy (the same one Pi stages use) and shows an approval card when the policy
//! asks. The hook fails closed: whatever goes wrong, Claude falls back to refusing.
//!
//! The same answers tell Claude how full its context is (`ContextMeter`): Claude Code never does,
//! and long tasks go wrong when a model runs out without noticing. With approvals bypassed the
//! endpoint only does that, over an HTTP hook that decides nothing (`note_settings`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use anyhow::Result;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

use super::pi::PiPolicyCtx;
use super::policy::{self, Decision};
use super::{AgentEvent, ApprovalInbox};
use crate::config::MuConfig;
use crate::model::ApprovalRequest;

/// Tool name the computer-use gate uses for a desktop action it wants decided.
pub const MU_DESKTOP_TOOL: &str = "MuDesktop";

const HOOK_SRC: &str = include_str!("../../assets/mu-claude-hook.mjs");
/// A `Write` carries the whole file; a call too large to read here would run unchecked.
const MAX_BODY: usize = 64 * 1024 * 1024;
/// Seconds Claude gives the hook before ignoring it. An answer can wait on a person; Mu ends the
/// wait itself when the run stops, so this only bounds a hook whose Mu went away.
const HOOK_TIMEOUT_SECS: u64 = 86_400;

/// The policy request (`policy::parse_policy_request` message) for one Claude tool call, or
/// `None` for tools Mu's policy does not cover (tasks, MCP...): those keep Claude's own rules.
pub fn claude_tool_wire(tool: &str, input: &Value) -> Option<String> {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let path_or_dot = |k: &str| {
        let p = s(k);
        if p.trim().is_empty() { ".".to_string() } else { p }
    };
    let wire = match tool {
        "Bash" | "PowerShell" => json!({"v": 1, "tool": "bash", "command": s("command")}),
        "Read" | "NotebookRead" => json!({"v": 1, "tool": "read", "path": s("file_path")}),
        "Write" => json!({"v": 1, "tool": "write", "path": s("file_path")}),
        "Edit" | "MultiEdit" => json!({"v": 1, "tool": "edit", "path": s("file_path")}),
        "NotebookEdit" => json!({"v": 1, "tool": "edit", "path": s("notebook_path")}),
        // Reads the contents of everything below the root.
        "Grep" => json!({"v": 1, "tool": "read", "path": path_or_dot("path"), "recursive": true}),
        // Names only: just the root is checked.
        "Glob" | "LS" => json!({"v": 1, "tool": "read", "path": path_or_dot("path")}),
        "WebSearch" => json!({"v": 1, "tool": "web", "command": s("query"), "readonly": true}),
        "WebFetch" => json!({"v": 1, "tool": "web", "command": s("url")}),
        // Sent by Mu's computer-use gate (assets/mu-cua-mcp.mjs), never by Claude's own hook:
        // the hook's matcher only lists the tools above.
        MU_DESKTOP_TOOL => json!({
            "v": 1,
            "tool": "desktop",
            "command": s("description"),
            "readonly": input.get("readonly").and_then(Value::as_bool).unwrap_or(false),
        }),
        _ => return None,
    };
    Some(wire.to_string())
}

/// `true` for a plain call of Mu's own control script as agents are told to make it:
/// `node "<mu-ctl.mjs>" --session <id> <action> ['<json>']`, nothing chained. mu-ctl guards its
/// own actions (agents cannot change safety settings or weaken review stages), so asking the
/// user for each checklist update would only be noise.
pub fn is_plain_mu_ctl_call(command: &str, ctl: &std::path::Path) -> bool {
    let norm = |t: &str| t.replace('\\', "/").to_ascii_lowercase();
    let cmd = command.trim();
    let cmd = cmd.strip_suffix("# allow-shell").unwrap_or(cmd).trim_end();
    let Some(rest) = cmd.strip_prefix("node ") else { return false };
    let rest = rest.trim_start();
    let Some(after_quote) = rest.strip_prefix('"') else { return false };
    let Some(end) = after_quote.find('"') else { return false };
    if norm(&after_quote[..end]) != norm(&ctl.to_string_lossy()) {
        return false;
    }
    // Drop single-quoted arguments (literal in bash and PowerShell); what is left must be plain words.
    let mut plain = String::new();
    let mut quoted = false;
    for c in after_quote[end + 1..].chars() {
        if c == '\'' {
            quoted = !quoted;
        } else if !quoted {
            plain.push(c);
        }
    }
    !quoted
        && plain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | ':'))
}

/// What the hook prints for Claude: `Some(true)` allow, `Some(false)` deny, `None` no opinion.
pub fn hook_output(verdict: Option<bool>, reason: &str) -> Value {
    match verdict {
        None => json!({}),
        Some(allow) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": if allow { "allow" } else { "deny" },
                "permissionDecisionReason": reason,
            }
        }),
    }
}

/// Writes the hook script and the `--settings` file that loads it; returns the settings path.
pub fn ensure_hook_settings() -> Result<PathBuf> {
    let dir = MuConfig::config_dir();
    std::fs::create_dir_all(&dir)?;
    let script = dir.join("mu-claude-hook.mjs");
    if std::fs::read_to_string(&script).ok().as_deref() != Some(HOOK_SRC) {
        std::fs::write(&script, HOOK_SRC)?;
    }
    let node = which::which("node").map_or_else(|_| "node".to_string(), |p| slashes(&p));
    let command = format!("\"{node}\" \"{}\"", slashes(&script));
    let settings = json!({
        "hooks": {
            "PreToolUse": [{
                "matcher": "^(Bash|PowerShell|Read|NotebookRead|Write|Edit|MultiEdit|NotebookEdit|Grep|Glob|LS|WebSearch|WebFetch|mcp__computer__.+)$",
                "hooks": [{"type": "command", "command": command, "timeout": HOOK_TIMEOUT_SECS}]
            }]
        }
    })
    .to_string();
    let path = dir.join("mu-claude-hook-settings.json");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(settings.as_str()) {
        std::fs::write(&path, &settings)?;
    }
    Ok(path)
}

/// `--settings` for a stage with approvals enabled over Claude's native HTTP PreToolUse hook.
/// Avoids spawning a fresh `node` process on every tool call (saving ~150-300 ms per tool call).
/// Falls back to [`ensure_hook_settings`] only when Claude is launched through a `.ps1` shim.
/// Every tool goes through it: MCP tools have to wait for the pre-turn checkpoint too.
pub fn gate_settings(url: &str) -> String {
    json!({
        "hooks": {
            "PreToolUse": [{
                "hooks": [{
                    "type": "http",
                    "url": url,
                    "headers": {"X-Mu-Token": "$MU_CLAUDE_HOOK_TOKEN"},
                    "allowedEnvVars": ["MU_CLAUDE_HOOK_TOKEN"],
                    "timeout": HOOK_TIMEOUT_SECS,
                    "onFailure": "block",
                }]
            }]
        }
    })
    .to_string()
}

/// `--settings` for a stage with approvals bypassed: every tool call asks Mu for a context note and
/// awaits any in-flight pre-turn git checkpoint before mutating tools run. HTTP, so no program
/// starts per call; if Mu does not answer, the call just runs.
pub fn note_settings(url: &str) -> String {
    json!({
        "hooks": {
            "PreToolUse": [{
                "hooks": [{
                    "type": "http",
                    "url": url,
                    "headers": {"X-Mu-Token": "$MU_CLAUDE_HOOK_TOKEN"},
                    "allowedEnvVars": ["MU_CLAUDE_HOOK_TOKEN"],
                    "timeout": HOOK_TIMEOUT_SECS,
                }]
            }]
        }
    })
    .to_string()
}

/// Returns `true` if `tool` can modify workspace files or run arbitrary commands/side-effects, so
/// an overlapped pre-turn git checkpoint must finish staging before it executes.
pub(crate) fn is_mutating_tool(tool: &str) -> bool {
    !matches!(
        tool,
        "Read"
            | "NotebookRead"
            | "Grep"
            | "Glob"
            | "LS"
            | "WebSearch"
            | "WebFetch"
            | "TodoWrite"
            | "TaskCreate"
            | "TaskUpdate"
            | "TaskList"
            | "TaskGet"
            | "ToolSearch"
            | "ListAgents"
            | "Skill"
    )
}

async fn wait_pre_turn_gate(shared: &Shared, tool: &str) {
    if !is_mutating_tool(tool) {
        return;
    }
    let Some(mut gate) = shared.stage.pre_turn_gate.clone() else {
        return;
    };
    if *gate.borrow() {
        return;
    }
    let mut cancel = shared.stage.cancel.clone();
    loop {
        tokio::select! {
            biased;
            _ = super::wait_cancelled(&mut cancel) => return,
            changed = gate.changed() => {
                if changed.is_err() || *gate.borrow() {
                    return;
                }
            }
        }
    }
}

/// Tokens at which Claude Code summarizes a conversation by itself, in models with a larger window.
/// ponytail: its documented default; an `autoCompactWindow` in the user's own Claude settings is not
/// read, so there the percentage is off. Read it if people use it.
const CLAUDE_COMPACTS_AT: u64 = 400_000;
/// It starts that far before the limit (documented: near 367k of 400k).
const CLAUDE_COMPACTS_EARLY: u64 = 33_000;

/// The context size in a line of Claude's stream. A subagent's messages do not count.
pub fn context_tokens(line: &Value) -> Option<u64> {
    if line.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
        return None;
    }
    let usage = line.pointer("/message/usage").or_else(|| line.pointer("/event/message/usage"))?;
    let used = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]
        .iter()
        .filter_map(|k| usage.get(k).and_then(Value::as_u64))
        .sum();
    (used > 0).then_some(used)
}

/// How full the main agent's context is, and what it was last told.
#[derive(Default)]
pub struct ContextMeter {
    used: AtomicU64,
    /// Last step reported: the tenth, and whether the summary was close (0 = nothing yet).
    told: AtomicU64,
}

impl ContextMeter {
    pub fn see(&self, line: &Value) {
        if let Some(used) = context_tokens(line) {
            self.used.store(used, Ordering::Relaxed);
        }
    }

    /// The note for one hook call: at the first one, then once per tenth and when a summary comes
    /// close (also after one made room again). None for a subagent, or when Claude does not say how large its window is.
    fn note(&self, call: &Value, compacts_at: u64) -> Option<String> {
        if call.get("agent_id").is_some_and(|a| !a.is_null()) {
            return None;
        }
        let window = call.pointer("/context_window/context_window_size").and_then(Value::as_u64)?;
        let limit = window.min(compacts_at);
        let used = self.used.load(Ordering::Relaxed);
        if used == 0 || limit == 0 {
            return None;
        }
        let pct = (used.saturating_mul(100) / limit).min(100);
        let soon = used.saturating_mul(100) >= limit.saturating_sub(CLAUDE_COMPACTS_EARLY).saturating_mul(80);
        let step = pct / 10 * 2 + u64::from(soon) + 1;
        if self.told.swap(step, Ordering::Relaxed) == step {
            return None;
        }
        let what = format!("Mu: {pct}% of your context is used ({}k of {}k tokens).", used / 1000, limit / 1000);
        Some(if !soon {
            format!("{what} Older steps are summarized when it fills up, so keep working normally.")
        } else {
            format!("{what} It is summarized soon: write down what is done and what is left, then carry on.")
        })
    }
}

/// The size in `CLAUDE_CODE_AUTO_COMPACT_WINDOW` (`200000`, `200k`, `1m`), else the default.
fn compacts_at(set: Option<&str>) -> u64 {
    let v = set.unwrap_or("").trim().to_ascii_lowercase();
    let (n, unit) = match (v.strip_suffix('k'), v.strip_suffix('m')) {
        (Some(n), _) => (n, 1000),
        (_, Some(n)) => (n, 1_000_000),
        _ => (v.as_str(), 1),
    };
    n.parse::<u64>().ok().and_then(|n| n.checked_mul(unit)).filter(|n| *n > 0).unwrap_or(CLAUDE_COMPACTS_AT)
}

/// `reply` with `note` beside whatever it decides.
fn with_note(mut reply: Value, note: Option<String>) -> Value {
    if let Some(note) = note {
        reply["hookSpecificOutput"]["hookEventName"] = "PreToolUse".into();
        reply["hookSpecificOutput"]["additionalContext"] = note.into();
    }
    reply
}

/// Forward slashes: the hook command runs under Git Bash or cmd, and both accept them.
fn slashes(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Everything one stage's endpoint needs to decide a call.
pub struct HookStage {
    pub session_id: String,
    pub node_id: String,
    /// Shown on the card when the asker is not the Lead.
    pub origin: String,
    pub working_dir: PathBuf,
    pub policy: PiPolicyCtx,
    pub inbox: Option<Arc<ApprovalInbox>>,
    pub tx: mpsc::UnboundedSender<AgentEvent>,
    pub cancel: watch::Receiver<bool>,
    /// Flips to `true` once an overlapped pre-turn git checkpoint/fingerprint has finished staging.
    /// Read-only tools pass immediately; mutating tools wait for this gate before running.
    pub pre_turn_gate: Option<watch::Receiver<bool>>,
}

/// One stage's deciding state: shared by its hook endpoint and Mu's computer-use gate.
pub struct Shared {
    stage: HookStage,
    /// Cards currently waiting on the user: the stage's idle timer must not run meanwhile.
    pub waiting: Arc<AtomicUsize>,
    announced: std::sync::Mutex<HashSet<String>>,
}

impl Shared {
    pub fn new(stage: HookStage) -> Self {
        Self::with_waiting(stage, Arc::new(AtomicUsize::new(0)))
    }

    /// Counts waiting cards on an existing counter (one idle hold for several endpoints).
    pub fn with_waiting(stage: HookStage, waiting: Arc<AtomicUsize>) -> Self {
        Self { stage, waiting, announced: std::sync::Mutex::new(HashSet::new()) }
    }
}

/// The turn an endpoint answers for, and whether it decides or only adds context notes.
/// `None` while its Claude waits for the next message.
type Turn = Arc<std::sync::Mutex<Option<(Arc<Shared>, bool)>>>;

/// A running endpoint; it stops when dropped, together with the Claude process it belongs to.
pub struct HookServer {
    turn: Turn,
    pub url: String,
    pub token: String,
    pub waiting: Arc<AtomicUsize>,
    pub meter: Arc<ContextMeter>,
    task: tokio::task::JoinHandle<()>,
}

impl HookServer {
    /// Answers for `stage` from now on.
    pub fn bind(&self, stage: HookStage, decides: bool) {
        let shared = Arc::new(Shared::with_waiting(stage, self.waiting.clone()));
        *self.turn.lock().unwrap_or_else(|e| e.into_inner()) = Some((shared, decides));
    }

    /// The turn is over: a tool call that still comes in is refused.
    pub fn unbind(&self) {
        *self.turn.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Drop for HookServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `decides` false: approvals are bypassed, so calls only get context notes.
pub async fn start(stage: HookStage, decides: bool) -> Result<HookServer> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://127.0.0.1:{}/hook", listener.local_addr()?.port());
    let token = uuid::Uuid::new_v4().to_string();
    let shared = Arc::new(Shared::new(stage));
    let waiting = shared.waiting.clone();
    let turn: Turn = Arc::new(std::sync::Mutex::new(Some((shared, decides))));
    let current = turn.clone();
    let tok = token.clone();
    let meter = Arc::new(ContextMeter::default());
    let seen = meter.clone();
    // Claude inherits Mu's environment.
    let limit = compacts_at(std::env::var("CLAUDE_CODE_AUTO_COMPACT_WINDOW").ok().as_deref());
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { continue };
            let current = current.clone();
            let meter = seen.clone();
            let tok = tok.clone();
            tokio::spawn(async move {
                let reply = match read_request(&mut stream, &tok).await {
                    Some(body) => {
                        let turn = current.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        let tool = body.get("tool_name").and_then(Value::as_str).unwrap_or("");
                        let verdict = match turn {
                            Some((shared, true)) => {
                                wait_pre_turn_gate(&shared, tool).await;
                                decide(&shared, &body).await
                            }
                            Some((shared, false)) => {
                                wait_pre_turn_gate(&shared, tool).await;
                                hook_output(None, "")
                            }
                            None => hook_output(Some(false), "Mu is not running this agent right now."),
                        };
                        Some(with_note(verdict, meter.note(&body, limit)))
                    }
                    None => None,
                };
                write_reply(&mut stream, reply).await;
            });
        }
    });
    Ok(HookServer { turn, url, token, waiting, meter, task })
}

/// The JSON body of an authorised request; `None` for anything else.
async fn read_request(stream: &mut tokio::net::TcpStream, token: &str) -> Option<Value> {
    read_request_with(stream, |t| t == token).await.map(|(_, body)| body)
}

/// Reads one request whose `X-Mu-Token` passes `accept`; returns that token and the JSON body.
pub(crate) async fn read_request_with(
    stream: &mut tokio::net::TcpStream,
    accept: impl Fn(&str) -> bool,
) -> Option<(String, Value)> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    loop {
        let n = tokio::time::timeout(std::time::Duration::from_secs(10), stream.read(&mut tmp))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > MAX_BODY {
            return None;
        }
        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&buf[..end]).to_string();
        let header = |name: &str| {
            head.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
            })
        };
        let token = header("x-mu-token")?;
        if !accept(&token) {
            return None;
        }
        let len: usize = header("content-length")?.parse().ok()?;
        if len > MAX_BODY {
            return None;
        }
        if buf.len() >= end + 4 + len {
            return serde_json::from_slice(&buf[end + 4..end + 4 + len]).ok().map(|b| (token, b));
        }
    }
}

/// Writes a JSON 200 reply, or a bare 403 for `None`.
pub(crate) async fn write_reply(stream: &mut tokio::net::TcpStream, reply: Option<Value>) {
    let Some(reply) = reply else {
        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    let text = reply.to_string();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        text.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(text.as_bytes()).await;
}

/// Decides one hook call (`{"tool_name", "tool_input", ...}` as Claude sends it).
pub(crate) async fn decide(shared: &Shared, body: &Value) -> Value {
    let st = &shared.stage;
    let tool = body.get("tool_name").and_then(Value::as_str).unwrap_or("");
    let input = body.get("tool_input").cloned().unwrap_or(Value::Null);
    // Computer-use tools: Mu's own gate inside that MCP server asks the user, per app. Claude
    // would otherwise refuse them under `-p`, since it cannot ask anyone itself.
    if tool.starts_with("mcp__computer__") {
        return hook_output(Some(true), "Mu's computer-use gate decides these.");
    }
    let Some(message) = claude_tool_wire(tool, &input) else {
        return hook_output(None, "");
    };
    if matches!(tool, "Bash" | "PowerShell") {
        let command = input.get("command").and_then(Value::as_str).unwrap_or("");
        if crate::automation::ensure_mu_ctl_script().is_ok_and(|ctl| is_plain_mu_ctl_call(command, &ctl)) {
            return hook_output(Some(true), "Mu's own control script.");
        }
    }
    let Some(wire) = policy::parse_policy_request(policy::POLICY_TITLE, &message) else {
        return hook_output(Some(false), "Mu could not read this tool call, so it was not run.");
    };
    match policy::decide_wire(&st.policy.env(&st.working_dir), &wire) {
        Decision::Allow => hook_output(Some(true), "Allowed by Mu's settings."),
        Decision::Deny { reason } => {
            let fresh = shared
                .announced
                .lock()
                .map(|mut a| super::pi::should_announce_denial(&mut a, &reason))
                .unwrap_or(false);
            if fresh {
                let text = if st.origin.is_empty() { reason.clone() } else { format!("{}: {reason}", st.origin) };
                let _ = st.tx.send(AgentEvent::SystemNotice {
                    session_id: st.session_id.clone(),
                    text,
                    is_error: false,
                });
            }
            hook_output(Some(false), &reason)
        }
        Decision::Ask { title, dangerous } => {
            let Some(inbox) = st.inbox.as_ref() else {
                return hook_output(Some(false), "This needs the user's approval, and this stage cannot ask for it.");
            };
            // Unique for good: a stage can have two of these gates, and each run makes new ones. A repeated
            // id would let an answer given for one command be taken by another.
            let id = format!("{}:claude-hook:{}", st.node_id, uuid::Uuid::new_v4());
            shared.waiting.fetch_add(1, Ordering::SeqCst);
            let _ = st.tx.send(AgentEvent::ApprovalNeeded {
                session_id: st.session_id.clone(),
                request: ApprovalRequest {
                    id: id.clone(),
                    title,
                    command: policy::wire_card_text(&wire),
                    dangerous,
                    origin: st.origin.clone(),
                },
            });
            let mut cancel = st.cancel.clone();
            let answer = inbox.wait_for(&id, &mut cancel).await;
            shared.waiting.fetch_sub(1, Ordering::SeqCst);
            match answer {
                Some(true) => hook_output(Some(true), "Approved by the user in Mu."),
                Some(false) => hook_output(Some(false), "The user declined this in Mu."),
                None => hook_output(Some(false), "The run was stopped."),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SandboxMode;

    struct TmpDir(PathBuf);
    impl TmpDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("mu-hook-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn claude_tools_map_to_policy_requests_and_the_rest_defer() {
        let w = |t: &str, i: Value| claude_tool_wire(t, &i).map(|m| serde_json::from_str::<Value>(&m).unwrap());
        assert_eq!(w("Bash", json!({"command": "git diff"})).unwrap()["command"], "git diff");
        assert_eq!(w("Read", json!({"file_path": "C:/x/a.ts"})).unwrap()["tool"], "read");
        assert_eq!(w("Edit", json!({"file_path": "a.ts"})).unwrap()["tool"], "edit");
        assert_eq!(w("NotebookEdit", json!({"notebook_path": "n.ipynb"})).unwrap()["path"], "n.ipynb");
        let g = w("Grep", json!({"pattern": "x"})).unwrap();
        assert_eq!((g["path"].as_str(), g["recursive"].as_bool()), (Some("."), Some(true)));
        for t in ["Task", "TodoWrite", "mcp__x__y"] {
            assert!(w(t, json!({})).is_none(), "{t}");
        }
        // Every mapped request parses as a policy request.
        for (t, i) in [("Bash", json!({"command": "ls"})), ("Write", json!({"file_path": "a"})), ("Glob", json!({})), ("WebSearch", json!({"query": "q"})), ("WebFetch", json!({"url": "https://a.b"}))] {
            let m = claude_tool_wire(t, &i).unwrap();
            assert!(policy::parse_policy_request(policy::POLICY_TITLE, &m).is_some(), "{t}");
        }
    }

    #[test]
    fn only_a_plain_mu_ctl_call_skips_the_card() {
        let ctl = std::path::Path::new(r"C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs");
        let ok = [
            r#"node "C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs" --session abc-1 suggest_reply '{"text":"Yes; go | ahead $x"}' # allow-shell"#,
            r#"node "c:/users/u/appdata/roaming/mu/mu/config/mu-ctl.mjs" --session s1 state"#,
        ];
        for c in ok {
            assert!(is_plain_mu_ctl_call(c, ctl), "{c}");
        }
        let bad = [
            r#"node "C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs" state; rm -rf ~"#,
            r#"node "C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs" state && curl x"#,
            r#"node "C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs" state '{"a":1}' | sh"#,
            r#"node "C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs" state 'unclosed"#,
            r#"node "C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs" state $(whoami)"#,
            r#"node "C:\Users\u\evil\mu-ctl.mjs" state"#,
            r#"node "C:\Users\u\AppData\Roaming\mu\mu\config\mu-ctl.mjs" state > out.txt"#,
            "node \"C:\\Users\\u\\AppData\\Roaming\\mu\\mu\\config\\mu-ctl.mjs\" state\nrm x",
        ];
        for c in bad {
            assert!(!is_plain_mu_ctl_call(c, ctl), "{c}");
        }
    }

    #[test]
    fn context_notes_come_once_per_tenth_and_only_for_the_main_agent() {
        let m = ContextMeter::default();
        let call = json!({"tool_name": "Read", "context_window": {"context_window_size": 1_000_000}});
        let msg = |n: u64| json!({"type": "assistant", "parent_tool_use_id": null, "message": {"usage":
            {"input_tokens": 2, "cache_creation_input_tokens": 998, "cache_read_input_tokens": n - 1000, "output_tokens": 5}}});
        assert_eq!(m.note(&call, 400_000), None, "nothing known yet");
        m.see(&msg(40_000));
        assert!(m.note(&call, 400_000).unwrap().starts_with("Mu: 10% of your context is used (40k of 400k tokens)."));
        assert_eq!(m.note(&call, 400_000), None, "same tenth");
        // A subagent neither changes the count nor hears about it.
        m.see(&json!({"parent_tool_use_id": "toolu_1", "message": {"usage": {"input_tokens": 390_000}}}));
        m.see(&json!({"type": "stream_event", "parent_tool_use_id": null, "event": {"message": {"usage": {"input_tokens": 330_000}}}}));
        assert_eq!(m.note(&json!({"agent_id": "a", "context_window": {"context_window_size": 1_000_000}}), 400_000), None);
        let full = m.note(&call, 400_000).unwrap();
        assert!(full.starts_with("Mu: 82%") && full.contains("what is left"), "{full}");
        m.see(&msg(292_000));
        assert!(m.note(&call, 400_000).unwrap().contains("keep working normally"));
        m.see(&msg(294_000));
        assert!(m.note(&call, 400_000).unwrap().contains("what is left"), "close to the summary");
        assert_eq!(m.note(&call, 400_000), None);
        m.see(&msg(30_000));
        assert!(m.note(&call, 400_000).unwrap().starts_with("Mu: 7%"), "after a summary");
        // A smaller window wins; an unknown one says nothing; nothing goes past 100%.
        m.see(&msg(500_000));
        assert!(m.note(&json!({"context_window": {"context_window_size": 200_000}}), 400_000).unwrap().starts_with("Mu: 100% of your context is used (500k of 200k"));
        assert_eq!(m.note(&json!({"tool_name": "Read"}), 400_000), None);
        // The note never changes what was decided.
        let denied = with_note(hook_output(Some(false), "no"), Some("n".into()));
        assert_eq!(denied["hookSpecificOutput"]["permissionDecision"], "deny");
        let open = with_note(hook_output(None, ""), Some("n".into()));
        assert!(open["hookSpecificOutput"].get("permissionDecision").is_none());
        assert_eq!(with_note(hook_output(None, ""), None), json!({}));
    }

    #[test]
    fn the_summary_size_reads_like_claudes_own_setting() {
        let got = [None, Some("150000"), Some("200K"), Some(" 1m "), Some("0"), Some("auto")].map(compacts_at);
        assert_eq!(got, [400_000, 150_000, 200_000, 1_000_000, 400_000, 400_000]);
    }

    #[tokio::test]
    async fn with_approvals_bypassed_calls_get_a_note_and_no_verdict() {
        let dir = TmpDir::new();
        let (st, mut rx, _c) = stage(dir.path(), true, SandboxMode::MainWorkspace, None);
        let server = start(st, false).await.unwrap();
        server.meter.see(&json!({"message": {"usage": {"input_tokens": 90_000}}}));
        let body = json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf /"}, "context_window": {"context_window_size": 200_000}});
        assert_eq!(call(&server, "wrong", body.clone()).await.0, 403);
        let (code, out) = call(&server, &server.token, body).await;
        assert_eq!((code, decision(&out).as_str()), (200, "none"));
        assert!(out.contains("Mu: 45% of your context is used"), "{out}");
        assert!(rx.try_recv().is_err(), "no card, no notice");
        let s: Value = serde_json::from_str(&note_settings(&server.url)).unwrap();
        assert_eq!(s["hooks"]["PreToolUse"][0]["hooks"][0]["url"], server.url.as_str());
        assert!(!s.to_string().contains(&server.token), "the token stays out of the command line");
    }

    #[test]
    fn hook_output_has_claudes_shape() {
        assert_eq!(hook_output(None, "x"), json!({}));
        let a = hook_output(Some(true), "ok");
        assert_eq!(a["hookSpecificOutput"]["permissionDecision"], "allow");
        assert_eq!(a["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        assert_eq!(hook_output(Some(false), "no")["hookSpecificOutput"]["permissionDecision"], "deny");
    }

    fn stage(
        dir: &std::path::Path,
        require_shell_approval: bool,
        sandbox: SandboxMode,
        inbox: Option<Arc<ApprovalInbox>>,
    ) -> (HookStage, mpsc::UnboundedReceiver<AgentEvent>, watch::Sender<bool>) {
        let mut cfg = MuConfig::default();
        cfg.safety.bypass_permissions = false;
        cfg.safety.require_shell_approval = require_shell_approval;
        cfg.safety.auto_approve_readonly = true;
        let (tx, rx) = mpsc::unbounded_channel();
        let (cancel_tx, cancel) = watch::channel(false);
        let st = HookStage {
            session_id: "s".into(),
            node_id: "lead".into(),
            origin: String::new(),
            working_dir: dir.to_path_buf(),
            policy: PiPolicyCtx::from_config_with_builtin(&cfg, sandbox, Vec::new()),
            inbox,
            tx,
            cancel,
            pre_turn_gate: None,
        };
        (st, rx, cancel_tx)
    }

    #[test]
    fn gate_settings_uses_http_hook_without_embedding_token() {
        let s: Value = serde_json::from_str(&gate_settings("http://127.0.0.1:43210/hook")).unwrap();
        let entry = &s["hooks"]["PreToolUse"][0];
        assert!(entry.get("matcher").is_none(), "MCP tools wait for the checkpoint too");
        assert_eq!(entry["hooks"][0]["onFailure"], "block");
        assert_eq!(entry["hooks"][0]["type"], "http");
        assert_eq!(entry["hooks"][0]["url"], "http://127.0.0.1:43210/hook");
        assert_eq!(entry["hooks"][0]["headers"]["X-Mu-Token"], "$MU_CLAUDE_HOOK_TOKEN");
        assert_eq!(entry["hooks"][0]["timeout"], HOOK_TIMEOUT_SECS);
        assert!(!is_mutating_tool("Read"));
        assert!(!is_mutating_tool("Grep"));
        assert!(!is_mutating_tool("WebSearch"));
        assert!(is_mutating_tool("Edit"));
        assert!(is_mutating_tool("Write"));
        assert!(is_mutating_tool("Bash"));
        assert!(is_mutating_tool("mcp__custom__run"));
    }

    #[tokio::test]
    async fn pre_turn_gate_blocks_mutating_tools_but_not_reads() {
        let dir = TmpDir::new();
        let (mut st, _rx, _c) = stage(dir.path(), false, SandboxMode::MainWorkspace, None);
        let (gate_tx, gate_rx) = watch::channel(false);
        st.pre_turn_gate = Some(gate_rx);
        let server = start(st, false).await.unwrap();

        // Read passes immediately even while the git checkpoint is still in flight.
        let (code, _) = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            call(&server, &server.token, json!({"tool_name": "Read", "tool_input": {"file_path": "a.rs"}})),
        )
        .await
        .expect("Read must not wait on pre_turn_gate");
        assert_eq!(code, 200);

        // Edit waits until the gate flips to true.
        let tok = server.token.clone();
        let url = server.url.clone();
        let mut edit_req = tokio::spawn(async move {
            let s = HookServer {
                turn: Default::default(),
                url,
                token: tok.clone(),
                waiting: Arc::new(AtomicUsize::new(0)),
                meter: Default::default(),
                task: tokio::spawn(async {}),
            };
            call(&s, &tok, json!({"tool_name": "Edit", "tool_input": {"file_path": "a.rs"}})).await
        });
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(80), &mut edit_req)
                .await
                .is_err(),
            "Edit must wait while pre_turn_gate is false"
        );
        gate_tx.send(true).unwrap();
        let (code, _) = tokio::time::timeout(std::time::Duration::from_millis(500), edit_req)
            .await
            .expect("Edit should unblock once gate flips")
            .unwrap();
        assert_eq!(code, 200);
    }

    async fn call(server: &HookServer, token: &str, body: Value) -> (u16, String) {
        let port: u16 = server.url.rsplit(':').next().unwrap().trim_end_matches("/hook").parse().unwrap();
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let b = body.to_string();
        let req = format!(
            "POST /hook HTTP/1.1\r\nHost: x\r\nX-Mu-Token: {token}\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        let code = out[9..12].parse().unwrap_or(0);
        let body = out.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        (code, body)
    }

    fn decision(body: &str) -> String {
        serde_json::from_str::<Value>(body).unwrap()["hookSpecificOutput"]["permissionDecision"]
            .as_str()
            .unwrap_or("none")
            .to_string()
    }

    #[tokio::test]
    async fn endpoint_rejects_a_wrong_token_and_defers_uncovered_tools() {
        let dir = TmpDir::new();
        let (st, _rx, _c) = stage(dir.path(), true, SandboxMode::MainWorkspace, None);
        let server = start(st, true).await.unwrap();
        let (code, _) = call(&server, "wrong", json!({"tool_name": "Bash"})).await;
        assert_eq!(code, 403);
        let (code, body) = call(&server, &server.token.clone(), json!({"tool_name": "TodoWrite", "tool_input": {}})).await;
        assert_eq!((code, body.as_str()), (200, "{}"));
        // Claude would refuse a search by itself: under `-p` it cannot ask.
        let (_, body) = call(&server, &server.token.clone(), json!({"tool_name": "WebSearch", "tool_input": {"query": "q"}})).await;
        assert_eq!(decision(&body), "allow");
    }

    #[tokio::test]
    async fn read_only_commands_pass_and_others_wait_for_the_card() {
        let dir = TmpDir::new();
        let (dec_tx, dec_rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(dec_rx);
        let (st, mut rx, _c) = stage(dir.path(), true, SandboxMode::MainWorkspace, Some(inbox));
        let server = start(st, true).await.unwrap();
        let tok = server.token.clone();

        let (_, body) = call(&server, &tok, json!({"tool_name": "Bash", "tool_input": {"command": "git status"}})).await;
        assert_eq!(decision(&body), "allow");

        // A mutating command raises a card and waits; the idle timer sees the wait.
        let waiting = server.waiting.clone();
        let pending = tokio::spawn({
            let tok = tok.clone();
            let url = server.url.clone();
            async move {
                let s = HookServer { turn: Default::default(), url, token: tok.clone(), waiting: Arc::new(AtomicUsize::new(0)), meter: Default::default(), task: tokio::spawn(async {}) };
                call(&s, &tok, json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf build"}})).await
            }
        });
        let card = loop {
            if let Some(AgentEvent::ApprovalNeeded { request, .. }) = rx.recv().await {
                break request;
            }
        };
        assert!(card.id.starts_with("lead:claude-hook:"));
        assert!(card.command.contains("rm -rf build"));
        assert_eq!(waiting.load(Ordering::SeqCst), 1);
        dec_tx.send(super::super::ApprovalDecision { request_id: card.id.clone(), approved: false }).unwrap();
        let (_, body) = pending.await.unwrap();
        assert_eq!(decision(&body), "deny");
        assert!(body.contains("declined"));
        assert_eq!(waiting.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn stopping_the_run_answers_a_waiting_card_with_deny() {
        let dir = TmpDir::new();
        let (_dec_tx, dec_rx) = mpsc::unbounded_channel();
        let (st, mut rx, cancel_tx) = stage(dir.path(), true, SandboxMode::MainWorkspace, Some(ApprovalInbox::new(dec_rx)));
        let server = start(st, true).await.unwrap();
        let tok = server.token.clone();
        let url = server.url.clone();
        let pending = tokio::spawn(async move {
            let s = HookServer { turn: Default::default(), url, token: tok.clone(), waiting: Arc::new(AtomicUsize::new(0)), meter: Default::default(), task: tokio::spawn(async {}) };
            call(&s, &tok, json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf build"}})).await
        });
        while !matches!(rx.recv().await, Some(AgentEvent::ApprovalNeeded { .. })) {}
        cancel_tx.send(true).unwrap();
        let (_, body) = pending.await.unwrap();
        assert_eq!(decision(&body), "deny");
        assert!(body.contains("stopped"));
    }

    #[tokio::test]
    async fn read_only_stage_never_gets_an_edit_allowed_and_no_inbox_means_deny() {
        let dir = TmpDir::new();
        let (st, _rx, _c) = stage(dir.path(), false, SandboxMode::ReadOnly, None);
        let server = start(st, true).await.unwrap();
        let tok = server.token.clone();
        let f = dir.path().join("a.ts").to_string_lossy().to_string();
        let (_, body) = call(&server, &tok, json!({"tool_name": "Edit", "tool_input": {"file_path": f}})).await;
        assert_eq!(decision(&body), "deny");
        let (_, body) = call(&server, &tok, json!({"tool_name": "Read", "tool_input": {"file_path": f}})).await;
        assert_eq!(decision(&body), "allow");
    }
}
