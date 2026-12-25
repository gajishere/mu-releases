use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use tokio::io::BufReader;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};

use crate::backend::{LossyLines, StderrDrain, kill_pid_tree_sync, kill_process_tree};

const MAX_STDERR_LINES: usize = 64;
pub const MAX_IDLE_AGY_WORKERS: usize = 3;
/// Conversations whose Claude stays open between messages (100 to 300 MB each); the oldest goes first.
const MAX_IDLE_CLAUDE_LEADS: usize = 3;

/// Pushes `item`, first evicting (and returning) the oldest entry when `v` is already at `cap`.
fn push_bounded<T>(v: &mut Vec<T>, item: T, cap: usize) -> Option<T> {
    let evicted = if !v.is_empty() && v.len() >= cap {
        Some(v.remove(0))
    } else {
        None
    };
    v.push(item);
    evicted
}

/// Bounded line ring-buffer reader for a persistent subprocess's stderr pipe.
/// Unlike `read_to_end`, this never blocks teardown or leaks memory while a process stays warm.
pub struct BoundedStderr {
    lines: Arc<StdMutex<VecDeque<String>>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl BoundedStderr {
    pub fn spawn(stderr: Option<ChildStderr>) -> Self {
        let lines: Arc<StdMutex<VecDeque<String>>> =
            Arc::new(StdMutex::new(VecDeque::with_capacity(MAX_STDERR_LINES)));
        let lines_bg = lines.clone();
        let task = stderr.map(|err| {
            tokio::spawn(async move {
                let mut reader = LossyLines::new(BufReader::new(err));
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(mut guard) = lines_bg.lock() {
                        if guard.len() >= MAX_STDERR_LINES {
                            guard.pop_front();
                        }
                        guard.push_back(trimmed.chars().take(400).collect());
                    }
                }
            })
        });
        Self { lines, task }
    }

    pub fn snapshot(&self) -> String {
        let Ok(guard) = self.lines.lock() else {
            return String::new();
        };
        let joined = guard.iter().cloned().collect::<Vec<_>>().join("\n");
        if joined.chars().count() > 1400 {
            joined
                .chars()
                .rev()
                .take(1400)
                .collect::<String>()
                .chars()
                .rev()
                .collect()
        } else {
            joined
        }
    }
}

impl Drop for BoundedStderr {
    fn drop(&mut self) {
        if let Some(h) = self.task.take() {
            h.abort();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyLeadKey {
    /// A lead started with Mu's computer-use server keeps it for its whole session.
    pub computer_use: bool,
    pub bin: String,
    pub working_dir: PathBuf,
    pub sandbox_flag: bool,
    pub bypass_flag: bool,
    pub extra_flags: String,
}

pub struct AgyLeadHandle {
    pub child: Child,
    pub pid: Option<u32>,
    pub stdin: ChildStdin,
    pub stdout: BufReader<ChildStdout>,
    pub stderr: BoundedStderr,
    pub acp_session_id: String,
    pub active_model: String,
    pub active_mode: String,
    pub next_id: u64,
    pub last_used_tokens: Option<u64>,
    pub last_used_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgyWorkerKey {
    pub bin: String,
    pub sandbox_flag: bool,
    pub bypass_flag: bool,
    pub extra_flags: String,
}

/// Reusable warm `agy acp --stdio` server for ephemeral workers & AutoOnDiff reviewers.
/// Always spawned with a neutral `current_dir` (`scratch_working_dir`) so Windows never locks
/// temp git worktree directories after `session/close`.
pub struct AgyWorkerHandle {
    pub child: Child,
    pub pid: Option<u32>,
    pub stdin: ChildStdin,
    pub stdout: BufReader<ChildStdout>,
    pub stderr: BoundedStderr,
    pub next_id: u64,
    pub last_used_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PiLeadKey {
    pub bin: String,
    pub working_dir: PathBuf,
    pub read_only: bool,
    pub no_context_files: bool,
    pub ultracode: bool,
    pub bridge_cfg_hash: u64,
    pub extra_flags: String,
}

pub struct PiLeadHandle {
    pub child: Child,
    pub pid: Option<u32>,
    pub stdin: ChildStdin,
    pub stdout: BufReader<ChildStdout>,
    pub stderr: BoundedStderr,
    pub pi_session_id: Option<String>,
    pub active_provider: String,
    pub active_model: String,
    pub active_thinking: String,
    pub working_dir: PathBuf,
    pub next_req_id: u64,
    pub last_used_at: Instant,
}

/// A Claude Code process that takes one message after another
/// (`claude -p --input-format stream-json`), so only a conversation's first one waits for its start.
pub struct ClaudeLead {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub lines: LossyLines<BufReader<ChildStdout>>,
    pub stderr: StderrDrain,
    pub hook: Option<super::claude_hook::HookServer>,
    /// Stable computer-use gate token held across warm-up, draft promotion, and turns.
    pub cu_token: Option<String>,
    /// Conversation it holds; empty until it has answered once.
    pub conversation: String,
    /// Everything it was started with (`claude::launch_key`).
    pub key: u64,
    pub last_used_at: Instant,
}

#[derive(Default)]
struct PoolState {
    claude_leads: HashMap<String, ClaudeLead>,
    /// Sessions whose Claude is being started or is working: nothing else may start one for them.
    claude_busy: HashSet<String>,
    /// In-flight warm-ups: a real turn that arrives before `warm_claude` finishes awaits this
    /// watch channel instead of giving up and spawning a duplicate cold process.
    claude_warming: HashMap<String, (tokio::sync::watch::Sender<bool>, tokio::sync::watch::Receiver<bool>)>,
    /// Draft-to-promoted session renames that occurred while a warm-up was still in flight.
    claude_renames: HashMap<String, String>,
    generations: HashMap<String, u64>,
    agy_leads: HashMap<String, (AgyLeadKey, AgyLeadHandle)>,
    agy_workers: Vec<(AgyWorkerKey, AgyWorkerHandle)>,
    pi_leads: HashMap<String, (PiLeadKey, PiLeadHandle)>,
}

/// Manages persistent warm Lead backend processes (`agy acp --stdio` and `pi --mode rpc`) and
/// bounded warm `agy acp` workers across turns and `mu_delegate` waves, with single-lock atomic
/// generation-guarded eviction and clean parallel Windows shutdown.
pub struct BackendPool {
    shutting_down: AtomicBool,
    live_pids: Arc<StdMutex<HashSet<u32>>>,
    state: StdMutex<PoolState>,
}

impl Default for BackendPool {
    fn default() -> Self {
        Self::new()
    }
}

impl BackendPool {
    pub fn new() -> Self {
        Self {
            shutting_down: AtomicBool::new(false),
            live_pids: Arc::new(StdMutex::new(HashSet::new())),
            state: StdMutex::new(PoolState::default()),
        }
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    pub fn register_pid(&self, pid: Option<u32>) {
        if let Some(pid) = pid {
            super::leash::hold(pid);
            if let Ok(mut guard) = self.live_pids.lock() {
                guard.insert(pid);
            }
        }
    }

    pub fn unregister_pid(&self, pid: Option<u32>) {
        if let Some(pid) = pid {
            if let Ok(mut guard) = self.live_pids.lock() {
                guard.remove(&pid);
            }
        }
    }

    #[cfg(test)]
    pub fn is_pid_registered(&self, pid: u32) -> bool {
        self.live_pids.lock().map(|g| g.contains(&pid)).unwrap_or(false)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn current_generation(&self, session_id: &str) -> u64 {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.generations.get(session_id).copied())
            .unwrap_or(0)
    }

    fn spawn_kill_agy(&self, mut handle: AgyLeadHandle) {
        let pids = self.live_pids.clone();
        let pid = handle.pid;
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                drop(handle.stdin);
                let _ = tokio::time::timeout(Duration::from_millis(800), handle.child.wait()).await;
                kill_process_tree(&mut handle.child).await;
                if let Some(p) = pid {
                    if let Ok(mut g) = pids.lock() {
                        g.remove(&p);
                    }
                }
            });
        } else {
            drop(handle.stdin);
            if let Some(p) = pid {
                kill_pid_tree_sync(p);
                self.unregister_pid(Some(p));
            }
        }
    }

    fn spawn_kill_agy_worker(&self, mut handle: AgyWorkerHandle) {
        let pids = self.live_pids.clone();
        let pid = handle.pid;
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                drop(handle.stdin);
                let _ = tokio::time::timeout(Duration::from_millis(800), handle.child.wait()).await;
                kill_process_tree(&mut handle.child).await;
                if let Some(p) = pid {
                    if let Ok(mut g) = pids.lock() {
                        g.remove(&p);
                    }
                }
            });
        } else {
            drop(handle.stdin);
            if let Some(p) = pid {
                kill_pid_tree_sync(p);
                self.unregister_pid(Some(p));
            }
        }
    }

    fn spawn_kill_pi(&self, mut handle: PiLeadHandle) {
        let pids = self.live_pids.clone();
        let pid = handle.pid;
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                drop(handle.stdin);
                let _ = tokio::time::timeout(Duration::from_millis(800), handle.child.wait()).await;
                kill_process_tree(&mut handle.child).await;
                if let Some(p) = pid {
                    if let Ok(mut g) = pids.lock() {
                        g.remove(&p);
                    }
                }
            });
        } else {
            drop(handle.stdin);
            if let Some(p) = pid {
                kill_pid_tree_sync(p);
                self.unregister_pid(Some(p));
            }
        }
    }

    fn end_claude(&self, mut lead: ClaudeLead) {
        let pid = lead.child.id();
        let pids = self.live_pids.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                // Closing its input is how it is asked to leave; its own exit hooks take a moment.
                drop(lead.stdin.take());
                let _ = tokio::time::timeout(Duration::from_secs(5), lead.child.wait()).await;
                kill_process_tree(&mut lead.child).await;
                if let (Some(p), Ok(mut g)) = (pid, pids.lock()) {
                    g.remove(&p);
                }
            });
        } else if let Some(p) = pid {
            kill_pid_tree_sync(p);
            self.unregister_pid(Some(p));
        }
    }

    /// Reserves `session_id` for a background warm-up. Returns `None` if a warm process is already
    /// parked, a turn/warm-up is already active, or the pool is shutting down.
    pub fn try_take_claude_for_warm(&self, session_id: &str) -> Option<u64> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_shutting_down()
            || st.claude_leads.contains_key(session_id)
            || !st.claude_busy.insert(session_id.to_string())
        {
            return None;
        }
        let pair = tokio::sync::watch::channel(false);
        st.claude_warming.insert(session_id.to_string(), pair);
        Some(st.generations.get(session_id).copied().unwrap_or(0))
    }

    /// Reserves `session_id` for a real turn and hands over the waiting process if present.
    /// If a background warm-up is still spawning for this session, awaits it briefly so the turn
    /// reuses the warm process instead of spawning a second cold one.
    pub async fn take_claude_for_turn(&self, session_id: &str) -> Option<(u64, Option<ClaudeLead>)> {
        for _ in 0..2 {
            let wait_rx = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if self.is_shutting_down() {
                    return None;
                }
                if !st.claude_warming.contains_key(session_id)
                    && st.claude_busy.insert(session_id.to_string())
                {
                    let generation = st.generations.get(session_id).copied().unwrap_or(0);
                    let mut lead = st.claude_leads.remove(session_id);
                    drop(st);
                    if let Some(gone) = lead.take_if(|l| !matches!(l.child.try_wait(), Ok(None))) {
                        self.end_claude(gone);
                    }
                    return Some((generation, lead));
                }
                st.claude_warming.get(session_id).map(|(_, rx)| rx.clone())
            };
            let Some(mut rx) = wait_rx else {
                return None;
            };
            if *rx.borrow() {
                continue;
            }
            let _ = tokio::time::timeout(Duration::from_secs(5), rx.changed()).await;
        }
        None
    }

    /// Reserves `session_id` for one Claude start or turn and hands over the process waiting for it.
    /// `None` when it is already reserved. Undo with `free_claude` or `park_claude`.
    #[allow(dead_code)]
    pub fn take_claude(&self, session_id: &str) -> Option<(u64, Option<ClaudeLead>)> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_shutting_down() || !st.claude_busy.insert(session_id.to_string()) {
            return None;
        }
        let generation = st.generations.get(session_id).copied().unwrap_or(0);
        let mut lead = st.claude_leads.remove(session_id);
        drop(st);
        if let Some(gone) = lead.take_if(|l| !matches!(l.child.try_wait(), Ok(None))) {
            self.end_claude(gone);
        }
        Some((generation, lead))
    }

    pub fn free_claude(&self, session_id: &str) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.claude_busy.remove(session_id);
        if let Some((tx, _)) = st.claude_warming.remove(session_id) {
            let _ = tx.send(true);
        }
        if let Some(renamed_to) = st.claude_renames.remove(session_id) {
            if let Some((tx, _)) = st.claude_warming.remove(&renamed_to) {
                let _ = tx.send(true);
            }
        }
    }

    /// Ends a process that no longer fits its session.
    pub fn drop_claude(&self, lead: ClaudeLead) {
        self.end_claude(lead);
    }

    /// Keeps `lead` open for the session's next message, unless the session was reset meanwhile.
    pub fn park_claude(&self, session_id: &str, generation: u64, mut lead: ClaudeLead) {
        lead.last_used_at = Instant::now();
        self.register_pid(lead.child.id());
        let mut ended = Vec::new();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let target_id = st
                .claude_renames
                .get(session_id)
                .cloned()
                .unwrap_or_else(|| session_id.to_string());
            let current = st.generations.get(&target_id).copied().unwrap_or(0);
            if self.is_shutting_down() || (target_id == session_id && current != generation) {
                ended.push(lead);
            } else {
                ended.extend(st.claude_leads.insert(target_id, lead));
                if st.claude_leads.len() > MAX_IDLE_CLAUDE_LEADS {
                    let oldest = st.claude_leads.iter().min_by_key(|(_, l)| l.last_used_at).map(|(k, _)| k.clone());
                    ended.extend(oldest.and_then(|k| st.claude_leads.remove(&k)));
                }
            }
        }
        for l in ended {
            self.end_claude(l);
        }
    }

    /// A draft became a session with an id of its own.
    pub fn rename_claude(&self, from: &str, to: &str) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = st.claude_leads.remove(from) {
            st.claude_leads.insert(to.to_string(), l);
        }
        if let Some((tx, rx)) = st.claude_warming.get(from).cloned() {
            st.claude_renames.insert(from.to_string(), to.to_string());
            st.claude_warming.insert(to.to_string(), (tx, rx));
        }
    }

    /// Atomically takes a parked `AgyLeadHandle` for `session_id` if its key & expected conversation ID
    /// match and the process is still alive. Returns `(checkout_generation, Option<AgyLeadHandle>)`.
    pub fn checkout_agy_lead(
        &self,
        session_id: &str,
        key: &AgyLeadKey,
        expected_cid: Option<&str>,
    ) -> (u64, Option<AgyLeadHandle>) {
        let (gen_now, popped) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let gen_now = st.generations.get(session_id).copied().unwrap_or(0);
            if self.is_shutting_down() {
                return (gen_now, None);
            }
            (gen_now, st.agy_leads.remove(session_id))
        };
        let Some((parked_key, mut handle)) = popped else {
            return (gen_now, None);
        };

        let alive = matches!(handle.child.try_wait(), Ok(None));
        let cid_matches = match expected_cid {
            Some(cid) if !cid.is_empty() => handle.acp_session_id == cid,
            _ => false,
        };
        if alive && &parked_key == key && cid_matches {
            (gen_now, Some(handle))
        } else {
            if !alive {
                self.unregister_pid(handle.pid);
            } else {
                self.spawn_kill_agy(handle);
            }
            (gen_now, None)
        }
    }

    /// Atomically parks a warm `AgyLeadHandle` back into the pool iff neither shutdown nor
    /// `evict_session` invalidated `checkout_gen` (checked under the same lock as insertion).
    pub fn checkin_agy_lead(
        &self,
        session_id: &str,
        checkout_gen: u64,
        key: AgyLeadKey,
        mut handle: AgyLeadHandle,
    ) {
        handle.last_used_at = Instant::now();
        let alive = matches!(handle.child.try_wait(), Ok(None));
        if !alive {
            self.unregister_pid(handle.pid);
            return;
        }
        let to_kill = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let cur_gen = st.generations.get(session_id).copied().unwrap_or(0);
            if self.is_shutting_down() || cur_gen != checkout_gen {
                Some(handle)
            } else {
                st.agy_leads
                    .insert(session_id.to_string(), (key, handle))
                    .map(|(_, old)| old)
            }
        };
        if let Some(old) = to_kill {
            self.spawn_kill_agy(old);
        }
    }

    /// Checks out a parked warm `agy acp --stdio` worker matching `key`, pruning any exited handles.
    pub fn checkout_agy_worker(&self, key: &AgyWorkerKey) -> Option<AgyWorkerHandle> {
        let mut dead_pids = Vec::new();
        let mut found = None;
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if self.is_shutting_down() {
                return None;
            }
            let mut i = st.agy_workers.len();
            while i > 0 {
                i -= 1;
                let alive = matches!(st.agy_workers[i].1.child.try_wait(), Ok(None));
                if !alive {
                    let (_, h) = st.agy_workers.remove(i);
                    dead_pids.push(h.pid);
                    continue;
                }
                if &st.agy_workers[i].0 == key {
                    let (_, h) = st.agy_workers.remove(i);
                    found = Some(h);
                    break;
                }
            }
        }
        for pid in dead_pids {
            self.unregister_pid(pid);
        }
        found
    }

    /// Atomically parks an initialized `agy acp --stdio` worker back into the bounded idle pool
    /// (`MAX_IDLE_AGY_WORKERS`) after `session/close` succeeded, or cleanly tears it down.
    pub fn checkin_agy_worker(&self, key: AgyWorkerKey, mut handle: AgyWorkerHandle) {
        handle.last_used_at = Instant::now();
        let alive = matches!(handle.child.try_wait(), Ok(None));
        if !alive {
            self.unregister_pid(handle.pid);
            return;
        }
        let overflow = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if self.is_shutting_down() {
                Some(handle)
            } else {
                push_bounded(&mut st.agy_workers, (key, handle), MAX_IDLE_AGY_WORKERS)
                    .map(|(_, evicted)| evicted)
            }
        };
        if let Some(old) = overflow {
            self.spawn_kill_agy_worker(old);
        }
    }

    /// Atomically takes a parked `PiLeadHandle` for `session_id` if its key & expected session ID
    /// match and the process is still alive. Returns `(checkout_generation, Option<PiLeadHandle>)`.
    pub fn checkout_pi_lead(
        &self,
        session_id: &str,
        key: &PiLeadKey,
        expected_sid: Option<&str>,
    ) -> (u64, Option<PiLeadHandle>) {
        let (gen_now, popped) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let gen_now = st.generations.get(session_id).copied().unwrap_or(0);
            if self.is_shutting_down() {
                return (gen_now, None);
            }
            (gen_now, st.pi_leads.remove(session_id))
        };
        let Some((parked_key, mut handle)) = popped else {
            return (gen_now, None);
        };

        let alive = matches!(handle.child.try_wait(), Ok(None));
        let sid_matches = match expected_sid {
            Some(sid) if !sid.is_empty() => handle.pi_session_id.as_deref() == Some(sid),
            _ => false,
        };
        if alive && &parked_key == key && sid_matches {
            (gen_now, Some(handle))
        } else {
            if !alive {
                self.unregister_pid(handle.pid);
            } else {
                self.spawn_kill_pi(handle);
            }
            (gen_now, None)
        }
    }

    /// Atomically parks a warm `PiLeadHandle` back into the pool iff neither shutdown nor
    /// `evict_session` invalidated `checkout_gen` (checked under the same lock as insertion).
    pub fn checkin_pi_lead(
        &self,
        session_id: &str,
        checkout_gen: u64,
        key: PiLeadKey,
        mut handle: PiLeadHandle,
    ) {
        handle.last_used_at = Instant::now();
        let alive = matches!(handle.child.try_wait(), Ok(None));
        if !alive {
            self.unregister_pid(handle.pid);
            return;
        }
        let to_kill = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let cur_gen = st.generations.get(session_id).copied().unwrap_or(0);
            if self.is_shutting_down() || cur_gen != checkout_gen {
                Some(handle)
            } else {
                st.pi_leads
                    .insert(session_id.to_string(), (key, handle))
                    .map(|(_, old)| old)
            }
        };
        if let Some(old) = to_kill {
            self.spawn_kill_pi(old);
        }
    }

    /// Atomically bumps the session generation and removes any parked persistent processes for
    /// `session_id`. Any in-flight checkout will see the bumped generation under the same lock
    /// on checkin and self-destruct cleanly.
    pub fn evict_session(&self, session_id: &str) {
        let (agy, pi, claude) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let next = st
                .generations
                .get(session_id)
                .copied()
                .unwrap_or(0)
                .saturating_add(1);
            st.generations.insert(session_id.to_string(), next);
            (
                st.agy_leads.remove(session_id).map(|(_, h)| h),
                st.pi_leads.remove(session_id).map(|(_, h)| h),
                st.claude_leads.remove(session_id),
            )
        };
        if let Some(l) = claude {
            self.end_claude(l);
        }
        if let Some(h) = agy {
            self.spawn_kill_agy(h);
        }
        if let Some(h) = pi {
            self.spawn_kill_pi(h);
        }
    }

    /// Evicts parked handles that have been idle longer than `max_idle` (120s max for workers).
    pub fn evict_idle(&self, max_idle: Duration) {
        let now = Instant::now();
        let worker_max_idle = max_idle.min(Duration::from_secs(120));
        let (stale_agy, stale_workers, stale_pi, stale_claude) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let expired_claude: Vec<String> = st
                .claude_leads
                .iter()
                .filter(|(_, l)| now.duration_since(l.last_used_at) >= max_idle)
                .map(|(k, _)| k.clone())
                .collect();
            let stale_claude: Vec<ClaudeLead> =
                expired_claude.iter().filter_map(|k| st.claude_leads.remove(k)).collect();
            let mut stale_agy = Vec::new();
            let expired_agy: Vec<String> = st
                .agy_leads
                .iter()
                .filter(|(_, (_, h))| now.duration_since(h.last_used_at) >= max_idle)
                .map(|(k, _)| k.clone())
                .collect();
            for k in expired_agy {
                if let Some((_, h)) = st.agy_leads.remove(&k) {
                    stale_agy.push(h);
                }
            }

            let mut stale_workers = Vec::new();
            let mut i = 0;
            while i < st.agy_workers.len() {
                if now.duration_since(st.agy_workers[i].1.last_used_at) >= worker_max_idle {
                    stale_workers.push(st.agy_workers.remove(i).1);
                } else {
                    i += 1;
                }
            }

            let mut stale_pi = Vec::new();
            let expired_pi: Vec<String> = st
                .pi_leads
                .iter()
                .filter(|(_, (_, h))| now.duration_since(h.last_used_at) >= max_idle)
                .map(|(k, _)| k.clone())
                .collect();
            for k in expired_pi {
                if let Some((_, h)) = st.pi_leads.remove(&k) {
                    stale_pi.push(h);
                }
            }
            (stale_agy, stale_workers, stale_pi, stale_claude)
        };

        for l in stale_claude {
            self.end_claude(l);
        }
        for h in stale_agy {
            self.spawn_kill_agy(h);
        }
        for h in stale_workers {
            self.spawn_kill_agy_worker(h);
        }
        for h in stale_pi {
            self.spawn_kill_pi(h);
        }
    }

    /// Synchronously terminates every tracked backend process tree during app shutdown (`Drop for MuApp`).
    /// Sets `shutting_down` under the pool lock so no concurrent checkin can park new handles, prunes
    /// already-exited parked PIDs from `live_pids`, and kills remaining PID trees in parallel.
    pub fn close_all_sync(&self) {
        let mut pids_to_kill: HashSet<u32> = HashSet::new();
        let mut dead_pids: HashSet<u32> = HashSet::new();

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            self.shutting_down.store(true, Ordering::Release);
            for (_, (tx, _)) in st.claude_warming.drain() {
                let _ = tx.send(true);
            }
            st.claude_renames.clear();

            for (_, mut l) in st.claude_leads.drain() {
                if let Some(pid) = l.child.id() {
                    if matches!(l.child.try_wait(), Ok(None)) {
                        pids_to_kill.insert(pid);
                    } else {
                        dead_pids.insert(pid);
                    }
                }
            }

            for (_, (_, mut h)) in st.agy_leads.drain() {
                drop(h.stdin);
                if let Some(pid) = h.pid {
                    if matches!(h.child.try_wait(), Ok(None)) {
                        pids_to_kill.insert(pid);
                    } else {
                        dead_pids.insert(pid);
                    }
                }
            }
            for (_, mut h) in st.agy_workers.drain(..) {
                drop(h.stdin);
                if let Some(pid) = h.pid {
                    if matches!(h.child.try_wait(), Ok(None)) {
                        pids_to_kill.insert(pid);
                    } else {
                        dead_pids.insert(pid);
                    }
                }
            }
            for (_, (_, mut h)) in st.pi_leads.drain() {
                drop(h.stdin);
                if let Some(pid) = h.pid {
                    if matches!(h.child.try_wait(), Ok(None)) {
                        pids_to_kill.insert(pid);
                    } else {
                        dead_pids.insert(pid);
                    }
                }
            }
        }

        if let Ok(mut live) = self.live_pids.lock() {
            for pid in live.drain() {
                if !dead_pids.contains(&pid) {
                    pids_to_kill.insert(pid);
                }
            }
        }

        if pids_to_kill.is_empty() {
            return;
        }
        let threads: Vec<_> = pids_to_kill
            .into_iter()
            .map(|pid| std::thread::spawn(move || kill_pid_tree_sync(pid)))
            .collect();
        for t in threads {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_bounded_under_cap_keeps_all() {
        let mut v = vec![1];
        assert_eq!(push_bounded(&mut v, 2, 3), None);
        assert_eq!(v, vec![1, 2]);
    }

    #[test]
    fn push_bounded_at_cap_evicts_oldest() {
        let mut v = vec![1, 2];
        assert_eq!(push_bounded(&mut v, 3, 2), Some(1));
        assert_eq!(v, vec![2, 3]);
    }

    #[test]
    fn push_bounded_cap_three_keeps_newest_three() {
        let mut v = Vec::new();
        let evicted: Vec<_> = (1..=5).filter_map(|i| push_bounded(&mut v, i, 3)).collect();
        assert_eq!(evicted, vec![1, 2]);
        assert_eq!(v, vec![3, 4, 5]);
    }

    #[test]
    fn generation_bump_on_evict_invalidates_prior_checkout() {
        let pool = BackendPool::new();
        assert_eq!(pool.current_generation("s1"), 0);
        pool.evict_session("s1");
        assert_eq!(pool.current_generation("s1"), 1);
        pool.evict_session("s1");
        assert_eq!(pool.current_generation("s1"), 2);
        assert_eq!(pool.current_generation("s2"), 0);
    }

    #[test]
    fn shutdown_flag_blocks_future_checkouts() {
        let pool = BackendPool::new();
        assert!(!pool.is_shutting_down());
        pool.close_all_sync();
        assert!(pool.is_shutting_down());
        let key = AgyLeadKey {
            computer_use: false,
            bin: "agy".into(),
            working_dir: PathBuf::from("."),
            sandbox_flag: false,
            bypass_flag: false,
            extra_flags: String::new(),
        };
        let (_, handle) = pool.checkout_agy_lead("s1", &key, Some("cid-1"));
        assert!(handle.is_none());
    }

    #[test]
    fn pid_registry_prunes_cleanly() {
        let pool = BackendPool::new();
        pool.register_pid(Some(12345));
        pool.register_pid(Some(67890));
        assert_eq!(pool.live_pids.lock().unwrap().len(), 2);
        pool.unregister_pid(Some(12345));
        assert_eq!(pool.live_pids.lock().unwrap().len(), 1);
        assert!(pool.live_pids.lock().unwrap().contains(&67890));
    }

    #[tokio::test]
    async fn turn_awaits_in_flight_warm_and_survives_draft_rename() {
        let pool = Arc::new(BackendPool::new());
        // Case 1: warm-up in flight for `s1`; real turn awaits it instead of getting None.
        let _gen = pool.try_take_claude_for_warm("s1").expect("warm seat");
        assert!(pool.try_take_claude_for_warm("s1").is_none(), "second warm is skipped");
        let p2 = pool.clone();
        let turn_task = tokio::spawn(async move { p2.take_claude_for_turn("s1").await });
        tokio::time::sleep(Duration::from_millis(25)).await;
        pool.free_claude("s1");
        let got = tokio::time::timeout(Duration::from_millis(500), turn_task)
            .await
            .expect("turn should wake once warm finishes")
            .unwrap();
        assert!(got.is_some(), "turn should acquire seat after warm finishes");
        pool.free_claude("s1");

        // Case 2: draft promoted to `promoted-1` while warm-up is still in flight.
        let _gen = pool.try_take_claude_for_warm("draft").expect("draft warm seat");
        pool.rename_claude("draft", "promoted-1");
        let p3 = pool.clone();
        let promoted_turn = tokio::spawn(async move { p3.take_claude_for_turn("promoted-1").await });
        tokio::time::sleep(Duration::from_millis(25)).await;
        pool.free_claude("draft");
        let got2 = tokio::time::timeout(Duration::from_millis(500), promoted_turn)
            .await
            .expect("promoted turn should wake when draft warm finishes")
            .unwrap();
        assert!(got2.is_some(), "promoted turn should acquire seat cleanly");
        pool.free_claude("promoted-1");
    }
}
