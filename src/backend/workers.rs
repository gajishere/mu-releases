//! Registry of background delegated worker waves (multiple concurrent waves per session).
//!
//! A background worker wave outlives the Lead turn that launched it, so the user can keep chatting
//! with the Project Lead while subagents run in the background. Each wave owns its own cancel-all
//! watch, per-worker cancel watches, and shared approval inbox. Approval decisions for worker
//! stages are routed here by worker-tagged request ids (`wk{wave_id}~{orig}`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, watch};

use crate::model::{ActiveWorkerSnapshot, WorkerRunStatus};

use super::task_list::Slots;
use super::{AgentEvent, ApprovalDecision, ApprovalInbox};

/// Combined synthesis payload sent back to the Lead when a background wave finishes.
#[derive(Debug, Clone)]
pub struct WaveSynthesisPayload {
    pub wave_id: u64,
    pub original_prompt: String,
    pub report: String,
    pub collected_worktree_diffs: Vec<String>,
    pub pre_turn_diff_fp: Option<u64>,
    pub reviewed_stage_ids: Vec<String>,
    pub delegation_rounds_used: usize,
    pub any_worker_failed: bool,
    pub enforcing: bool,
    /// One result ahead of the rest of its wave.
    pub early: bool,
}

/// Merges multiple wave syntheses (collected while the Lead was mid-chat) into one combined
/// payload for a single Lead synthesis turn.
pub fn merge_wave_syntheses(items: Vec<WaveSynthesisPayload>) -> Option<WaveSynthesisPayload> {
    let mut iter = items.into_iter();
    let first = iter.next()?;

    let mut wave_id = first.wave_id;
    let mut original_prompt = first.original_prompt;
    let mut reports = vec![first.report];
    let mut collected_worktree_diffs = first.collected_worktree_diffs;
    let mut pre_turn_diff_fp = first.pre_turn_diff_fp;
    let mut reviewed_seen: HashSet<String> = HashSet::new();
    let mut reviewed_stage_ids = Vec::new();
    for id in first.reviewed_stage_ids {
        if reviewed_seen.insert(id.clone()) {
            reviewed_stage_ids.push(id);
        }
    }
    let mut delegation_rounds_used = first.delegation_rounds_used;
    let mut any_worker_failed = first.any_worker_failed;
    let mut enforcing = first.enforcing;
    let mut early = first.early;

    for item in iter {
        wave_id = item.wave_id;
        original_prompt = item.original_prompt;
        reports.push(item.report);
        collected_worktree_diffs.extend(item.collected_worktree_diffs);
        if pre_turn_diff_fp.is_none() {
            pre_turn_diff_fp = item.pre_turn_diff_fp;
        }
        for id in item.reviewed_stage_ids {
            if reviewed_seen.insert(id.clone()) {
                reviewed_stage_ids.push(id);
            }
        }
        delegation_rounds_used = delegation_rounds_used.max(item.delegation_rounds_used);
        any_worker_failed |= item.any_worker_failed;
        enforcing |= item.enforcing;
        early &= item.early;
    }

    Some(WaveSynthesisPayload {
        wave_id,
        original_prompt,
        report: reports.join("\n\n---\n\n"),
        collected_worktree_diffs,
        pre_turn_diff_fp,
        reviewed_stage_ids,
        delegation_rounds_used,
        any_worker_failed,
        enforcing,
        early,
    })
}

struct WaveSlot {
    wave_id: u64,
    cancel_all_tx: watch::Sender<bool>,
    worker_cancel_txs: HashMap<String, watch::Sender<bool>>,
    approval_tx: mpsc::UnboundedSender<ApprovalDecision>,
    stopped_by_lead: Arc<Mutex<HashSet<String>>>,
}

pub struct WorkerRegistry {
    slots: Mutex<HashMap<String, Vec<WaveSlot>>>,
    next_id: AtomicU64,
    /// Busy workers per session: waves side by side share its limits.
    busy: Mutex<HashMap<String, Arc<Slots>>>,
}

pub struct WaveTicket {
    pub wave_id: u64,
    pub cancel_all_rx: watch::Receiver<bool>,
    pub worker_cancel_rxs: HashMap<String, watch::Receiver<bool>>,
    pub inbox: Arc<ApprovalInbox>,
    pub stopped_by_lead: Arc<Mutex<HashSet<String>>>,
    session_id: String,
    tx: mpsc::UnboundedSender<AgentEvent>,
    registry: Arc<WorkerRegistry>,
    finished: bool,
}

impl WorkerRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            slots: Mutex::new(HashMap::new()),
            busy: Mutex::default(),
            // Seed from wall-clock millis so wave ids stay distinct across app restarts.
            next_id: AtomicU64::new(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(1)
                    .max(1),
            ),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<WaveSlot>>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn slots(&self, session_id: &str) -> Arc<Slots> {
        self.busy.lock().unwrap_or_else(|e| e.into_inner()).entry(session_id.to_string()).or_default().clone()
    }

    pub fn alloc_wave_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn register_wave(
        self: &Arc<Self>,
        wave_id: u64,
        session_id: &str,
        worker_ids: &[String],
        tx: mpsc::UnboundedSender<AgentEvent>,
    ) -> WaveTicket {
        let (cancel_all_tx, cancel_all_rx) = watch::channel(false);
        let mut worker_cancel_txs = HashMap::with_capacity(worker_ids.len());
        let mut worker_cancel_rxs = HashMap::with_capacity(worker_ids.len());
        for wid in worker_ids {
            let (w_tx, w_rx) = watch::channel(false);
            worker_cancel_txs.insert(wid.clone(), w_tx);
            worker_cancel_rxs.insert(wid.clone(), w_rx);
        }
        let (approval_tx, approval_rx) = mpsc::unbounded_channel::<ApprovalDecision>();
        let stopped_by_lead: Arc<Mutex<HashSet<String>>> = Arc::default();
        {
            let mut slots = self.lock();
            slots
                .entry(session_id.to_string())
                .or_default()
                .push(WaveSlot {
                    wave_id,
                    cancel_all_tx,
                    worker_cancel_txs,
                    approval_tx,
                    stopped_by_lead: stopped_by_lead.clone(),
                });
        }
        WaveTicket {
            wave_id,
            cancel_all_rx,
            worker_cancel_rxs,
            inbox: ApprovalInbox::new(approval_rx),
            stopped_by_lead,
            session_id: session_id.to_string(),
            tx,
            registry: Arc::clone(self),
            finished: false,
        }
    }

    pub fn has_active_waves(&self, session_id: &str) -> bool {
        self.lock()
            .get(session_id)
            .is_some_and(|waves| !waves.is_empty())
    }

    pub fn has_any_active(&self) -> bool {
        self.lock().values().any(|waves| !waves.is_empty())
    }

    pub fn is_wave_active(&self, session_id: &str, wave_id: u64) -> bool {
        self.lock()
            .get(session_id)
            .is_some_and(|waves| waves.iter().any(|w| w.wave_id == wave_id))
    }

    pub fn is_worker_live(&self, session_id: &str, worker_id: &str) -> bool {
        self.lock().get(session_id).is_some_and(|waves| {
            waves
                .iter()
                .any(|w| w.worker_cancel_txs.contains_key(worker_id))
        })
    }

    /// Cancels only the single named worker within `session_id`. Returns `true` if found.
    pub fn cancel_worker(&self, session_id: &str, worker_id: &str) -> bool {
        let slots = self.lock();
        let Some(waves) = slots.get(session_id) else {
            return false;
        };
        for wave in waves {
            if let Some(w_tx) = wave.worker_cancel_txs.get(worker_id) {
                w_tx.send_replace(true);
                return true;
            }
        }
        false
    }

    /// The same for the lead, which its report then says.
    pub fn cancel_worker_for_lead(&self, session_id: &str, worker_id: &str) -> bool {
        if let Some(waves) = self.lock().get(session_id) {
            for wave in waves.iter().filter(|w| w.worker_cancel_txs.contains_key(worker_id)) {
                wave.stopped_by_lead.lock().unwrap_or_else(|e| e.into_inner()).insert(worker_id.to_string());
            }
        }
        self.cancel_worker(session_id, worker_id)
    }

    /// Cancels every live wave (and every individual worker watch) in `session_id`.
    /// Returns the number of live waves signalled.
    pub fn cancel_session(&self, session_id: &str) -> usize {
        let slots = self.lock();
        let Some(waves) = slots.get(session_id) else {
            return 0;
        };
        for wave in waves {
            wave.cancel_all_tx.send_replace(true);
            for w_tx in wave.worker_cancel_txs.values() {
                w_tx.send_replace(true);
            }
        }
        waves.len()
    }

    /// Cancels every live wave across all sessions.
    pub fn cancel_all(&self) {
        let slots = self.lock();
        for waves in slots.values() {
            for wave in waves {
                wave.cancel_all_tx.send_replace(true);
                for w_tx in wave.worker_cancel_txs.values() {
                    w_tx.send_replace(true);
                }
            }
        }
    }

    /// Routes a decision for a worker-tagged request. Tagged + live wave of this session:
    /// delivered with the original (untagged) id. Tagged without a matching live wave:
    /// swallowed (`true`). Untagged: `false` (not ours).
    pub fn send_decision(&self, session_id: &str, d: ApprovalDecision) -> bool {
        let Some((wave_id, orig)) = parse_worker_request_id(&d.request_id) else {
            return false;
        };
        let target = {
            let slots = self.lock();
            slots.get(session_id).and_then(|waves| {
                waves
                    .iter()
                    .find(|w| w.wave_id == wave_id)
                    .map(|w| w.approval_tx.clone())
            })
        };
        if let Some(approval_tx) = target {
            let _ = approval_tx.send(ApprovalDecision {
                request_id: orig.to_string(),
                approved: d.approved,
            });
        }
        true
    }

    fn free(&self, session_id: &str, wave_id: u64) {
        let mut slots = self.lock();
        if let Some(waves) = slots.get_mut(session_id) {
            waves.retain(|w| w.wave_id != wave_id);
            if waves.is_empty() {
                slots.remove(session_id);
            }
        }
    }
}

impl WaveTicket {
    /// Sends `BackgroundWaveFinished` exactly once, then frees the wave slot.
    pub fn finish(
        mut self,
        cancelled: bool,
        workers: Vec<ActiveWorkerSnapshot>,
        synthesis: Option<WaveSynthesisPayload>,
    ) {
        self.complete(cancelled, workers, synthesis);
    }

    fn complete(
        &mut self,
        cancelled: bool,
        workers: Vec<ActiveWorkerSnapshot>,
        synthesis: Option<WaveSynthesisPayload>,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        // Send BEFORE freeing the slot so no subsequent event can observe the slot freed before
        // this wave's `BackgroundWaveFinished` is queued on the channel. No lock held across send.
        let _ = self.tx.send(AgentEvent::BackgroundWaveFinished {
            session_id: self.session_id.clone(),
            wave_id: self.wave_id,
            cancelled,
            workers,
            synthesis,
        });
        self.registry.free(&self.session_id, self.wave_id);
    }
}

impl Drop for WaveTicket {
    fn drop(&mut self) {
        self.complete(true, Vec::new(), None);
    }
}

/// `wk{wave_id}~{orig}`
pub fn tag_worker_request_id(wave_id: u64, orig: &str) -> String {
    format!("wk{wave_id}~{orig}")
}

/// Inverse of `tag_worker_request_id`; `orig` may itself contain `~`.
pub fn parse_worker_request_id(tagged: &str) -> Option<(u64, &str)> {
    let rest = tagged.strip_prefix("wk")?;
    let (digits, orig) = rest.split_once('~')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse().ok()?, orig))
}

pub fn is_worker_request_id(id: &str) -> bool {
    parse_worker_request_id(id).is_some()
}

fn single_line_snippet(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(max_chars.saturating_sub(1)).collect();
        let trimmed = out.trim_end().len();
        out.truncate(trimmed);
        out.push('…');
        out
    }
}

/// The one worker the lead means: a row's own id, the name of its task, or its number ("2", "#2").
/// Only workers for which `is_live` holds count.
pub fn find_worker<'a>(
    workers: &'a [ActiveWorkerSnapshot],
    wanted: &str,
    is_live: impl Fn(&str) -> bool,
) -> Result<&'a ActiveWorkerSnapshot, String> {
    let wanted = wanted.trim();
    let live: Vec<&ActiveWorkerSnapshot> = workers
        .iter()
        .filter(|w| matches!(w.status, WorkerRunStatus::Running | WorkerRunStatus::Queued) && is_live(&w.id))
        .collect();
    let number = wanted.trim_start_matches('#').parse::<usize>().ok();
    let ways: [&dyn Fn(&ActiveWorkerSnapshot) -> bool; 3] = [
        &|w| w.id == wanted,
        &|w| w.task_id.as_deref() == Some(wanted),
        &|w| number == Some(w.index + 1),
    ];
    let found = ways.iter().map(|is| live.iter().filter(|w| is(w)).copied().collect::<Vec<_>>()).find(|f| !f.is_empty());
    match found.as_deref() {
        Some([one]) => Ok(one),
        _ => {
            let what = if found.is_some() { "several workers fit" } else { "no running or waiting worker of this session is called" };
            let list: Vec<String> = live.iter().map(|w| worker_name(w)).collect();
            Err(format!("{what} \"{wanted}\". Running or waiting: {}", if list.is_empty() { "none".into() } else { list.join("; ") }))
        }
    }
}

fn worker_name(w: &ActiveWorkerSnapshot) -> String {
    let name = w.task_id.as_ref().map(|t| format!(" `{t}`")).unwrap_or_default();
    format!("#{} {}{name} (worker {})", w.index + 1, w.role, w.id)
}

/// Builds a concise prompt note listing live background workers that are still Running/Queued so
/// the Lead answers the user directly instead of re-delegating already-running work.
pub fn format_active_workers_note(
    workers: &[ActiveWorkerSnapshot],
    is_live: impl Fn(&str) -> bool,
) -> Option<String> {
    let live: Vec<&ActiveWorkerSnapshot> = workers
        .iter()
        .filter(|w| {
            matches!(w.status, WorkerRunStatus::Running | WorkerRunStatus::Queued)
                && is_live(&w.id)
        })
        .collect();
    if live.is_empty() {
        return None;
    }

    let mut out = String::from("[ACTIVE BACKGROUND WORKERS STILL RUNNING]\n");
    for w in live {
        let task = single_line_snippet(&w.task, 140);
        let preview = single_line_snippet(&w.preview, 90);
        out.push_str(&format!(
            "- {} ({} {}, sandbox={}, status={}): {task}",
            w.role,
            w.model_name,
            w.effort_label,
            w.sandbox,
            w.status_text(),
        ));
        if !preview.is_empty() {
            out.push_str(&format!(" | latest: {preview}"));
        }
        out.push_str(&format!("\n  (its id for stop_worker: {})\n", w.task_id.as_ref().unwrap_or(&w.id)));
    }
    out.push_str(
        "Do NOT re-delegate tasks that are already running above — their full outputs and git worktree diffs will be delivered to you automatically when they finish. If one is no longer needed, `stop_worker` stops it. Answer the user's message directly.",
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Provider, TokenUsage};

    fn chan() -> (
        mpsc::UnboundedSender<AgentEvent>,
        mpsc::UnboundedReceiver<AgentEvent>,
    ) {
        mpsc::unbounded_channel()
    }

    fn dec(id: &str, approved: bool) -> ApprovalDecision {
        ApprovalDecision {
            request_id: id.to_string(),
            approved,
        }
    }

    fn worker_snap(id: &str, role: &str, status: WorkerRunStatus, task: &str, preview: &str) -> ActiveWorkerSnapshot {
        ActiveWorkerSnapshot {
            id: id.into(),
            index: 0,
            role: role.into(),
            model_name: "Sonnet".into(),
            provider: Provider::Anthropic,
            effort_label: "High".into(),
            sandbox: "worktree".into(),
            task: task.into(),
            status,
            preview: preview.into(),
            full_output: String::new(),
            tokens: TokenUsage::default(),
            duration_ms: 0,
            worktree_path: None,
            folder: None,
            changed_files: Vec::new(),
            expanded: false,
            activity: Default::default(),
            task_id: None,
            waits_for: None,
        }
    }

    #[test]
    fn tag_parse_round_trip_and_reject_malformed() {
        let t = tag_worker_request_id(9, "req");
        assert_eq!(t, "wk9~req");
        assert_eq!(parse_worker_request_id(&t), Some((9, "req")));
        assert!(is_worker_request_id(&t));

        let t2 = tag_worker_request_id(42, "a~b~c");
        assert_eq!(parse_worker_request_id(&t2), Some((42, "a~b~c")));
        assert!(is_worker_request_id(&t2));

        let t3 = tag_worker_request_id(0, "");
        assert_eq!(parse_worker_request_id(&t3), Some((0, "")));

        for bad in [
            "",
            "wk",
            "wk~x",
            "wkx~y",
            "wk1x~y",
            "wk1",
            "rv1~y",
            "WK1~y",
            "x-wk1~y",
            "1~y",
            "wk-1~y",
            "wk99999999999999999999999~y",
        ] {
            assert_eq!(parse_worker_request_id(bad), None, "{bad}");
            assert!(!is_worker_request_id(bad), "{bad}");
        }
    }

    #[test]
    fn multi_wave_registration_and_independent_cancel() {
        let reg = WorkerRegistry::new();
        let (tx, _rx) = chan();
        let w1 = reg.alloc_wave_id();
        let w2 = reg.alloc_wave_id();
        assert_ne!(w1, w2);

        let t1 = reg.register_wave(w1, "s1", &["a1".into(), "a2".into()], tx.clone());
        let t2 = reg.register_wave(w2, "s1", &["b1".into()], tx.clone());
        let t3 = reg.register_wave(reg.alloc_wave_id(), "s2", &["c1".into()], tx);

        assert!(reg.has_active_waves("s1"));
        assert!(reg.has_any_active());
        assert!(reg.is_wave_active("s1", w1));
        assert!(reg.is_wave_active("s1", w2));
        assert!(reg.is_worker_live("s1", "a1"));
        assert!(reg.is_worker_live("s1", "b1"));
        assert!(!reg.is_worker_live("s1", "c1"));

        // Single-worker cancel affects only that worker watch.
        assert!(reg.cancel_worker("s1", "a1"));
        assert!(*t1.worker_cancel_rxs["a1"].borrow());
        assert!(!*t1.worker_cancel_rxs["a2"].borrow());
        assert!(!*t1.cancel_all_rx.borrow());
        assert!(!*t2.worker_cancel_rxs["b1"].borrow());
        assert!(!reg.cancel_worker("s1", "missing"));

        // Session cancel flips both waves of s1 without touching s2.
        assert_eq!(reg.cancel_session("s1"), 2);
        assert!(*t1.cancel_all_rx.borrow());
        assert!(*t1.worker_cancel_rxs["a2"].borrow());
        assert!(*t2.cancel_all_rx.borrow());
        assert!(*t2.worker_cancel_rxs["b1"].borrow());
        assert!(!*t3.cancel_all_rx.borrow());

        t1.finish(true, vec![], None);
        assert!(reg.has_active_waves("s1"));
        assert!(!reg.is_wave_active("s1", w1));
        assert!(reg.is_wave_active("s1", w2));

        t2.finish(true, vec![], None);
        assert!(!reg.has_active_waves("s1"));
        assert!(reg.has_any_active());

        t3.finish(false, vec![], None);
        assert!(!reg.has_any_active());
    }

    #[test]
    fn finished_is_queued_before_slot_is_free() {
        for _ in 0..50 {
            let reg = WorkerRegistry::new();
            let (tx, mut rx) = chan();
            let wid = reg.alloc_wave_id();
            let ticket = reg.register_wave(wid, "s", &["w1".into()], tx);
            let reg2 = Arc::clone(&reg);
            let watcher = std::thread::spawn(move || {
                while reg2.is_wave_active("s", wid) {
                    std::thread::yield_now();
                }
                rx.try_recv()
                    .map(|ev| matches!(ev, AgentEvent::BackgroundWaveFinished { .. }))
            });
            ticket.finish(false, vec![], None);
            assert_eq!(watcher.join().unwrap(), Ok(true));
        }
    }

    #[test]
    fn drop_frees_slot_and_emits_cancelled_finished() {
        let reg = WorkerRegistry::new();
        let (tx, mut rx) = chan();
        let wid = reg.alloc_wave_id();
        let ticket = reg.register_wave(wid, "s", &["w1".into()], tx);
        drop(ticket);
        assert!(!reg.has_active_waves("s"));
        match rx.try_recv().unwrap() {
            AgentEvent::BackgroundWaveFinished {
                session_id,
                wave_id,
                cancelled,
                workers,
                synthesis,
            } => {
                assert_eq!(session_id, "s");
                assert_eq!(wave_id, wid);
                assert!(cancelled);
                assert!(workers.is_empty());
                assert!(synthesis.is_none());
            }
            _ => panic!("expected BackgroundWaveFinished"),
        }
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn send_decision_routes_by_wave_tag_and_swallows_stale() {
        let reg = WorkerRegistry::new();
        let (tx, _rx) = chan();
        let w1 = reg.alloc_wave_id();
        let w2 = reg.alloc_wave_id();
        let mut t1 = reg.register_wave(w1, "s", &["a".into()], tx.clone());
        let mut t2 = reg.register_wave(w2, "s", &["b".into()], tx);

        // Untagged and review-tagged ids do not belong to WorkerRegistry.
        assert!(!reg.send_decision("s", dec("plain", true)));
        assert!(!reg.send_decision("s", dec("rv1~orig", true)));

        // Live tags route to their exact wave inbox with the original id.
        assert!(reg.send_decision("s", dec(&tag_worker_request_id(w1, "req~1"), true)));
        assert!(reg.send_decision("s", dec(&tag_worker_request_id(w2, "req~2"), false)));
        assert_eq!(t1.inbox.wait_for("req~1", &mut t1.cancel_all_rx).await, Some(true));
        assert_eq!(t2.inbox.wait_for("req~2", &mut t2.cancel_all_rx).await, Some(false));

        // Wrong session and non-existent wave are swallowed.
        assert!(reg.send_decision("other", dec(&tag_worker_request_id(w1, "x"), true)));
        assert!(reg.send_decision("s", dec(&tag_worker_request_id(w2 + 99, "y"), true)));

        t1.finish(false, vec![], None);
        assert!(reg.send_decision("s", dec(&tag_worker_request_id(w1, "after"), true)));
        assert!(reg.is_wave_active("s", w2));
        t2.finish(false, vec![], None);
    }

    #[test]
    fn merge_wave_syntheses_combines_fields_correctly() {
        assert!(merge_wave_syntheses(Vec::new()).is_none());

        let merged = merge_wave_syntheses(vec![
            WaveSynthesisPayload {
                wave_id: 10,
                original_prompt: "first prompt".into(),
                report: "report A".into(),
                collected_worktree_diffs: vec!["diff1".into()],
                pre_turn_diff_fp: None,
                reviewed_stage_ids: vec!["rev-a".into(), "rev-b".into()],
                delegation_rounds_used: 2,
                any_worker_failed: false,
                enforcing: false,
                early: false,
            },
            WaveSynthesisPayload {
                wave_id: 11,
                original_prompt: "second prompt".into(),
                report: "report B".into(),
                collected_worktree_diffs: vec!["diff2".into(), "diff3".into()],
                pre_turn_diff_fp: Some(123),
                reviewed_stage_ids: vec!["rev-b".into(), "rev-c".into()],
                delegation_rounds_used: 1,
                any_worker_failed: true,
                enforcing: true,
                early: true,
            },
            WaveSynthesisPayload {
                wave_id: 12,
                original_prompt: "third prompt".into(),
                report: "report C".into(),
                collected_worktree_diffs: vec![],
                pre_turn_diff_fp: Some(456),
                reviewed_stage_ids: vec!["rev-a".into()],
                delegation_rounds_used: 3,
                any_worker_failed: false,
                enforcing: false,
                early: false,
            },
        ])
        .unwrap();

        assert_eq!(merged.wave_id, 12);
        assert_eq!(merged.original_prompt, "third prompt");
        assert_eq!(merged.report, "report A\n\n---\n\nreport B\n\n---\n\nreport C");
        assert_eq!(merged.collected_worktree_diffs, vec!["diff1", "diff2", "diff3"]);
        assert_eq!(merged.pre_turn_diff_fp, Some(123));
        assert_eq!(merged.reviewed_stage_ids, vec!["rev-a", "rev-b", "rev-c"]);
        assert_eq!(merged.delegation_rounds_used, 3);
        assert!(merged.any_worker_failed);
        assert!(merged.enforcing);
    }

    #[test]
    fn format_active_workers_note_filters_and_truncates() {
        let long_task = "x".repeat(200);
        let long_preview = "y".repeat(120);
        let workers = vec![
            worker_snap("done-1", "Coder", WorkerRunStatus::Done, "done", "ok"),
            worker_snap("stale-run", "Coder", WorkerRunStatus::Running, "old", "stale"),
            worker_snap("live-1", "Coder", WorkerRunStatus::Running, &long_task, &long_preview),
            worker_snap("live-2", "Researcher", WorkerRunStatus::Queued, "scan docs", ""),
        ];

        let note = format_active_workers_note(&workers, |id| id.starts_with("live-")).unwrap();
        assert!(note.starts_with("[ACTIVE BACKGROUND WORKERS STILL RUNNING]\n"));
        assert!(note.contains("Coder (Sonnet High, sandbox=worktree, status=running):"));
        assert!(note.contains("Researcher (Sonnet High, sandbox=worktree, status=queued): scan docs"));
        assert!(!note.contains("stale-run"));
        assert!(!note.contains("done-1"));
        assert!(note.contains("Do NOT re-delegate tasks that are already running above"));
        // Task snippet capped at 140 chars and preview capped at 90 chars.
        let coder_line = note.lines().find(|l| l.starts_with("- Coder")).unwrap();
        let (task_part, prev_part) = coder_line.split_once(" | latest: ").unwrap();
        assert!(task_part.split_once(": ").unwrap().1.chars().count() <= 140);
        assert!(prev_part.chars().count() <= 90);

        assert!(format_active_workers_note(&workers, |_| false).is_none());
    }
}
