pub mod claude;
pub mod claude_hook;
pub mod codex;
pub mod computer_use;
pub mod gemini;
pub mod grok;
pub mod handoff;
pub mod link_check;
pub mod orchestrator;
pub mod pi;
pub mod pi_google;
pub mod policy;
pub mod leash;
pub mod pool;
pub mod review;
pub mod task_list;
pub mod timing;
mod worker_run;
pub mod workers;

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc, watch};

use crate::config::MuConfig;
use crate::model::{
    ActiveWorkerSnapshot, AgentNode, ApprovalRequest, ImageAttachment, SessionMemory, TokenUsage,
};

#[derive(Debug, Default)]
pub struct StageOutcome {
    /// Set when the backend started a newer `AgentTurn` mid-stage (e.g. Pi consuming a
    /// mid-run Steer/FollowUp) so the orchestrator finishes the latest `node_id`.
    pub final_node_id: Option<String>,
    /// Any `Steer`/`FollowUp` commands pulled from `rpc_cmd_rx` that the backend could not
    /// execute before settling, returned so the orchestrator re-queues them without loss.
    pub unconsumed_commands: Vec<RpcUserCommand>,
    /// Latency breakdown filled by the backend adapters; `run_stage_via_cli` completes it
    /// (`total_ms`) and reports it via `AgentEvent::StageTiming`.
    pub timing: Option<StageTiming>,
}

/// Whether a stage ran on a pooled warm process, a freshly spawned pooled one, or no pool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PoolState {
    #[default]
    NotPooled,
    Warm,
    Cold,
}

/// Per-stage latency breakdown. All `*_ms` fields are offsets from stage start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StageTiming {
    pub spawned_ms: Option<u64>,
    /// First stdout line (warm Pi/ACP: first line after prompt dispatch).
    pub first_line_ms: Option<u64>,
    /// First `TextDelta`.
    pub first_text_ms: Option<u64>,
    pub total_ms: u64,
    pub pool: PoolState,
    /// Cold pooled agy/Pi only.
    pub handshake_ms: Option<u64>,
    /// Claude `result.duration_ms` when present.
    pub cli_duration_ms: Option<u64>,
    /// Claude `result.duration_api_ms` when present.
    pub cli_api_ms: Option<u64>,
}

/// Pre-turn (fingerprint + checkpoint) latency for one run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PreTurnTiming {
    pub fingerprint_ms: Option<u64>,
    pub checkpoint_ms: Option<u64>,
    pub wall_ms: u64,
}

/// Records stage milestones. `mark_*` are idempotent: the first call wins.
#[derive(Debug, Clone, Copy)]
pub struct StageClock {
    start: std::time::Instant,
    spawned: Option<std::time::Instant>,
    line: Option<std::time::Instant>,
    text: Option<std::time::Instant>,
}

#[allow(dead_code)]
impl StageClock {
    pub fn new() -> Self {
        Self::new_at(std::time::Instant::now())
    }
    pub fn new_at(start: std::time::Instant) -> Self {
        Self {
            start,
            spawned: None,
            line: None,
            text: None,
        }
    }
    pub fn mark_spawned(&mut self) {
        self.mark_spawned_at(std::time::Instant::now());
    }
    pub fn mark_line(&mut self) {
        self.mark_line_at(std::time::Instant::now());
    }
    pub fn mark_text(&mut self) {
        self.mark_text_at(std::time::Instant::now());
    }
    pub fn mark_spawned_at(&mut self, at: std::time::Instant) {
        self.spawned.get_or_insert(at);
    }
    pub fn mark_line_at(&mut self, at: std::time::Instant) {
        self.line.get_or_insert(at);
    }
    pub fn mark_text_at(&mut self, at: std::time::Instant) {
        self.text.get_or_insert(at);
    }
    fn offset_ms(&self, at: std::time::Instant) -> u64 {
        at.saturating_duration_since(self.start).as_millis() as u64
    }
    pub fn finish(
        &self,
        pool: PoolState,
        handshake_ms: Option<u64>,
        cli: (Option<u64>, Option<u64>),
    ) -> StageTiming {
        self.finish_at(std::time::Instant::now(), pool, handshake_ms, cli)
    }
    pub fn finish_at(
        &self,
        end: std::time::Instant,
        pool: PoolState,
        handshake_ms: Option<u64>,
        cli: (Option<u64>, Option<u64>),
    ) -> StageTiming {
        StageTiming {
            spawned_ms: self.spawned.map(|t| self.offset_ms(t)),
            first_line_ms: self.line.map(|t| self.offset_ms(t)),
            first_text_ms: self.text.map(|t| self.offset_ms(t)),
            total_ms: self.offset_ms(end),
            pool,
            handshake_ms,
            cli_duration_ms: cli.0,
            cli_api_ms: cli.1,
        }
    }
}

impl Default for StageClock {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct ApprovalDecision {
    pub request_id: String,
    pub approved: bool,
}

/// Shared approval-decision inbox. Multiple parallel workers may wait for different request ids;
/// whoever is currently draining the channel stashes decisions that belong to someone else and
/// wakes the other waiters, so no decision is discarded.
pub struct ApprovalInbox {
    rx: Mutex<mpsc::UnboundedReceiver<ApprovalDecision>>,
    stash: std::sync::Mutex<std::collections::HashMap<String, bool>>,
    notify: tokio::sync::Notify,
}

impl ApprovalInbox {
    pub fn new(rx: mpsc::UnboundedReceiver<ApprovalDecision>) -> Arc<Self> {
        Arc::new(Self {
            rx: Mutex::new(rx),
            stash: std::sync::Mutex::new(std::collections::HashMap::new()),
            notify: tokio::sync::Notify::new(),
        })
    }

    /// Waits for the decision with `id`. `None` means cancelled; a closed channel yields
    /// `Some(false)`.
    pub async fn wait_for(&self, id: &str, cancel: &mut watch::Receiver<bool>) -> Option<bool> {
        match self.pull(|k| k == id, Some(cancel)).await {
            Pulled::Mine(d) => Some(d.approved),
            Pulled::Closed => Some(false),
            Pulled::Cancelled => None,
        }
    }

    /// Waits for the next decision whose request id satisfies `is_mine` (e.g. Pi's currently
    /// pending UI requests). Decisions for other ids are stashed for their own waiters. The
    /// receiver lock is held only while actually awaiting the next decision, and the future is
    /// cancel-safe: receiving and returning/stashing never straddle an await point. `None`
    /// means the channel closed (and nothing stashed matched).
    pub async fn next_matching<F: Fn(&str) -> bool>(&self, is_mine: F) -> Option<ApprovalDecision> {
        match self.pull(is_mine, None).await {
            Pulled::Mine(d) => Some(d),
            Pulled::Closed | Pulled::Cancelled => None,
        }
    }

    async fn pull<F: Fn(&str) -> bool>(
        &self,
        is_mine: F,
        mut cancel: Option<&mut watch::Receiver<bool>>,
    ) -> Pulled {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            {
                let mut stash = self.stash.lock().unwrap_or_else(|e| e.into_inner());
                let key = stash.keys().find(|k| is_mine(k)).cloned();
                if let Some((request_id, approved)) = key.and_then(|k| stash.remove_entry(&k)) {
                    return Pulled::Mine(ApprovalDecision { request_id, approved });
                }
            }

            tokio::select! {
                biased;
                _ = cancel_or_pending(cancel.as_deref_mut()) => return Pulled::Cancelled,
                _ = &mut notified => continue,
                mut guard = self.rx.lock() => {
                    tokio::select! {
                        biased;
                        _ = cancel_or_pending(cancel.as_deref_mut()) => return Pulled::Cancelled,
                        _ = &mut notified => continue,
                        dec = guard.recv() => match dec {
                            Some(d) if is_mine(&d.request_id) => return Pulled::Mine(d),
                            Some(d) => {
                                self.stash
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .insert(d.request_id, d.approved);
                                self.notify.notify_waiters();
                                continue;
                            }
                            None => return Pulled::Closed,
                        },
                    }
                }
            }
        }
    }
}

enum Pulled {
    Mine(ApprovalDecision),
    Closed,
    Cancelled,
}

async fn cancel_or_pending(cancel: Option<&mut watch::Receiver<bool>>) {
    match cancel {
        Some(c) => wait_cancelled(c).await,
        None => std::future::pending().await,
    }
}

/// Char-safe truncation of text shown on an approval card.
pub fn truncate_for_approval(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str(&format!("\n[truncated {} chars]", total - max_chars));
    out
}

#[derive(Debug, Clone)]
pub enum RpcUserCommand {
    Steer {
        message: String,
        images: Vec<ImageAttachment>,
    },
    FollowUp {
        message: String,
        images: Vec<ImageAttachment>,
    },
    CancelWorker {
        worker_id: String,
    },
}

/// Resolves a managed Pi `pi-launcher.js` directly to its current release `cli.js`
/// and `PI_MANAGED_INSTALL_ROOT`, avoiding an intermediate `spawnSync(node, ...)` hop.
fn resolve_managed_pi_launcher(script: &Path) -> Option<(PathBuf, PathBuf)> {
    let fname = script.file_name()?.to_str()?;
    if !fname.eq_ignore_ascii_case("pi-launcher.js") {
        return None;
    }
    let bin_dir = script.parent()?;
    let agent_dir = bin_dir.parent()?;
    let install_root = agent_dir.join("install");
    let current_version = std::fs::read_to_string(install_root.join("current-version"))
        .ok()?
        .trim()
        .to_string();
    if current_version.is_empty()
        || current_version == "."
        || current_version == ".."
        || !current_version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
    {
        return None;
    }
    let pkg_dir = install_root
        .join("releases")
        .join(&current_version)
        .join("node_modules")
        .join("@earendil-works")
        .join("pi-coding-agent");
    let pkg_raw = std::fs::read_to_string(pkg_dir.join("package.json")).ok()?;
    let pkg_json: serde_json::Value = serde_json::from_str(&pkg_raw).ok()?;
    let bin_rel = pkg_json
        .get("bin")
        .and_then(|b| {
            b.as_str()
                .or_else(|| b.get("pi").and_then(|v| v.as_str()))
        })?;
    let cli_path = pkg_dir.join(bin_rel.trim_start_matches(['\\', '/']));
    if cli_path.is_file() {
        Some((cli_path, install_root))
    } else {
        None
    }
}

/// Resolves an npm-generated (or Pi-managed) Windows `.cmd` shim directly to
/// `(node_bin, script.js, optional_env)` so multi-line prompts and shell metacharacters
/// (`&`, `|`, `>`, `%`) never hit `cmd.exe`, and managed Pi launches in 1 Node process instead of 3.
pub fn resolve_npm_cmd_shim(cmd_path: &Path) -> Option<(PathBuf, PathBuf, Option<(&'static str, PathBuf)>)> {
    let ext = cmd_path.extension()?.to_str()?;
    if !ext.eq_ignore_ascii_case("cmd") {
        return None;
    }
    let content = std::fs::read_to_string(cmd_path).ok()?;
    let parent = cmd_path.parent()?;
    for marker in ["\"%dp0%\\", "\"%~dp0\\", "\"%dp0%", "\"%~dp0"] {
        let mut search_from = 0;
        while let Some(rel_idx) = content[search_from..].find(marker) {
            let start = search_from + rel_idx;
            let after_start = start + marker.len();
            let after = &content[after_start..];
            let Some(end) = after.find('"') else {
                break;
            };
            search_from = after_start + end + 1;
            // Critical on Windows: strip any leading '\' or '/' so `parent.join(rel)` never resets to drive root!
            let rel = after[..end].trim_start_matches(['\\', '/']);
            let lower = rel.to_ascii_lowercase();
            if lower.ends_with(".js") || lower.ends_with(".mjs") || lower.ends_with(".cjs") {
                let script = parent.join(rel);
                if script.is_file() {
                    let local_node = parent.join("node.exe");
                    let node_bin = if local_node.is_file() {
                        local_node
                    } else {
                        PathBuf::from("node")
                    };
                    if let Some((cli_path, install_root)) = resolve_managed_pi_launcher(&script) {
                        return Some((
                            node_bin,
                            cli_path,
                            Some(("PI_MANAGED_INSTALL_ROOT", install_root)),
                        ));
                    }
                    return Some((node_bin, script, None));
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn is_ps1_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ps1"))
}

/// Resolves a bare Windows command name via `path_env` (without preferring the working
/// directory over `PATH`), preferring a sibling `.cmd` shim over `.ps1` when present.
#[cfg(windows)]
fn resolve_bare_cli_in_path(bin: &str, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let p = Path::new(bin);
    if p.extension().is_some() || bin.contains(['/', '\\']) {
        return None;
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let found = which::which_in(bin, path_env, cwd).ok()?;
    if is_ps1_path(&found) {
        let cmd_sibling = found.with_extension("cmd");
        if cmd_sibling.is_file() {
            return Some(cmd_sibling);
        }
    }
    Some(found)
}

/// A saved absolute path that no longer exists (e.g. the CLI was reinstalled under another npm
/// prefix) falls back to its bare name on `PATH`, so a moved install heals instead of failing in `cmd.exe`.
#[cfg(windows)]
fn resolve_stale_cli_path(bin: &str, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let p = Path::new(bin);
    if !bin.contains(['/', '\\']) || p.exists() {
        return None;
    }
    resolve_bare_cli_in_path(p.file_stem()?.to_str()?, path_env)
}

/// Builds a `tokio::process::Command` for a configured CLI binary, bypassing `cmd.exe`
/// for npm `.cmd` shims and hiding transient console windows on Windows GUI builds.
pub fn build_cli_command(bin: &str) -> Command {
    #[cfg(windows)]
    let mut cmd = {
        let path_env = std::env::var_os("PATH");
        let resolved = resolve_bare_cli_in_path(bin, path_env.as_deref())
            .or_else(|| resolve_stale_cli_path(bin, path_env.as_deref()));
        let effective_path = resolved.as_deref().unwrap_or_else(|| Path::new(bin));
        if is_ps1_path(effective_path) {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
            c.arg(effective_path);
            c
        } else if let Some((node_bin, script, extra_env)) = resolve_npm_cmd_shim(effective_path) {
            let mut c = Command::new(node_bin);
            c.arg(script);
            if let Some((k, v)) = extra_env {
                c.env(k, v);
            }
            c
        } else {
            Command::new(effective_path)
        }
    };

    #[cfg(not(windows))]
    let mut cmd = Command::new(bin);

    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    // For the scripts of the "Mu Design" add-on, whichever agent runs them.
    if let Some(browser) = crate::mu_design::chrome_path() {
        cmd.env("CHROME_PATH", browser);
    }
    cmd.kill_on_drop(true);
    cmd
}

/// Synchronously terminates a process and its entire child tree (used during Drop/shutdown).
pub fn kill_pid_tree_sync(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .output();
    }
    crate::mu_design::sweep_soon();
}

/// Resolves as soon as `cancel_rx` becomes `true` (even if it was already `true` before entering
/// `tokio::select!`). Never busy-loops if the sender is dropped while still `false`.
pub async fn wait_cancelled(cancel_rx: &mut watch::Receiver<bool>) {
    if *cancel_rx.borrow_and_update() {
        return;
    }
    loop {
        match cancel_rx.changed().await {
            Ok(()) => {
                if *cancel_rx.borrow_and_update() {
                    return;
                }
            }
            Err(_) => {
                if *cancel_rx.borrow() {
                    return;
                }
                std::future::pending::<()>().await;
            }
        }
    }
}

/// Terminates a spawned CLI child and all of its descendant processes (prevents orphaned
/// dev servers, test runners, and subagents on Windows).
pub async fn kill_process_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let mut k = build_cli_command("taskkill");
        k.args(["/F", "/T", "/PID", &pid.to_string()]);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), k.output()).await;
    }
    let _ = child.kill().await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await;
    crate::mu_design::sweep_soon();
}

/// Asynchronously drains a child's stderr pipe so verbose stderr output can never fill the
/// OS pipe buffer and deadlock the child process, keeping the last ~1200 chars for diagnostics.
pub fn spawn_stderr_drain(stderr: Option<tokio::process::ChildStderr>) -> StderrDrain {
    let buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let shared = buf.clone();
    let handle = tokio::spawn(async move {
        use tokio::io::BufReader;
        if let Some(err) = stderr {
            let mut lines = LossyLines::new(BufReader::new(err));
            while let Ok(Some(line)) = lines.next_line().await {
                let mut out = shared.lock().unwrap_or_else(|e| e.into_inner());
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&line);
                if out.len() > 2400 {
                    let trimmed: String = out
                        .chars()
                        .rev()
                        .take(1200)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    *out = trimmed;
                }
            }
        }
    });
    StderrDrain { handle, buf }
}

/// Handle to a background stderr drain; text collected so far survives an abort/timeout.
pub struct StderrDrain {
    handle: tokio::task::JoinHandle<()>,
    buf: std::sync::Arc<std::sync::Mutex<String>>,
}

impl StderrDrain {
    pub fn abort(&self) {
        self.handle.abort();
    }

    pub fn snapshot(&self) -> String {
        self.buf.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Waits up to `timeout` for the drain to reach EOF, then aborts it and returns whatever
    /// was collected (never loses already-read lines).
    pub async fn finish(&mut self, timeout: std::time::Duration) -> String {
        if tokio::time::timeout(timeout, &mut self.handle).await.is_err() {
            self.handle.abort();
        }
        self.snapshot()
    }
}

/// Maximum bytes kept for a single line from a child's stdout/stderr (16 MiB). Longer lines are
/// dropped (reported as an empty line) so a runaway producer can never exhaust memory.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Cancel-safe, UTF-8-lossy line reader. Built on `fill_buf`/`consume` so a partially read line
/// lives in `self.buf` and survives the `next_line` future being dropped (e.g. losing a
/// `select!` race). Invalid UTF-8 becomes U+FFFD instead of an `InvalidData` error that would
/// abort the stage. Trailing `\r`/`\n` are stripped. An over-long line is skipped and yields
/// `Some(String::new())` (callers skip empty lines).
pub struct LossyLines<R> {
    reader: R,
    buf: Vec<u8>,
    skipping: bool,
    max_line: usize,
    dropped: u64,
    dropped_reported: bool,
}

impl<R: tokio::io::AsyncBufRead + Unpin> LossyLines<R> {
    pub fn new(reader: R) -> Self {
        Self::with_max_line(reader, MAX_LINE_BYTES)
    }

    pub fn with_max_line(reader: R, max_line: usize) -> Self {
        Self {
            reader,
            buf: Vec::new(),
            skipping: false,
            max_line,
            dropped: 0,
            dropped_reported: false,
        }
    }

    /// Number of over-long lines skipped so far.
    #[allow(dead_code)]
    pub fn dropped_lines(&self) -> u64 {
        self.dropped
    }

    /// True exactly once: the first time it is called after a line has been dropped.
    pub fn take_first_dropped(&mut self) -> bool {
        if self.dropped > 0 && !self.dropped_reported {
            self.dropped_reported = true;
            true
        } else {
            false
        }
    }

    pub fn into_inner(self) -> R {
        self.reader
    }

    fn take_line(&mut self) -> String {
        let mut bytes = std::mem::take(&mut self.buf);
        while matches!(bytes.last(), Some(b'\n' | b'\r')) {
            bytes.pop();
        }
        String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }

    /// `Ok(None)` at EOF with nothing buffered. Cancel-safe.
    pub async fn next_line(&mut self) -> std::io::Result<Option<String>> {
        use tokio::io::AsyncBufReadExt;
        loop {
            let (consumed, found_newline, eof) = {
                let available = self.reader.fill_buf().await?;
                if available.is_empty() {
                    (0, false, true)
                } else {
                    match available.iter().position(|&b| b == b'\n') {
                        Some(i) => {
                            if self.skipping {
                                // nothing to keep
                            } else if self.buf.len().saturating_add(i) > self.max_line {
                                self.skipping = true;
                                self.dropped += 1;
                                self.buf = Vec::new();
                            } else {
                                self.buf.extend_from_slice(&available[..i]);
                            }
                            (i + 1, true, false)
                        }
                        None => {
                            let n = available.len();
                            if self.skipping {
                                // nothing to keep
                            } else if self.buf.len().saturating_add(n) > self.max_line {
                                self.skipping = true;
                                self.dropped += 1;
                                self.buf = Vec::new();
                            } else {
                                self.buf.extend_from_slice(available);
                            }
                            (n, false, false)
                        }
                    }
                }
            };
            if eof {
                if self.skipping {
                    self.skipping = false;
                    return Ok(Some(String::new()));
                }
                if self.buf.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(self.take_line()));
            }
            self.reader.consume(consumed);
            if found_newline {
                if self.skipping {
                    self.skipping = false;
                    return Ok(Some(String::new()));
                }
                return Ok(Some(self.take_line()));
            }
        }
    }
}

/// RAII registration of a spawned child's pid with the pool's live-pid registry. Every exit path
/// of a stage must leave the registry clean: a stale pid could later be recycled by the OS and
/// then tree-killed by `close_all_sync` at app quit.
///
/// While armed, dropping the guard (an error / early-return / aborted-task exit) also tree-kills
/// the pid. Call `disarm()` once the process is known to be gone (after `child.wait()` or
/// `kill_process_tree`).
pub struct PidGuard {
    pool: Option<Arc<pool::BackendPool>>,
    pid: Option<u32>,
    armed: bool,
}

impl PidGuard {
    pub fn new(pool: Option<Arc<pool::BackendPool>>, pid: Option<u32>) -> Self {
        if let Some(p) = pool.as_ref() {
            p.register_pid(pid);
        }
        Self {
            pool,
            pid,
            armed: pid.is_some(),
        }
    }

    pub fn disarm(&mut self) {
        if let Some(p) = self.pool.as_ref() {
            p.unregister_pid(self.pid);
        }
        self.armed = false;
    }
}

impl Drop for PidGuard {
    fn drop(&mut self) {
        if self.armed {
            if let Some(pid) = self.pid {
                kill_pid_tree_sync(pid);
            }
            self.disarm();
        }
    }
}

/// How long a stage may stay silent before an informational notice, how often that repeats, and
/// the optional hard timeout. Pure state machine: `action_at` is a pure function of the state
/// and a clock value; `wait` sleeps to the next deadline and is cancel-safe because it
/// recomputes everything from state on every poll.
#[derive(Debug, Clone)]
pub struct IdleWatch {
    last: std::time::Instant,
    notice_after: Option<std::time::Duration>,
    repeat_every: std::time::Duration,
    hard_after: Option<std::time::Duration>,
    notices: u32,
    paused: bool,
    holds: Option<Arc<std::sync::atomic::AtomicUsize>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleAction {
    Notice(std::time::Duration),
    HardTimeout(std::time::Duration),
}

pub const IDLE_NOTICE_REPEAT: std::time::Duration = std::time::Duration::from_secs(600);

impl IdleWatch {
    pub fn new(
        notice_after: Option<std::time::Duration>,
        repeat_every: std::time::Duration,
        hard_after: Option<std::time::Duration>,
    ) -> Self {
        Self {
            last: std::time::Instant::now(),
            notice_after,
            repeat_every,
            hard_after,
            notices: 0,
            paused: false,
            holds: None,
        }
    }

    /// While `holds` is above zero (approval cards waiting on the user) the stage is never idle.
    pub fn held_by(mut self, holds: Option<Arc<std::sync::atomic::AtomicUsize>>) -> Self {
        self.holds = holds;
        self
    }

    fn held(&self) -> bool {
        self.holds
            .as_ref()
            .is_some_and(|h| h.load(std::sync::atomic::Ordering::SeqCst) > 0)
    }

    pub fn from_config(config: &MuConfig) -> Self {
        let notice = config.orchestration.idle_notice_secs;
        let hard = config.orchestration.idle_timeout_secs;
        Self::new(
            (notice > 0).then(|| std::time::Duration::from_secs(notice)),
            IDLE_NOTICE_REPEAT,
            (hard > 0).then(|| std::time::Duration::from_secs(hard)),
        )
    }

    /// Output arrived: restart the silence clock.
    pub fn touch(&mut self) {
        self.last = std::time::Instant::now();
        self.notices = 0;
    }

    /// While paused (waiting on a human) the stage is never idle. Resuming restarts the clock.
    pub fn pause(&mut self, paused: bool) {
        if self.paused && !paused {
            self.touch();
        }
        self.paused = paused;
    }

    fn next_notice_due(&self) -> Option<std::time::Duration> {
        self.notice_after
            .map(|n| n.saturating_add(self.repeat_every.saturating_mul(self.notices)))
    }

    pub fn action_at(&self, now: std::time::Instant) -> Option<IdleAction> {
        if self.paused {
            return None;
        }
        let silent = now.saturating_duration_since(self.last);
        if self.hard_after.is_some_and(|h| silent >= h) {
            return Some(IdleAction::HardTimeout(silent));
        }
        if self.next_notice_due().is_some_and(|d| silent >= d) {
            return Some(IdleAction::Notice(silent));
        }
        None
    }

    fn next_deadline(&self) -> Option<std::time::Instant> {
        if self.paused {
            return None;
        }
        let notice = self.next_notice_due();
        let soonest = match (notice, self.hard_after) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }?;
        Some(self.last + soonest)
    }

    /// Resolves with the next due action. Pends forever when paused or when nothing is enabled.
    pub async fn wait(&mut self) -> IdleAction {
        loop {
            // A hold is set from outside without waking this loop: re-check it every second.
            if self.held() {
                self.touch();
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
            let now = std::time::Instant::now();
            if let Some(action) = self.action_at(now) {
                if matches!(action, IdleAction::Notice(_)) {
                    self.notices = self.notices.saturating_add(1);
                }
                return action;
            }
            match self.next_deadline() {
                Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
                None => std::future::pending::<()>().await,
            }
        }
    }
}

pub fn format_idle_notice(role: &str, silent_for: std::time::Duration) -> String {
    let mins = (silent_for.as_secs() / 60).max(1);
    format!("No output from {role} for {mins} min \u{2014} still running; press Stop to cancel")
}

pub fn format_idle_timeout(silent_for: std::time::Duration) -> String {
    let mins = (silent_for.as_secs() / 60).max(1);
    format!("No output for {mins} min, stage cancelled by idle timeout")
}

/// Why `pump_stdout` returned.
#[derive(Debug)]
pub enum PumpEnd {
    /// Stdout reached EOF before the child's exit status was observed.
    Eof,
    /// The child exited (its stdout may or may not have reached EOF within the drain window).
    Exited(std::process::ExitStatus),
    Cancelled,
    /// Hard idle timeout; carries how long the stage was silent.
    Idle(std::time::Duration),
}

/// How long stdout may keep delivering after the child itself has exited. A grandchild (dev
/// server, watcher) that inherited the stdout handle keeps the pipe open forever otherwise.
pub const EXIT_DRAIN: std::time::Duration = std::time::Duration::from_millis(750);

/// Shared stdout pump for CLI backends that stream one event per line. Arms: cancellation, the
/// child's exit (once; starts a short drain deadline), the idle watch, and the next stdout line.
/// `on_line` receives every raw line (including empty ones); `on_notice` receives informational
/// idle notices. Does not kill anything: the caller decides based on the returned `PumpEnd`.
pub async fn pump_stdout<R, L, N>(
    child: &mut tokio::process::Child,
    lines: &mut LossyLines<R>,
    cancel_rx: &mut watch::Receiver<bool>,
    idle: &mut IdleWatch,
    mut on_line: L,
    on_notice: N,
) -> std::io::Result<PumpEnd>
where
    R: tokio::io::AsyncBufRead + Unpin,
    L: FnMut(String),
    N: FnMut(std::time::Duration),
{
    let on_line = |line| {
        on_line(line);
        false
    };
    let end = pump_until(child, lines, cancel_rx, idle, on_line, on_notice).await?;
    Ok(end.expect("nothing asks this pump to stop"))
}

/// `pump_stdout` for a program that outlives a turn: `None` once `on_line` returns true.
pub async fn pump_until<R, L, N>(
    child: &mut tokio::process::Child,
    lines: &mut LossyLines<R>,
    cancel_rx: &mut watch::Receiver<bool>,
    idle: &mut IdleWatch,
    mut on_line: L,
    mut on_notice: N,
) -> std::io::Result<Option<PumpEnd>>
where
    R: tokio::io::AsyncBufRead + Unpin,
    L: FnMut(String) -> bool,
    N: FnMut(std::time::Duration),
{
    let mut exited: Option<std::process::ExitStatus> = None;
    let mut drain_deadline: Option<tokio::time::Instant> = None;
    loop {
        tokio::select! {
            biased;
            _ = wait_cancelled(cancel_rx) => return Ok(Some(PumpEnd::Cancelled)),
            st = child.wait(), if exited.is_none() => {
                exited = Some(st?);
                drain_deadline = Some(tokio::time::Instant::now() + EXIT_DRAIN);
            }
            _ = async {
                match drain_deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                return Ok(Some(PumpEnd::Exited(exited.expect("deadline implies exit"))));
            }
            action = idle.wait() => match action {
                IdleAction::Notice(silent) => on_notice(silent),
                IdleAction::HardTimeout(silent) => return Ok(Some(PumpEnd::Idle(silent))),
            },
            line = lines.next_line() => match line? {
                Some(l) => {
                    idle.touch();
                    if on_line(l) {
                        return Ok(None);
                    }
                }
                None => {
                    return Ok(Some(match exited {
                        Some(st) => PumpEnd::Exited(st),
                        None => PumpEnd::Eof,
                    }));
                }
            },
        }
    }
}

/// Text for the one-per-stage notice emitted when `LossyLines` skipped an oversize line.
pub fn format_dropped_line_notice(role: &str) -> String {
    format!("A very large output line from {role} was skipped")
}

/// Reaps a child after `pump_stdout` reported `Eof`/error: waits up to 10 s, then tree-kills.
pub async fn reap_child(child: &mut tokio::process::Child) -> Option<std::process::ExitStatus> {
    match tokio::time::timeout(std::time::Duration::from_secs(10), child.wait()).await {
        Ok(Ok(st)) => Some(st),
        Ok(Err(_)) => None,
        Err(_) => {
            kill_process_tree(child).await;
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryHandle {
    Pi(String),
    Claude(String),
    Codex(String),
    Agy(String),
    Grok(String),
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum AgentEvent {
    StageStarted {
        session_id: String,
        stage_index: usize,
        node: AgentNode,
    },
    MemoryBound {
        session_id: String,
        handle: MemoryHandle,
    },
    PreambleRecorded {
        session_id: String,
        key: String,
        fingerprint: u64,
    },
    LeadContextSynced {
        session_id: String,
        backend: crate::model::LeadBackend,
        provider: crate::model::Provider,
        model_display_name: String,
        model_id: String,
        conversation_id: Option<String>,
    },
    CheckpointCreated {
        session_id: String,
        prompt_id: String,
        checkpoint: String,
    },
    SystemNotice {
        session_id: String,
        text: String,
        is_error: bool,
    },
    TextDelta {
        session_id: String,
        node_id: String,
        delta: String,
    },
    ThinkingState {
        session_id: String,
        node_id: String,
        active: bool,
        delta: Option<String>,
    },
    WorkersUpdated {
        session_id: String,
        workers: Vec<ActiveWorkerSnapshot>,
    },
    ChecklistUpdated {
        session_id: String,
        items: Vec<crate::model::ChecklistItem>,
    },
    ToolActivity {
        session_id: String,
        node_id: String,
        verb: String,
        target: String,
        preview: Vec<String>,
    },
    ToolUpsert {
        session_id: String,
        node_id: String,
        tool_id: String,
        verb: String,
        target: String,
        preview: Vec<String>,
        auto_expand: bool,
    },
    /// The tool call `tool_id` finished (only the Pi backend reports this; other backends close a
    /// tool implicitly at the next text/thinking/tool event). Carries no transcript content.
    ToolEnded {
        session_id: String,
        node_id: String,
        tool_id: String,
    },
    TokenUsage {
        session_id: String,
        node_id: String,
        usage: TokenUsage,
    },
    /// Size of the conversation as of the agent's latest request, cached tokens included.
    /// `TokenUsage` cannot say that: some providers leave cached tokens out, others add up a whole run.
    /// A backend that does not know the size (Codex CLI) never sends this.
    ContextSize {
        session_id: String,
        node_id: String,
        tokens: u64,
    },
    QuotaUpdated {
        provider: crate::model::Provider,
        quota: crate::quota::ProviderQuota,
    },
    ApprovalNeeded {
        session_id: String,
        request: ApprovalRequest,
    },
    WorkspaceChanged {
        session_id: String,
        path: String,
    },
    QueueConsumed {
        session_id: String,
    },
    LiveFrame {
        session_id: String,
        mode: String,
        frame_path: String,
        url: String,
        title: String,
        action: String,
    },
    ControlRequest {
        session_id: String,
        action: String,
        params: serde_json::Value,
        reply: Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<serde_json::Value>>>>,
    },
    RemoteCommand {
        /// Endpoint id of the phone, checked again when the command runs.
        device: String,
        action: String,
        params: serde_json::Value,
        reply: Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<serde_json::Value>>>>,
    },
    RemoteStatusChanged,
    StageTiming {
        session_id: String,
        node_id: String,
        label: String,
        timing: StageTiming,
    },
    PreTurnTiming {
        session_id: String,
        timing: PreTurnTiming,
    },
    /// Research mode: the Lead proposed (or changed) the plan the user is about to review.
    ResearchPlanReady {
        session_id: String,
        plan: crate::model::ResearchPlan,
    },
    /// Research mode: the finished report. `path` is None when it could not be saved to a file.
    ResearchReportReady {
        session_id: String,
        markdown: String,
        path: Option<PathBuf>,
    },
    /// Research mode: how the report's links and key claims held up so far.
    SourceCheckUpdated {
        session_id: String,
        check: crate::model::SourceCheck,
    },
    StageFinished {
        session_id: String,
        stage_index: usize,
        node_id: String,
        duration_ms: u64,
    },
    StageError {
        session_id: String,
        node_id: String,
        message: String,
    },
    RunCompleted {
        session_id: String,
        run_id: u64,
        cancelled: bool,
        unconsumed_commands: Vec<RpcUserCommand>,
    },
    /// The wait after a dropped connection is over (see `ui/app/resume.rs`).
    RetryReady {
        session_id: String,
        run_id: u64,
        unconsumed_commands: Vec<RpcUserCommand>,
    },
    BackgroundReviewStarted {
        session_id: String,
        review_id: u64,
        node_ids: Vec<String>,
    },
    BackgroundReviewFinished {
        session_id: String,
        review_id: u64,
        cancelled: bool,
        errors: Vec<String>,
        timing_rows: Vec<(String, StageTiming)>,
    },
    BackgroundWaveStarted {
        session_id: String,
        wave_id: u64,
        workers: Vec<ActiveWorkerSnapshot>,
    },
    BackgroundWaveUpdated {
        session_id: String,
        wave_id: u64,
        workers: Vec<ActiveWorkerSnapshot>,
    },
    /// One result ahead of the rest of its wave.
    BackgroundWaveReport {
        session_id: String,
        wave_id: u64,
        synthesis: crate::backend::workers::WaveSynthesisPayload,
    },
    BackgroundWaveFinished {
        session_id: String,
        wave_id: u64,
        cancelled: bool,
        workers: Vec<ActiveWorkerSnapshot>,
        synthesis: Option<crate::backend::workers::WaveSynthesisPayload>,
    },
}

pub struct StageInvocation<'a> {
    pub session_id: &'a str,
    pub node: &'a AgentNode,
    pub downstream_nodes: &'a [AgentNode],
    pub prompt: &'a str,
    pub images: &'a [ImageAttachment],
    pub working_dir: &'a Path,
    pub config: &'a MuConfig,
    /// `Some` enables persistent multi-turn conversation memory; `None` runs ephemerally (e.g. ReadOnly Reviewer).
    pub memory: Option<&'a SessionMemory>,
    /// Optional persistent backend pool for keeping Lead `agy acp` and `pi --mode rpc` processes warm.
    pub pool: Option<Arc<pool::BackendPool>>,
    /// Set `true` when the orchestrator already provisioned a git worktree at `working_dir`,
    /// preventing CLIs like `claude` from spawning a nested `--worktree`.
    pub worktree_already_provisioned: bool,
    /// `true` for a Lead stage whose orchestrator delegation instructions are active.
    pub lead_delegates: bool,
    /// The delegating Lead's "who does what" list (`LeadDuties::render`), resent every turn by
    /// engines with a per-turn system note. `None` for every other stage.
    pub lead_duties: Option<&'a str>,
    /// Compact recent-turn recap used only if a resumed provider session breaks and must start fresh.
    pub recent_recap: Option<&'a str>,
    pub tx: mpsc::UnboundedSender<AgentEvent>,
    /// Bidirectional decision stream for live interactive approvals (used by Pi RPC / ACP).
    pub approval_rx: Option<Arc<ApprovalInbox>>,
    /// Mid-run interactive steering & follow-up queue commands (used by Pi RPC mode).
    pub rpc_cmd_rx: Option<Arc<Mutex<mpsc::UnboundedReceiver<RpcUserCommand>>>>,
    /// Optional registry enabling detached background worker waves (used by Pi `spawn_workers`).
    pub workers: Option<Arc<workers::WorkerRegistry>>,
    /// Flips to `true` once an overlapped pre-turn git checkpoint/fingerprint has finished staging.
    pub pre_turn_gate: Option<watch::Receiver<bool>>,
    pub cancel_rx: watch::Receiver<bool>,
}

/// Returns `true` when an Anthropic/Claude node should route directly through the official `claude` CLI.
pub fn routes_claude_via_native_cli(node: &AgentNode, config: &MuConfig) -> bool {
    node.model.provider == crate::model::Provider::Anthropic
        && config.providers.claude_use_native_cli
        && !config.providers.claude_bin.trim().is_empty()
}

/// Returns `true` when `node` will execute via Pi RPC with `assets/mu-pi-extension.ts` loaded.
pub fn uses_pi_extension(node: &AgentNode, config: &MuConfig) -> bool {
    match config.providers.engine {
        crate::config::HarnessEngine::PiTokenEfficient => {
            let route_google_agy = node.model.provider == crate::model::Provider::Google
                && pi_google::google_route(config) == pi_google::GoogleRoute::Agy;
            !route_google_agy && !routes_claude_via_native_cli(node, config) && node.model.provider != crate::model::Provider::XAi
        }
        // The Google AI Ultra route is Pi-engine only: under Native CLIs delegation stays with
        // mu's own orchestrator flow, so Gemini keeps using agy there.
        crate::config::HarnessEngine::NativeClis => false,
    }
}

/// Shared execution contract for every CLI harness adapter (Pi token-efficient engine or Native CLIs).
pub async fn run_stage_via_cli(inv: StageInvocation<'_>) -> Result<StageOutcome> {
    if *inv.cancel_rx.borrow() {
        return Ok(StageOutcome::default());
    }
    let stage_start = std::time::Instant::now();
    let timing_tx = inv.tx.clone();
    let timing_session = inv.session_id.to_string();
    let timing_node_id = inv.node.id.clone();
    let timing_label = inv.node.role.clone();
    let timing_model = inv.node.model.display_name.clone();
    let mut outcome = run_stage_dispatch(inv).await?;
    let mut timing = outcome.timing.take().unwrap_or_default();
    timing.total_ms = stage_start.elapsed().as_millis() as u64;
    timing::log_timing_line(timing::format_log_line(
        &timing_session,
        &timing_label,
        &timing_model,
        &timing,
    ));
    let _ = timing_tx.send(AgentEvent::StageTiming {
        session_id: timing_session,
        node_id: timing_node_id,
        label: timing_label,
        timing: timing.clone(),
    });
    outcome.timing = Some(timing);
    Ok(outcome)
}

async fn run_stage_dispatch(inv: StageInvocation<'_>) -> Result<StageOutcome> {
    // Grok only signs in through its own program, so both engines use that.
    if inv.node.model.provider == crate::model::Provider::XAi {
        return grok::run_grok_stage(inv).await;
    }
    match inv.config.providers.engine {
        crate::config::HarnessEngine::PiTokenEfficient => {
            // Pi 1.8+ requires GEMINI_API_KEY for Google (no Antigravity OAuth login).
            // Route Google/Gemini stages transparently through logged-in `agy` CLI when
            // no Pi Google API key is configured.
            if inv.node.model.provider == crate::model::Provider::Google
                && pi_google::google_route(inv.config) == pi_google::GoogleRoute::Agy
            {
                gemini::run_gemini_stage(inv).await
            } else if routes_claude_via_native_cli(inv.node, inv.config) {
                // Route Claude models directly through official `claude` CLI by default so
                // Claude Pro/Max subscriptions run at standard 1x quota with zero third-party markup.
                claude::run_claude_stage(inv).await
            } else {
                pi::run_pi_stage(inv).await
            }
        }
        crate::config::HarnessEngine::NativeClis => match inv.node.model.provider {
            crate::model::Provider::Anthropic => claude::run_claude_stage(inv).await,
            crate::model::Provider::OpenAI => codex::run_codex_stage(inv).await,
            crate::model::Provider::Google => gemini::run_gemini_stage(inv).await,
            crate::model::Provider::XAi => grok::run_grok_stage(inv).await,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn dec(id: &str, approved: bool) -> ApprovalDecision {
        ApprovalDecision {
            request_id: id.to_string(),
            approved,
        }
    }

    #[tokio::test]
    async fn inbox_two_waiters_reverse_order() {
        let (tx, rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(rx);
        let (_ctx, crx) = watch::channel(false);
        let (i1, i2) = (inbox.clone(), inbox.clone());
        let (mut c1, mut c2) = (crx.clone(), crx.clone());
        let a = tokio::spawn(async move { i1.wait_for("a", &mut c1).await });
        let b = tokio::spawn(async move { i2.wait_for("b", &mut c2).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        tx.send(dec("b", false)).unwrap();
        tx.send(dec("a", true)).unwrap();
        let r = tokio::time::timeout(Duration::from_secs(5), async { (a.await, b.await) })
            .await
            .unwrap();
        assert_eq!(r.0.unwrap(), Some(true));
        assert_eq!(r.1.unwrap(), Some(false));
    }

    #[tokio::test]
    async fn inbox_blocked_waiter_gets_stashed_decision() {
        let (tx, rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(rx);
        let (_ctx, crx) = watch::channel(false);
        let (i1, i2) = (inbox.clone(), inbox.clone());
        let (mut c1, mut c2) = (crx.clone(), crx.clone());
        let a = tokio::spawn(async move { i1.wait_for("a", &mut c1).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let b = tokio::spawn(async move { i2.wait_for("b", &mut c2).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        // "a" holds the receiver lock; "b" is blocked behind it.
        tx.send(dec("b", true)).unwrap();
        let rb = tokio::time::timeout(Duration::from_secs(5), b).await.unwrap();
        assert_eq!(rb.unwrap(), Some(true));
        assert!(!a.is_finished());
        tx.send(dec("a", false)).unwrap();
        let ra = tokio::time::timeout(Duration::from_secs(5), a).await.unwrap();
        assert_eq!(ra.unwrap(), Some(false));
    }

    #[tokio::test]
    async fn inbox_cancel_returns_none() {
        let (_tx, rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(rx);
        let (ctx, mut crx) = watch::channel(false);
        let h = tokio::spawn(async move { inbox.wait_for("a", &mut crx).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        ctx.send(true).unwrap();
        let r = tokio::time::timeout(Duration::from_secs(5), h).await.unwrap();
        assert_eq!(r.unwrap(), None);
    }

    #[tokio::test]
    async fn inbox_closed_channel_denies() {
        let (tx, rx) = mpsc::unbounded_channel::<ApprovalDecision>();
        let inbox = ApprovalInbox::new(rx);
        let (_ctx, mut crx) = watch::channel(false);
        drop(tx);
        let r = tokio::time::timeout(Duration::from_secs(5), inbox.wait_for("a", &mut crx))
            .await
            .unwrap();
        assert_eq!(r, Some(false));
    }

    #[tokio::test]
    async fn next_matching_takes_decision_stashed_by_wait_for() {
        let (tx, rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(rx);
        let (_ctx, crx) = watch::channel(false);
        let (i1, i2) = (inbox.clone(), inbox.clone());
        let mut c1 = crx.clone();
        // "a" holds the receiver lock and will stash the decision for "p".
        let a = tokio::spawn(async move { i1.wait_for("a", &mut c1).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let p = tokio::spawn(async move { i2.next_matching(|id| id == "p").await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        tx.send(dec("p", true)).unwrap();
        let rp = tokio::time::timeout(Duration::from_secs(5), p).await.unwrap().unwrap();
        let rp = rp.expect("decision");
        assert_eq!((rp.request_id.as_str(), rp.approved), ("p", true));
        assert!(!a.is_finished());
        tx.send(dec("a", false)).unwrap();
        let ra = tokio::time::timeout(Duration::from_secs(5), a).await.unwrap();
        assert_eq!(ra.unwrap(), Some(false));
    }

    #[tokio::test]
    async fn wait_for_takes_decision_stashed_by_next_matching() {
        let (tx, rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(rx);
        let (_ctx, crx) = watch::channel(false);
        let (i1, i2) = (inbox.clone(), inbox.clone());
        let mut c2 = crx.clone();
        // next_matching holds the receiver lock and stashes the decision for "a".
        let p = tokio::spawn(async move { i1.next_matching(|id| id == "p").await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let a = tokio::spawn(async move { i2.wait_for("a", &mut c2).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        tx.send(dec("a", true)).unwrap();
        let ra = tokio::time::timeout(Duration::from_secs(5), a).await.unwrap();
        assert_eq!(ra.unwrap(), Some(true));
        assert!(!p.is_finished());
        tx.send(dec("p", false)).unwrap();
        let rp = tokio::time::timeout(Duration::from_secs(5), p).await.unwrap().unwrap();
        let rp = rp.expect("decision");
        assert_eq!((rp.request_id.as_str(), rp.approved), ("p", false));
    }

    #[tokio::test]
    async fn dropped_next_matching_does_not_lose_decisions() {
        let (tx, rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(rx);
        let (_ctx, mut crx) = watch::channel(false);
        // Dropped by the timeout while waiting.
        let r = tokio::time::timeout(Duration::from_millis(50), inbox.next_matching(|id| id == "p")).await;
        assert!(r.is_err());
        tx.send(dec("a", true)).unwrap();
        let r = tokio::time::timeout(Duration::from_secs(5), inbox.wait_for("a", &mut crx))
            .await
            .unwrap();
        assert_eq!(r, Some(true));

        // Dropped after it already stashed a foreign decision.
        let inbox2 = inbox.clone();
        let h = tokio::spawn(async move { inbox2.next_matching(|id| id == "p").await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        tx.send(dec("b", false)).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        h.abort();
        let _ = h.await;
        let r = tokio::time::timeout(Duration::from_secs(5), inbox.wait_for("b", &mut crx))
            .await
            .unwrap();
        assert_eq!(r, Some(false));
    }

    #[tokio::test]
    async fn idle_next_matching_does_not_block_wait_for() {
        let (tx, rx) = mpsc::unbounded_channel();
        let inbox = ApprovalInbox::new(rx);
        let (_ctx, mut crx) = watch::channel(false);
        // Pi with no pending UI: the caller exists but is not polling the inbox.
        let idle = inbox.next_matching(|_| false);
        tx.send(dec("a", true)).unwrap();
        let r = tokio::time::timeout(Duration::from_secs(5), inbox.wait_for("a", &mut crx))
            .await
            .unwrap();
        assert_eq!(r, Some(true));
        drop(idle);
    }

    // ---- LossyLines ----

    #[tokio::test]
    async fn lossy_lines_replaces_invalid_utf8_and_strips_crlf() {
        let data: &[u8] = b"ok\xFF\xFEbad\r\nsecond\n\nlast-no-newline";
        let mut lines = LossyLines::new(data);
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("ok\u{FFFD}\u{FFFD}bad"));
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("second"));
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some(""));
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("last-no-newline"));
        assert_eq!(lines.next_line().await.unwrap(), None);
    }

    #[tokio::test]
    async fn lossy_lines_skips_oversize_line_and_recovers() {
        let mut data = vec![b'x'; 100];
        data.push(b'\n');
        data.extend_from_slice(b"small\n");
        let mut lines = LossyLines::with_max_line(&data[..], 16);
        // Oversize line is reported as an empty line, never as text.
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some(""));
        assert_eq!(lines.dropped_lines(), 1);
        assert!(lines.take_first_dropped());
        assert!(!lines.take_first_dropped());
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("small"));
        assert_eq!(lines.next_line().await.unwrap(), None);
        assert_eq!(lines.dropped_lines(), 1);

        // Oversize line that spans many fill_buf chunks and ends at EOF without a newline.
        let big = vec![b'y'; 10_000];
        let mut lines = LossyLines::with_max_line(tokio::io::BufReader::with_capacity(64, &big[..]), 128);
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some(""));
        assert_eq!(lines.next_line().await.unwrap(), None);
    }

    #[tokio::test]
    async fn lossy_lines_returns_partial_final_line_at_eof() {
        let mut lines = LossyLines::new(&b"a\npartial"[..]);
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("a"));
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("partial"));
        assert_eq!(lines.next_line().await.unwrap(), None);
    }

    #[tokio::test]
    async fn lossy_lines_partial_data_survives_dropped_future() {
        use tokio::io::AsyncWriteExt;
        let (mut w, r) = tokio::io::duplex(1024);
        let mut lines = LossyLines::new(tokio::io::BufReader::new(r));
        w.write_all(b"hel").await.unwrap();
        // The read future is dropped (timeout) while a partial line is buffered.
        assert!(tokio::time::timeout(Duration::from_millis(50), lines.next_line()).await.is_err());
        w.write_all(b"lo\nworld\n").await.unwrap();
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("hello"));
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("world"));
        drop(w);
        assert_eq!(lines.next_line().await.unwrap(), None);
    }

    // ---- IdleWatch ----

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn idle_watch_notice_repeat_and_hard_timeout() {
        let t0 = std::time::Instant::now();
        let mut w = IdleWatch::new(Some(secs(180)), secs(600), Some(secs(3600)));
        w.last = t0;
        assert_eq!(w.action_at(t0 + secs(179)), None);
        assert_eq!(w.action_at(t0 + secs(180)), Some(IdleAction::Notice(secs(180))));
        // After the first notice the next one is a repeat interval later.
        w.notices = 1;
        assert_eq!(w.action_at(t0 + secs(181)), None);
        assert_eq!(w.action_at(t0 + secs(779)), None);
        assert_eq!(w.action_at(t0 + secs(780)), Some(IdleAction::Notice(secs(780))));
        w.notices = 2;
        assert_eq!(w.action_at(t0 + secs(1379)), None);
        assert_eq!(w.action_at(t0 + secs(1380)), Some(IdleAction::Notice(secs(1380))));
        // The hard timeout wins over a due notice.
        assert_eq!(w.action_at(t0 + secs(3600)), Some(IdleAction::HardTimeout(secs(3600))));
    }

    #[test]
    fn idle_watch_disabled_pause_and_touch() {
        let t0 = std::time::Instant::now();
        // Defaults: notice only, no hard timeout.
        let mut w = IdleWatch::new(Some(secs(180)), IDLE_NOTICE_REPEAT, None);
        w.last = t0;
        assert!(matches!(w.action_at(t0 + secs(100_000)), Some(IdleAction::Notice(_))));
        // Paused (waiting on a human) is never idle, however long it lasts.
        w.pause(true);
        assert_eq!(w.action_at(t0 + secs(100_000)), None);
        assert!(w.next_deadline().is_none());
        // Resuming restarts the silence clock.
        w.pause(false);
        assert!(w.last >= t0);
        assert_eq!(w.action_at(w.last + secs(10)), None);
        // touch() resets both the clock and the notice count.
        w.last = t0;
        w.notices = 3;
        w.touch();
        assert_eq!(w.notices, 0);
        assert!(w.last >= t0);
        // Everything off: never fires.
        let mut off = IdleWatch::new(None, IDLE_NOTICE_REPEAT, None);
        off.last = t0;
        assert_eq!(off.action_at(t0 + secs(1_000_000)), None);
        assert!(off.next_deadline().is_none());
    }

    #[test]
    fn idle_watch_from_config_and_message_format() {
        let detected = crate::config::DetectedClis {
            pi: None,
            claude: None,
            codex: None,
            gemini: None,
            grok: None,
        };
        let mut cfg = MuConfig::default_with_detected(&detected);
        let w = IdleWatch::from_config(&cfg);
        assert_eq!(w.notice_after, Some(secs(180)));
        assert_eq!(w.repeat_every, secs(600));
        assert_eq!(w.hard_after, None);
        cfg.orchestration.idle_notice_secs = 0;
        cfg.orchestration.idle_timeout_secs = 900;
        let w = IdleWatch::from_config(&cfg);
        assert_eq!(w.notice_after, None);
        assert_eq!(w.hard_after, Some(secs(900)));
        assert_eq!(
            format_idle_notice("Builder", secs(180)),
            "No output from Builder for 3 min \u{2014} still running; press Stop to cancel"
        );
        assert_eq!(format_idle_timeout(secs(900)), "No output for 15 min, stage cancelled by idle timeout");
    }

    #[tokio::test]
    async fn idle_watch_wait_fires_and_is_cancel_safe() {
        let mut w = IdleWatch::new(Some(Duration::from_millis(60)), secs(600), None);
        // Dropped before the deadline: state is untouched.
        assert!(tokio::time::timeout(Duration::from_millis(20), w.wait()).await.is_err());
        assert_eq!(w.notices, 0);
        let a = tokio::time::timeout(Duration::from_secs(5), w.wait()).await.unwrap();
        assert!(matches!(a, IdleAction::Notice(_)));
        assert_eq!(w.notices, 1);
        // Next notice is 10 minutes away: nothing fires now.
        assert!(tokio::time::timeout(Duration::from_millis(100), w.wait()).await.is_err());
        // Paused watches never fire.
        let mut p = IdleWatch::new(Some(Duration::from_millis(10)), secs(600), None);
        p.pause(true);
        assert!(tokio::time::timeout(Duration::from_millis(100), p.wait()).await.is_err());
    }

    // ---- PidGuard / pump_stdout (real short-lived children) ----

    fn long_child() -> tokio::process::Child {
        #[cfg(windows)]
        let mut c = tokio::process::Command::new("ping");
        #[cfg(windows)]
        c.args(["-n", "60", "127.0.0.1"]);
        #[cfg(not(windows))]
        let mut c = tokio::process::Command::new("sleep");
        #[cfg(not(windows))]
        c.arg("60");
        c.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        c.creation_flags(0x0800_0000);
        c.spawn().expect("spawn long-running test child")
    }

    fn quick_child() -> tokio::process::Child {
        #[cfg(windows)]
        let mut c = tokio::process::Command::new("cmd");
        #[cfg(windows)]
        c.args(["/C", "exit", "0"]);
        #[cfg(not(windows))]
        let mut c = tokio::process::Command::new("true");
        c.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        c.creation_flags(0x0800_0000);
        c.spawn().expect("spawn quick test child")
    }

    #[tokio::test]
    async fn pid_guard_unregisters_and_kills_when_dropped_armed() {
        let pool = Arc::new(pool::BackendPool::new());
        let mut child = long_child();
        let pid = child.id().unwrap();
        let guard = PidGuard::new(Some(pool.clone()), Some(pid));
        assert!(pool.is_pid_registered(pid));
        drop(guard);
        assert!(!pool.is_pid_registered(pid));
        // The armed drop tree-killed the process.
        let st = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
        assert!(st.is_ok(), "armed PidGuard drop must kill the child");
    }

    #[tokio::test]
    async fn pid_guard_disarm_unregisters_without_killing() {
        let pool = Arc::new(pool::BackendPool::new());
        let mut child = long_child();
        let pid = child.id().unwrap();
        let mut guard = PidGuard::new(Some(pool.clone()), Some(pid));
        assert!(pool.is_pid_registered(pid));
        guard.disarm();
        assert!(!pool.is_pid_registered(pid));
        drop(guard);
        assert!(matches!(child.try_wait(), Ok(None)), "disarmed guard must not kill");
        kill_process_tree(&mut child).await;
    }

    fn pump_fixture() -> (
        tokio::io::DuplexStream,
        LossyLines<tokio::io::BufReader<tokio::io::DuplexStream>>,
        watch::Sender<bool>,
        watch::Receiver<bool>,
    ) {
        let (w, r) = tokio::io::duplex(4096);
        let (ctx, crx) = watch::channel(false);
        (w, LossyLines::new(tokio::io::BufReader::new(r)), ctx, crx)
    }

    #[tokio::test]
    async fn pump_returns_exited_when_child_exits_but_stdout_stays_open() {
        use tokio::io::AsyncWriteExt;
        let (mut w, mut lines, _ctx, mut crx) = pump_fixture();
        let mut child = quick_child();
        w.write_all(b"one\ntwo\n").await.unwrap();
        let mut idle = IdleWatch::new(None, IDLE_NOTICE_REPEAT, None);
        let mut got = Vec::new();
        let started = std::time::Instant::now();
        // `w` stays open: this is the "grandchild keeps stdout" situation.
        let end = tokio::time::timeout(
            Duration::from_secs(10),
            pump_stdout(&mut child, &mut lines, &mut crx, &mut idle, |l| got.push(l), |_| {}),
        )
        .await
        .expect("pump must not hang")
        .unwrap();
        assert!(matches!(end, PumpEnd::Exited(st) if st.success()), "{end:?}");
        assert!(started.elapsed() >= Duration::from_millis(700), "drain window honoured");
        assert_eq!(got, vec!["one".to_string(), "two".to_string()]);
        drop(w);
    }

    #[tokio::test]
    async fn pump_returns_eof_cancelled_and_idle() {
        use tokio::io::AsyncWriteExt;
        // EOF while the child is still running.
        let (mut w, mut lines, _ctx, mut crx) = pump_fixture();
        let mut child = long_child();
        let mut idle = IdleWatch::new(None, IDLE_NOTICE_REPEAT, None);
        w.write_all(b"tail-without-newline").await.unwrap();
        drop(w);
        let mut got = Vec::new();
        let end = pump_stdout(&mut child, &mut lines, &mut crx, &mut idle, |l| got.push(l), |_| {})
            .await
            .unwrap();
        assert!(matches!(end, PumpEnd::Eof), "{end:?}");
        assert_eq!(got, vec!["tail-without-newline".to_string()]);

        // Cancellation.
        let (_w, mut lines, ctx, mut crx) = pump_fixture();
        let mut idle = IdleWatch::new(None, IDLE_NOTICE_REPEAT, None);
        let cancel = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            ctx.send(true).unwrap();
            ctx
        });
        let end = tokio::time::timeout(
            Duration::from_secs(5),
            pump_stdout(&mut child, &mut lines, &mut crx, &mut idle, |_| {}, |_| {}),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(end, PumpEnd::Cancelled), "{end:?}");
        let _ = cancel.await;

        // Hard idle timeout, with a notice first.
        let (_w, mut lines, _ctx, mut crx) = pump_fixture();
        let mut idle = IdleWatch::new(
            Some(Duration::from_millis(30)),
            IDLE_NOTICE_REPEAT,
            Some(Duration::from_millis(150)),
        );
        let mut notices = 0;
        let end = tokio::time::timeout(
            Duration::from_secs(5),
            pump_stdout(&mut child, &mut lines, &mut crx, &mut idle, |_| {}, |_| notices += 1),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(matches!(end, PumpEnd::Idle(d) if d >= Duration::from_millis(150)), "{end:?}");
        assert_eq!(notices, 1);
        kill_process_tree(&mut child).await;
    }

    #[test]
    fn truncate_for_approval_behaviour() {
        assert_eq!(truncate_for_approval("abc", 3), "abc");
        assert_eq!(truncate_for_approval("abcd", 3), "abc\n[truncated 1 chars]");
        let s = "é".repeat(10);
        assert_eq!(truncate_for_approval(&s, 4), format!("{}\n[truncated 6 chars]", "é".repeat(4)));
        assert_eq!(truncate_for_approval("", 0), "");
    }

    #[test]
    fn routes_claude_via_native_cli_while_keeping_pi_for_openai() {
        let detected = crate::config::DetectedClis {
            pi: Some("pi".into()),
            claude: Some("claude".into()),
            codex: Some("codex".into()),
            gemini: Some("agy".into()),
            grok: None,
        };
        let mut cfg = MuConfig::default_with_detected(&detected);
        let claude_node = AgentNode::default_chain().remove(0);
        assert!(routes_claude_via_native_cli(&claude_node, &cfg));
        assert!(!uses_pi_extension(&claude_node, &cfg));

        let mut openai_node = claude_node.clone();
        openai_node.model = crate::model::ModelSpec::gpt_6_2_sol();
        assert!(!routes_claude_via_native_cli(&openai_node, &cfg));
        assert!(uses_pi_extension(&openai_node, &cfg));

        cfg.providers.claude_use_native_cli = false;
        assert!(uses_pi_extension(&claude_node, &cfg));
    }

    #[test]
    fn ultra_route_uses_pi_extension_only_under_the_pi_engine() {
        let detected = crate::config::DetectedClis {
            pi: Some("pi".into()),
            claude: Some("claude".into()),
            codex: Some("codex".into()),
            gemini: Some("agy".into()),
            grok: None,
        };
        let mut cfg = MuConfig::default_with_detected(&detected);
        cfg.providers.gemini_route = crate::config::GeminiRoute::PiGoogleAiUltra;
        let mut g = AgentNode::default_chain().remove(0);
        g.model = crate::model::ModelSpec::gpt_6_2_sol();
        g.model.provider = crate::model::Provider::Google;
        cfg.providers.engine = crate::config::HarnessEngine::PiTokenEfficient;
        assert!(uses_pi_extension(&g, &cfg));
        cfg.providers.engine = crate::config::HarnessEngine::NativeClis;
        assert!(!uses_pi_extension(&g, &cfg));
    }

    #[test]
    fn resolves_npm_cmd_shim_to_node_and_js() {
        let dir = std::env::temp_dir().join(format!("mu-shim-test-{}", uuid::Uuid::new_v4()));
        let js_dir = dir.join("node_modules").join("demo");
        std::fs::create_dir_all(&js_dir).unwrap();
        let js_file = js_dir.join("cli.js");
        std::fs::write(&js_file, "console.log('ok');").unwrap();
        let cmd_file = dir.join("demo.cmd");
        std::fs::write(
            &cmd_file,
            "@ECHO off\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\node_modules\\demo\\cli.js\" %*\r\n",
        )
        .unwrap();

        let resolved = resolve_npm_cmd_shim(&cmd_file).expect("should resolve npm shim");
        assert_eq!(resolved.0, PathBuf::from("node"));
        assert_eq!(resolved.1, js_file);
        assert!(resolved.2.is_none());

        // Also resolve shims using "%~dp0script.js" (no trailing backslash, e.g. pi.cmd)
        // AND unwrap managed pi-launcher.js directly to releases/<ver>/.../cli.js!
        let agent_dir = dir.join("pi-agent");
        let bin_dir = agent_dir.join("bin");
        let rel_pkg = agent_dir
            .join("install")
            .join("releases")
            .join("0.99.1")
            .join("node_modules")
            .join("@earendil-works")
            .join("pi-coding-agent");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(rel_pkg.join("dist")).unwrap();
        std::fs::write(agent_dir.join("install").join("current-version"), "0.99.1\n").unwrap();
        std::fs::write(
            rel_pkg.join("package.json"),
            r#"{"name":"@earendil-works/pi-coding-agent","bin":{"pi":"dist/cli.js"}}"#,
        )
        .unwrap();
        let expected_cli = rel_pkg.join("dist").join("cli.js");
        std::fs::write(&expected_cli, "console.log('pi');").unwrap();
        std::fs::write(bin_dir.join("pi-launcher.js"), "// launcher").unwrap();
        let pi_cmd = bin_dir.join("pi.cmd");
        std::fs::write(&pi_cmd, "@ECHO off\r\nnode \"%~dp0pi-launcher.js\" %*\r\n").unwrap();

        let pi_resolved = resolve_npm_cmd_shim(&pi_cmd).expect("should resolve pi.cmd directly to cli.js");
        assert_eq!(pi_resolved.0, PathBuf::from("node"));
        assert_eq!(pi_resolved.1, expected_cli);
        assert_eq!(
            pi_resolved.2,
            Some(("PI_MANAGED_INSTALL_ROOT", agent_dir.join("install")))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn resolves_bare_name_cmd_shim_from_path_without_cwd_override() {
        let dir = std::env::temp_dir().join(format!("mu-bare-shim-test-{}", uuid::Uuid::new_v4()));
        let js_dir = dir.join("node_modules").join("demo");
        std::fs::create_dir_all(&js_dir).unwrap();
        let js_file = js_dir.join("cli.js");
        std::fs::write(&js_file, "console.log('ok');").unwrap();
        let cmd_file = dir.join("demo.cmd");
        std::fs::write(
            &cmd_file,
            "@ECHO off\r\nnode \"%dp0%\\node_modules\\demo\\cli.js\" %*\r\n",
        )
        .unwrap();

        let resolved = resolve_bare_cli_in_path("demo", Some(dir.as_os_str()))
            .expect("should resolve bare name from provided PATH");
        assert_eq!(resolved, cmd_file);

        let shim = resolve_npm_cmd_shim(&resolved).expect("should unwrap resolved .cmd shim");
        assert_eq!(shim.0, PathBuf::from("node"));
        assert_eq!(shim.1, js_file);
        assert!(shim.2.is_none());

        // Explicit paths and names with extensions bypass bare-name PATH lookup.
        assert!(resolve_bare_cli_in_path("demo.cmd", Some(dir.as_os_str())).is_none());
        assert!(
            resolve_bare_cli_in_path(&cmd_file.to_string_lossy(), Some(dir.as_os_str())).is_none()
        );

        // A saved path that no longer exists falls back to the bare name on PATH; a live one is kept.
        let stale = r"C:\mu-gone-prefix\nodejs\demo.cmd";
        assert_eq!(resolve_stale_cli_path(stale, Some(dir.as_os_str())), Some(cmd_file.clone()));
        assert!(resolve_stale_cli_path(&cmd_file.to_string_lossy(), Some(dir.as_os_str())).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Splits a user-typed flag string like `--model "my model" --x 'a b'` into arguments.
/// Double and single quotes group; a backslash escapes a quote (or backslash) inside or outside
/// quotes; any other backslash is kept (Windows paths).
/// What `bin --help` prints, asked once per binary path per app run (no model request).
/// `None` when it could not be asked (spawn failure or hang); that is not remembered.
pub(crate) async fn cli_help(bin: &str) -> Option<String> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(known) = cache.lock().ok().and_then(|c| c.get(bin).cloned()) {
        return Some(known);
    }
    let mut cmd = build_cli_command(bin);
    cmd.arg("--help")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output()).await.ok()?.ok()?;
    let help = String::from_utf8_lossy(&out.stdout).into_owned();
    if let Ok(mut c) = cache.lock() {
        c.insert(bin.to_string(), help.clone());
    }
    Some(help)
}

pub fn split_cli_flags(s: &str) -> Vec<String> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    let (mut quote, mut has_tok) = (None::<char>, false);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if matches!(it.peek(), Some('"' | '\'' | '\\')) => cur.push(it.next().unwrap()),
            '"' | '\'' if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                has_tok = true;
            }
            c if c.is_whitespace() && quote.is_none() => {
                if has_tok || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has_tok = false;
                }
            }
            c => cur.push(c),
        }
    }
    if has_tok || !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod split_cli_flags_tests {
    use super::split_cli_flags;

    #[test]
    fn splits_with_quotes_and_escapes() {
        assert_eq!(split_cli_flags("--a  --b=1"), ["--a", "--b=1"]);
        assert_eq!(split_cli_flags(r#"--m "my model" --x 'a b' ''"#), ["--m", "my model", "--x", "a b", ""]);
        assert_eq!(split_cli_flags(r#"--s "say \"hi\"" C:\dir"#), ["--s", r#"say "hi""#, r"C:\dir"]);
        assert!(split_cli_flags("   ").is_empty());
    }
}
