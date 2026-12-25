//! Runs that outlive a restart: stopping them at a good moment, going on afterwards, and trying
//! again after a dropped connection, a crashed agent or a used-up limit.

use super::*;
use crate::model::{Interrupted, Provider, UnfinishedWorker};
use std::time::Instant;

/// How long a restart waits for a step that is still going before it cuts it off.
const STEP_LIMIT: Duration = Duration::from_secs(60);
/// Waits before each new try; there is one try per entry.
const RETRY_WAITS: [Duration; 3] = [Duration::from_secs(5), Duration::from_secs(30), Duration::from_secs(120)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Trouble {
    Connection,
    Crash,
}

/// How the note of a run that waits for a usage limit starts.
const LIMIT_NOTE: &str = "Paused for ";

enum Wait {
    For(Duration),
    /// A Unix time.
    Until(i64),
}

fn after_limit(note: &str) -> String {
    format!("{}, then continued.", note.split(". ").next().unwrap_or(note))
}

fn limit_owner(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "Claude's",
        Provider::OpenAI => "ChatGPT's",
        Provider::Google => "Gemini's",
        Provider::XAi => "Grok's",
    }
}

/// Whether trying again can help with this error. Anything not recognised is left to the user.
pub(super) fn trouble(message: &str) -> Option<Trouble> {
    let m = message.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    // Trying again never helps with these, whatever else the message says.
    if has(&[
        "usage limit", "hit your limit", "limit reached", "rate limit", "rate_limit", "quota", "429", "credit", "billing",
        "log in", "login", "logged in", "sign in", "signed in", "unauthorized", "401", "403", "api key", "permission",
        "not installed", "isn't installed", "not supported", "does not exist", "unknown model", "invalid model",
        "too long", "context window", "idle timeout", "certificate",
    ]) {
        return None;
    }
    if has(&[
        "connection", "network", "econnreset", "econnrefused", "etimedout", "enotfound", "eai_again", "fetch failed",
        "socket hang up", "stream disconnected", "error sending request", "dns", "timed out", "overloaded", "529",
        "502", "503", "504", "bad gateway", "service unavailable", "gateway timeout", "internal server error",
    ]) {
        return Some(Trouble::Connection);
    }
    has(&["exited with", "closed unexpectedly", "stopped without an answer", "stopped unexpectedly", "crashed"]).then_some(Trouble::Crash)
}

/// The service answered, but couldn't do its work; the user's own connection is fine.
fn server_side(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    ["overloaded", "529", "502", "503", "504", "bad gateway", "service unavailable", "gateway timeout", "internal server error"].iter().any(|w| m.contains(w))
}

pub(super) fn closing_notice(relaunch: bool) -> &'static str {
    if relaunch { "mu restarts after this step, then continues" } else { "mu closes after this step and continues when it opens again" }
}

fn host_of(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "api.anthropic.com:443",
        Provider::OpenAI => "chatgpt.com:443",
        Provider::Google => "www.googleapis.com:443",
        Provider::XAi => "api.x.ai:443",
    }
}

/// Behind a proxy the provider can't be reached directly, so only the wait counts there.
fn behind_proxy() -> bool {
    ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"].iter().any(|k| std::env::var_os(k).is_some())
}

async fn reachable(host: &str) -> bool {
    behind_proxy() || matches!(tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(host)).await, Ok(Ok(_)))
}

/// The workers that would be lost if mu went away now.
pub(super) fn unfinished(workers: &[ActiveWorkerSnapshot]) -> Vec<UnfinishedWorker> {
    workers
        .iter()
        .filter(|w| matches!(w.status, WorkerRunStatus::Queued | WorkerRunStatus::Running))
        .map(|w| UnfinishedWorker { role: w.role.clone(), task: w.task.clone(), folder: w.folder.clone() })
        .collect()
}

/// The prompt nobody had begun to answer when the run was cut off, `current` aside.
pub(super) fn unanswered<'a>(entries: &'a [FlightEntry], current: Option<&str>) -> Option<&'a str> {
    for e in entries.iter().rev() {
        match e {
            FlightEntry::Prompt { id, badge, .. } if Some(id.as_str()) == current || badge.as_deref() == Some("Queued") => {}
            FlightEntry::Prompt { text, .. } => return Some(text),
            FlightEntry::AgentTurn { body, tools, .. } if !body.trim().is_empty() || !tools.is_empty() => return None,
            _ => {}
        }
    }
    None
}

/// Told to the lead ahead of its next prompt.
pub(super) fn interruption_note(workers: &[UnfinishedWorker], request: Option<&str>) -> String {
    let mut s = String::from(
        "[Mu] Your previous run was cut off before it finished: Mu restarted, the connection dropped or the agent stopped. \
         The last command or edit may be done, half done or not done. Check what is already there before you repeat anything, \
         don't redo finished work, then finish what is left.",
    );
    if !workers.is_empty() {
        s.push_str("\nThese workers were stopped and will not report back:");
        for w in workers {
            let task: String = w.task.chars().take(1500).collect();
            let place = match &w.folder {
                Some(f) => format!("its unfinished work is in {f}"),
                None => "it worked in the project folder".into(),
            };
            s.push_str(&format!("\n- {} ({place}): {task}", w.role));
        }
    }
    if let Some(r) = request {
        s.push_str(&format!("\nThe request it was working on:\n{r}"));
    }
    s
}

fn queue_path() -> PathBuf {
    crate::config::MuConfig::config_dir().join("queued.json")
}

/// Messages that were waiting when mu closed.
pub(super) fn load_queue(sessions: &[Session]) -> HashMap<String, Vec<QueuedPrompt>> {
    let text = std::fs::read_to_string(queue_path()).unwrap_or_default();
    let mut q: HashMap<String, Vec<QueuedPrompt>> = serde_json::from_str(&text).unwrap_or_default();
    // A message whose entry is gone was sent or removed after the last save.
    for s in sessions {
        if let Some(list) = q.get_mut(&s.id) {
            list.retain(|m| {
                s.entries.iter().any(|e| matches!(e, FlightEntry::Prompt { id, badge, .. } if *id == m.entry_id && badge.as_deref() == Some("Queued")))
            });
        }
    }
    q.retain(|id, list| !list.is_empty() && sessions.iter().any(|s| &s.id == id));
    q
}

impl MuApp {
    /// Writes the waiting messages when they changed.
    pub(super) fn save_queue(&mut self) {
        let mut key: Vec<String> = self
            .held_queue
            .iter()
            .flat_map(|(sid, l)| l.iter().map(move |q| format!("{sid}/{}/{}", q.entry_id, q.agent_prompt.len())))
            .collect();
        key.sort();
        if key == self.saved_queue {
            return;
        }
        if let Ok(json) = serde_json::to_vec(&self.held_queue)
            && crate::storage::atomic_write(&queue_path(), json).is_ok()
        {
            self.saved_queue = key;
        }
    }

    /// Keeps the list of workers on disk current, so a crash can't lose track of their folders.
    pub(super) fn note_workers(&mut self, sid: &str, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        let Some(s) = self.session_by_id_mut(sid) else { return };
        let now = unfinished(&s.active_workers);
        if now != s.unfinished_workers {
            s.unfinished_workers = now;
            self.persist_session(sid, cx);
        }
    }

    /// Lets every run reach the end of its step, stops it, then quits; with `relaunch` a new mu starts.
    pub(super) fn close_after_step(weak: gpui_kit::WeakEntity<Self>, relaunch: bool, cx: &mut gpui_kit::AsyncApp) {
        cx.spawn(async move |cx| {
            let started = Instant::now();
            let first = weak.update(cx, |this, cx| {
                let first = this.closing.is_none();
                this.closing.get_or_insert((started, relaunch));
                if first && this.busy_sessions() > 0 {
                    this.status_notice = Some(closing_notice(relaunch).into());
                    cx.notify();
                }
                first
            });
            if !first.unwrap_or(false) {
                return;
            }
            while !weak.update(cx, |this, cx| this.closing_step(cx)).unwrap_or(true) {
                cx.background_executor().timer(Duration::from_millis(200)).await;
            }
            if relaunch && let Ok(exe) = std::env::current_exe() {
                let me = std::process::id().to_string();
                if let Err(e) = std::process::Command::new(exe).args([crate::AFTER_FLAG, &me]).spawn() {
                    let _ = weak.update(cx, |this, cx| {
                        this.closing = None;
                        this.status_notice = Some(format!("mu couldn't start again, so it stays open: {e}"));
                        this.resume_after_restart(cx);
                        cx.notify();
                    });
                    return;
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Stops every run that is between two steps. True once nothing is running any more.
    fn closing_step(&mut self, cx: &mut Context<Self>) -> bool {
        let waited = self.closing.map(|(t, _)| t.elapsed()).unwrap_or_default();
        let overdue = waited > STEP_LIMIT;
        let busy: Vec<String> =
            self.sessions.iter().map(|s| s.id.clone()).filter(|id| self.active_runs.contains_key(id) || self.workers.has_active_waves(id)).collect();
        for sid in &busy {
            if self.active_runs.get(sid).is_some_and(|r| r.cancelling) {
                continue;
            }
            let asks = self.pending_questions.contains_key(sid) || self.session_by_id(sid).is_some_and(|s| s.pending_approval.is_some());
            let open = self.activity.log(sid).and_then(|l| l.lead_open_tool()).map(|t| t.verb.to_ascii_lowercase());
            if open.is_some() && !asks && !overdue && self.active_runs.contains_key(sid) {
                continue;
            }
            // A command that was cut off may have done half its work: the user decides about that one.
            let risky = !asks && open.is_some_and(|v| ["shell", "bash", "execute", "terminal", "command"].iter().any(|w| v.contains(w)));
            if let Some(s) = self.session_by_id_mut(sid) {
                s.interrupted = match (s.research_mode, risky) {
                    (true, _) => Interrupted::No,
                    (_, true) => Interrupted::Ask,
                    _ => Interrupted::Auto,
                };
                s.unfinished_workers = unfinished(&s.active_workers);
            }
            self.suppress_and_cancel_waves(sid);
            self.cancel_pending_question_for(sid);
            if let Some(run) = self.active_runs.get_mut(sid) {
                run.cancelling = true;
                let _ = run.cancel_tx.send(true);
            } else if let Some(s) = self.session_by_id_mut(sid) {
                s.status = SessionStatus::Idle;
            }
            self.persist_session(sid, cx);
        }
        busy.is_empty() || waited > STEP_LIMIT + Duration::from_secs(10)
    }

    /// The end of a run while mu is closing: nothing new starts and nothing waiting is lost.
    pub(super) fn settle_closing_run(&mut self, sid: &str, cancelled: bool, left: Vec<RpcUserCommand>, cx: &mut Context<Self>) {
        let mut left = left;
        left.extend(self.deferred_after_cancel.remove(sid).unwrap_or_default());
        for cmd in left {
            if let RpcUserCommand::Steer { message, images } | RpcUserCommand::FollowUp { message, images } = cmd {
                let id = Uuid::new_v4().to_string();
                self.held_queue.entry(sid.to_string()).or_default().push(QueuedPrompt {
                    entry_id: id.clone(),
                    agent_prompt: message.clone(),
                    display_text: message.clone(),
                    composer: ComposerDraft { text: message.clone(), images, ..Default::default() },
                });
                if let Some(s) = self.session_by_id_mut(sid) {
                    s.entries.push(FlightEntry::Prompt {
                        id,
                        text: message,
                        timestamp: Local::now(),
                        checkpoint: None,
                        badge: Some("Queued".into()),
                    });
                }
            }
        }
        let more = self.held_queue.contains_key(sid);
        if let Some(s) = self.session_by_id_mut(sid) {
            if let Some(r) = s.research.as_mut() {
                r.run_ended(cancelled, false);
            }
            if cancelled {
                s.status = SessionStatus::Idle;
                s.stopped_by_user = s.interrupted == Interrupted::Ask;
                if s.stopped_by_user {
                    s.entries.push(FlightEntry::SystemNote {
                        text: "mu closed in the middle of a command. Press Continue to pick it up where it stopped.".into(),
                        is_error: false,
                    });
                }
            } else {
                // Done by itself; only its waiting messages are left for after the restart.
                s.status = SessionStatus::Done;
                s.stopped_by_user = false;
                s.interrupted = if more { Interrupted::Auto } else { Interrupted::No };
            }
        }
        self.flush_session_now(sid, cx);
    }

    /// Goes on with everything mu itself stopped for the restart.
    pub(super) fn resume_after_restart(&mut self, cx: &mut Context<Self>) {
        let waiting = self.sessions.iter().filter(|s| s.interrupted == Interrupted::Ask).count();
        if waiting > 1 {
            self.status_notice = Some(format!("{waiting} sessions were stopped. Open each one and press Continue."));
        }
        let ids: Vec<(String, bool)> = self
            .sessions
            .iter()
            .filter(|s| s.interrupted == Interrupted::Auto)
            .map(|s| (s.id.clone(), s.status == SessionStatus::Done))
            .collect();
        for (sid, done) in ids {
            if self.active_runs.contains_key(&sid) {
                continue;
            }
            let missing = self.session_by_id(&sid).is_some_and(|s| s.has_folder() && !std::path::Path::new(&s.working_dir).is_dir());
            if missing {
                if let Some(s) = self.session_by_id_mut(&sid) {
                    (s.interrupted, s.stopped_by_user) = (Interrupted::Ask, true);
                    s.entries.push(FlightEntry::SystemNote {
                        text: "This session's folder is gone, so it didn't continue.".into(),
                        is_error: true,
                    });
                }
            } else if done {
                if let Some(s) = self.session_by_id_mut(&sid) {
                    s.interrupted = Interrupted::No;
                }
                self.release_held(&sid, cx);
            } else {
                if let Some(s) = self.session_by_id_mut(&sid) {
                    s.entries.push(FlightEntry::SystemNote {
                        text: "mu is open again. Continuing where it stopped.".into(),
                        is_error: false,
                    });
                }
                self.launch_run_for_session(sid.clone(), "Continue.".into(), vec![], None, cx);
            }
            self.persist_session(&sid, cx);
        }
        cx.notify();
    }

    /// After a run failed for a reason that passes: waits, then goes on. The wait is a run of its own,
    /// so Stop and the message queue work as always. False when the error stands.
    pub(super) fn begin_retry(&mut self, sid: &str, left: &mut Vec<RpcUserCommand>, cx: &mut Context<Self>) -> bool {
        let tried = self.retries.remove(sid);
        let Some(sess) = self.session_by_id(sid) else { return false };
        if sess.research_mode {
            return false;
        }
        let start = sess.entries.iter().rposition(|e| matches!(e, FlightEntry::Prompt { .. })).map_or(0, |i| i + 1);
        let Some(at_entry) = sess.entries[start..]
            .iter()
            .rposition(|e| matches!(e, FlightEntry::SystemNote { is_error: true, text } if !text.starts_with(WORKER_ERROR_PREFIX)))
        else {
            return false;
        };
        let FlightEntry::SystemNote { text, .. } = &sess.entries[start + at_entry] else { return false };
        let provider = sess.nodes.first().map_or(Provider::Anthropic, |n| n.model.provider);
        if crate::quota::is_usage_limit(text) {
            let now = Local::now();
            let Some(at) = crate::quota::limit_resets_at(text, self.provider_quotas.get(provider), now).and_then(|t| chrono::DateTime::from_timestamp(t, 0)) else {
                return false;
            };
            // A minute late, in case the provider's clock runs behind.
            let at = at.with_timezone(&Local) + chrono::Duration::minutes(1);
            let note = format!(
                "{LIMIT_NOTE}{} usage limit until {}. It goes on by itself while mu is open. To go on sooner, press Stop and pick another model.",
                limit_owner(provider),
                crate::quota::clock_label(at, now)
            );
            self.wait_then_continue(sid, start + at_entry, note, 0, Wait::Until(at.timestamp()), provider, left, cx);
            return true;
        }
        let Some(what) = trouble(text) else { return false };
        // An agent that died before doing anything can't start here: once more would end the same.
        let worked = sess.entries[start..].iter().any(|e| matches!(e, FlightEntry::AgentTurn { body, tools, .. } if !body.trim().is_empty() || !tools.is_empty()));
        // A run that went well for a while starts counting again.
        let tries = tried.filter(|(_, since)| since.elapsed() < Duration::from_secs(600)).map_or(0, |(n, _)| n);
        let most = if what == Trouble::Crash { usize::from(worked) } else { RETRY_WAITS.len() };
        if tries >= most {
            if tries > 0 && let Some(s) = self.session_by_id_mut(sid) {
                s.interrupted = Interrupted::Ask;
                s.entries.push(FlightEntry::SystemNote {
                    text: "Trying again didn't help. Press Continue to try once more.".into(),
                    is_error: false,
                });
            }
            return false;
        }
        let reason: String = text.lines().next().unwrap_or_default().chars().take(160).collect();
        let secs = RETRY_WAITS[tries].as_secs();
        let wait = if secs < 60 { format!("{secs} seconds") } else { format!("{} minutes", secs / 60) };
        let note = match what {
            Trouble::Connection if server_side(text) => format!("The AI service has a problem. Trying again in {wait} ({} of {most}).\n{reason}", tries + 1),
            Trouble::Connection => format!("The connection dropped. Trying again in {wait}, or once it is back ({} of {most}).\n{reason}", tries + 1),
            Trouble::Crash => format!("The agent stopped unexpectedly. Trying once more in {wait}.\n{reason}"),
        };
        self.wait_then_continue(sid, start + at_entry, note, tries + 1, Wait::For(RETRY_WAITS[tries]), provider, left, cx);
        true
    }

    /// Shows `note` in place of the error, then waits as a run of its own and goes on.
    #[allow(clippy::too_many_arguments)]
    fn wait_then_continue(
        &mut self,
        sid: &str,
        entry: usize,
        note: String,
        tries: usize,
        wait: Wait,
        provider: Provider,
        left: &mut Vec<RpcUserCommand>,
        cx: &mut Context<Self>,
    ) {
        let run_id = self.alloc_run_id();
        if let Some(s) = self.session_by_id_mut(sid) {
            s.entries[entry] = FlightEntry::SystemNote { text: note, is_error: false };
            s.status = SessionStatus::Running;
            s.interrupted = Interrupted::Auto;
        }
        self.event_cache.invalidate_session_entries(sid);
        if let Some(l) = self.activity.log_mut(sid) {
            l.retrying(true);
        }
        self.retries.insert(sid.to_string(), (tries, Instant::now()));
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let (approval_tx, _) = mpsc::unbounded_channel();
        let (rpc_cmd_tx, mut rpc_cmd_rx) = mpsc::unbounded_channel();
        for cmd in left.drain(..) {
            let _ = rpc_cmd_tx.send(cmd);
        }
        self.active_runs.insert(
            sid.to_string(),
            ActiveRun { run_id, cancelling: false, cancel_tx, approval_tx, rpc_cmd_tx, stage_idx: None, queued_count: 0 },
        );
        let (tx, session_id) = (self.event_tx.clone(), sid.to_string());
        self.runtime.spawn(async move {
            let ready = async {
                match wait {
                    Wait::For(d) => tokio::time::sleep(d).await,
                    // Looks at the clock again and again: a timer stands still while the PC sleeps.
                    Wait::Until(at) => {
                        while Local::now().timestamp() < at {
                            tokio::time::sleep(Duration::from_secs(20)).await;
                        }
                    }
                }
                while !reachable(host_of(provider)).await {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            };
            let cancelled = tokio::select! {
                _ = ready => false,
                _ = cancel_rx.changed() => true,
            };
            let mut unconsumed_commands = vec![];
            while let Ok(cmd) = rpc_cmd_rx.try_recv() {
                unconsumed_commands.push(cmd);
            }
            let _ = tx.send(if cancelled {
                AgentEvent::RunCompleted { session_id, run_id, cancelled, unconsumed_commands }
            } else {
                AgentEvent::RetryReady { session_id, run_id, unconsumed_commands }
            });
        });
        self.persist_session(sid, cx);
    }

    pub(super) fn retry_ready(&mut self, sid: &str, run_id: u64, left: Vec<RpcUserCommand>, cx: &mut Context<Self>) {
        if self.active_runs.get(sid).is_none_or(|r| r.run_id != run_id) {
            return;
        }
        self.active_runs.remove(sid);
        if self.closing.is_some() {
            self.settle_closing_run(sid, true, left, cx);
            return;
        }
        if let Some(r) = self.retries.get_mut(sid) {
            r.1 = Instant::now();
        }
        if let Some(s) = self.session_by_id_mut(sid) {
            // A note about a limit stays as one line that is true afterwards.
            match s.entries.iter_mut().rev().find_map(|e| if let FlightEntry::SystemNote { text, .. } = e { Some(text) } else { None }) {
                Some(text) if text.starts_with(LIMIT_NOTE) => *text = after_limit(text),
                _ => s.entries.push(FlightEntry::SystemNote { text: "Continuing where it stopped.".into(), is_error: false }),
            }
        }
        self.event_cache.invalidate_session_entries(sid);
        if let Some(tx) = self.launch_run_for_session(sid.to_string(), "Continue.".into(), vec![], None, cx) {
            let n = left.into_iter().filter_map(|c| tx.send(c).ok()).count();
            if let Some(run) = self.active_runs.get_mut(sid) {
                run.queued_count = n;
            }
        }
        self.persist_session(sid, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_trouble_that_passes_is_tried_again() {
        for m in [
            "API Error: Connection error.",
            "stream disconnected before completion: error sending request for url",
            "API Error: 529 overloaded_error",
            "Unable to connect to API (ENOTFOUND)",
            "request timed out",
        ] {
            assert_eq!(trouble(m), Some(Trouble::Connection), "{m}");
        }
        for m in ["Antigravity CLI (`agy acp`) closed unexpectedly", "Claude CLI exited with status 1", "Grok stopped without an answer"] {
            assert_eq!(trouble(m), Some(Trouble::Crash), "{m}");
        }
        for m in [
            "You've hit your limit · resets 3am",
            "You've hit your usage limit. Upgrade to Pro",
            "Claude CLI exited with status 1: Invalid API key · Please run /login",
            "unexpected status 401 Unauthorized, connection closed",
            "No output for 20 min, stage cancelled by idle timeout",
            "The model `x` does not exist",
            "Something nobody has seen before",
        ] {
            assert_eq!(trouble(m), None, "{m}");
        }
    }

    #[test]
    fn a_limit_note_is_true_afterwards() {
        assert_eq!(after_limit("Paused for Claude's usage limit until 22:36. It goes on by itself."), "Paused for Claude's usage limit until 22:36, then continued.");
    }

    fn prompt(id: &str, badge: Option<&str>) -> FlightEntry {
        FlightEntry::Prompt { id: id.into(), text: format!("text {id}"), timestamp: Local::now(), checkpoint: None, badge: badge.map(str::to_string) }
    }

    #[test]
    fn a_prompt_nobody_answered_is_told_again() {
        let note = FlightEntry::SystemNote { text: "x".into(), is_error: false };
        let e = [prompt("a", None), note.clone(), prompt("q", Some("Queued")), prompt("now", None)];
        assert_eq!(unanswered(&e, Some("now")), Some("text a"));
        assert_eq!(unanswered(&e[..3], None), Some("text a"));
        assert_eq!(unanswered(&[note], None), None);
        let w = [UnfinishedWorker { role: "Worker".into(), task: "fix the header".into(), folder: Some("C:/tmp/wt-1".into()) }];
        let n = interruption_note(&w, Some("build it"));
        assert!(n.contains("C:/tmp/wt-1") && n.contains("fix the header") && n.ends_with("build it"));
        assert!(!interruption_note(&[], None).contains("workers"));
    }

    #[test]
    fn waiting_messages_come_back_only_while_still_queued() {
        let q = |id: &str| QueuedPrompt { entry_id: id.into(), agent_prompt: "p".into(), display_text: "p".into(), composer: ComposerDraft::default() };
        let json = serde_json::to_string(&HashMap::from([("s".to_string(), vec![q("a"), q("b")])])).unwrap();
        let back: HashMap<String, Vec<QueuedPrompt>> = serde_json::from_str(&json).unwrap();
        assert_eq!(back["s"].len(), 2);
    }
}
