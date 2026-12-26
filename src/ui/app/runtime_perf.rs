//! Hot-path runtime performance primitives for Mu's event loop, active-turn indexing,
//! remote state snapshot pushing, and session save scheduling.
//!
//! Kept in a dedicated submodule so `src/ui/app.rs` changes stay minimal and non-overlapping.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::backend::AgentEvent;
use crate::model::{
    ApprovalRequest, ChecklistItem, FlightEntry, Provider, Session, remote_visible_entries,
};
use crate::quota::ProviderQuotas;

use crate::remote::{REMOTE_CAPS, REMOTE_PROTO};

use super::project_filter::{SWITCH_HEADER, SWITCH_OTHER};
use super::remote_wire::{CheckWire, ActionsWire, AttentionEvent, HeldWire, 
    ActivityWire, Attention, ContextWire, DelegatedWire, DiffWire, LeadWire, REMOTE_BODY_CAP,
    REMOTE_COMMAND_CAP, REMOTE_SESSIONS_CAP, REMOTE_SNAPSHOT_BUDGET, RemoteSnapshotCtx,
    WorkerActivityWire, build_activity, build_context, build_delegated, build_diff, build_lead,
    head_str, json_len, single_line, tail_str, worker_activity_wire,
};

/// Per-entry caps so no single transcript entry can approach the snapshot budget on its own.
const ENTRY_TOOLS_MAX: usize = 200;
const TOOL_VERB_MAX: usize = 64;
const TOOL_TARGET_MAX: usize = 512;
/// Cap for free-text fields outside the transcript (workers, questions, approval) once the
/// snapshot is over budget.
const SQUEEZE_TEXT_MAX: usize = 2048;

/// `attention.text` is cut to this many characters.
const ATTENTION_TEXT_MAX: usize = 160;
/// `attention.recent` keeps this many events.
const ATTENTION_RECENT_MAX: usize = 20;
use super::{
    MAX_DELTAS_BETWEEN_FULL_SAVES, PendingQuestion, QuestionPromptItem, remote_push_key,
};

/// Longest silence towards connected remote peers. When this is due the snapshot is rebuilt, so a
/// change nobody marked is still found; an unchanged one goes out as a sign of life only.
pub(super) const REMOTE_KEEPALIVE_EVERY: Duration = Duration::from_secs(5);
/// How often the usage limits' countdowns ("2h 13m") alone are worth a full snapshot.
const REMOTE_COUNTDOWN_EVERY: Duration = Duration::from_secs(60);

/// Maximum byte cap for accumulated `thought_text` preview on an `AgentTurn` (matches app.rs).
const THOUGHT_TEXT_CAP_BYTES: usize = 24_000;

/// Maximum cached turn-index entries per session before pruning old inactive entries.
const MAX_TURN_HINTS_PER_SESSION: usize = 256;
/// Maximum cached negative lookups per session.
const MAX_MISSING_HINTS_PER_SESSION: usize = 64;

// ---------------------------------------------------------------------------
// 1. Session Save Scheduling (`PersistScheduler`)
// ---------------------------------------------------------------------------

/// Urgency level of pending session persistence work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(super) enum PersistUrgency {
    #[default]
    None = 0,
    /// Streaming crash-safety net (`STREAM_PERSIST_EVERY`, e.g. 4s).
    Streaming = 1,
    /// Discrete edit/lifecycle event debounce (350ms). Takes priority over `Streaming`.
    Debounced = 2,
    /// Flush now (e.g. `RunCompleted` final flush, or a debounce/slow timer that expired
    /// while another save was already in flight).
    Immediate = 3,
}

/// Timer/flush side effects requested by [`PersistScheduler`] for the UI runtime to execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PersistScheduleAction {
    pub arm_fast_timer: bool,
    pub arm_slow_timer: bool,
    pub flush_now: bool,
}

impl PersistScheduleAction {
    const NONE: Self = Self {
        arm_fast_timer: false,
        arm_slow_timer: false,
        flush_now: false,
    };
}

/// Concrete work selected by [`PersistScheduler::plan_flush`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PersistPlan {
    /// Nothing to write (not due, already in flight, or only non-persisted draft ids dirtied).
    None,
    /// Write only the dirty sessions, reusing `storage`'s serialized JSON cache for all others.
    Delta {
        order: Vec<String>,
        dirty_ids: HashSet<String>,
    },
    /// Write all sessions and refresh `storage`'s full JSON cache.
    Full,
}

/// State machine coordinating debounced, streaming, and immediate session persistence.
///
/// Key invariants:
/// - At most one background save runs at a time (`inflight`), preserving generation ordering.
/// - Streaming dirty mutations arriving *while a save is in flight* NEVER bypass
///   `STREAM_PERSIST_EVERY` by re-flushing immediately on completion (prevents back-to-back
///   save storms on large histories).
/// - `Immediate` requests (e.g. `RunCompleted` final flush) and debounced/slow timers that
///   already fired while a save was in flight DO flush immediately when the in-flight save ends.
/// - Single-session mutations dirty only that `session_id`, allowing `storage::snapshot_changes`
///   to avoid cloning/serializing unchanged sessions on the UI and worker threads.
/// - Any failed save marks `all_dirty = true` and schedules a slow retry that writes a full save.
#[derive(Debug, Default)]
pub(super) struct PersistScheduler {
    urgency: PersistUrgency,
    fast_timer_armed: bool,
    slow_timer_armed: bool,
    all_dirty: bool,
    dirty_sessions: HashSet<String>,
    inflight: bool,
    deltas_since_full: u32,
}

impl PersistScheduler {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Remember that `sid` was touched (e.g. by an agent event or background diff refresh)
    /// without scheduling a flush on its own.
    pub(super) fn note_session_dirty(&mut self, sid: &str) {
        if !self.dirty_sessions.contains(sid) {
            self.dirty_sessions.insert(sid.to_string());
        }
    }

    /// Force the next flush to be a full save (e.g. multi-session or control mutations).
    pub(super) fn mark_all_dirty(&mut self) {
        self.all_dirty = true;
    }

    /// Schedule a streaming-cadence save (`STREAM_PERSIST_EVERY`). Does NOT force `all_dirty`
    /// and yields to any higher-priority `Debounced` or `Immediate` request already pending.
    pub(super) fn request_streaming(&mut self, blocked: bool) -> PersistScheduleAction {
        if blocked {
            return PersistScheduleAction::NONE;
        }
        if self.urgency < PersistUrgency::Streaming {
            self.urgency = PersistUrgency::Streaming;
        }
        self.action_for_pending()
    }

    /// Schedule a 350ms debounced save for one specific session (eligible for delta save).
    pub(super) fn request_session_debounced(
        &mut self,
        sid: &str,
        blocked: bool,
    ) -> PersistScheduleAction {
        if blocked {
            return PersistScheduleAction::NONE;
        }
        self.note_session_dirty(sid);
        if self.urgency < PersistUrgency::Debounced {
            self.urgency = PersistUrgency::Debounced;
        }
        self.action_for_pending()
    }

    /// Schedule a 350ms debounced full save (used when multiple sessions or list structure may
    /// have changed, e.g. deletion or control mutations).
    pub(super) fn request_all_debounced(&mut self, blocked: bool) -> PersistScheduleAction {
        if blocked {
            return PersistScheduleAction::NONE;
        }
        self.all_dirty = true;
        if self.urgency < PersistUrgency::Debounced {
            self.urgency = PersistUrgency::Debounced;
        }
        self.action_for_pending()
    }

    /// Request an immediate final flush for one specific session (e.g. `RunCompleted`), still
    /// eligible for delta persistence when `delta_possible` holds.
    pub(super) fn request_immediate_session(
        &mut self,
        sid: &str,
        blocked: bool,
    ) -> PersistScheduleAction {
        if blocked {
            self.clear_all();
            return PersistScheduleAction::NONE;
        }
        self.note_session_dirty(sid);
        self.urgency = PersistUrgency::Immediate;
        self.action_for_pending()
    }

    /// Called when the 350ms debounce timer fires.
    pub(super) fn on_fast_timer_fired(&mut self) -> PersistScheduleAction {
        self.fast_timer_armed = false;
        if self.urgency >= PersistUrgency::Debounced {
            self.urgency = PersistUrgency::Immediate;
            return self.action_for_pending();
        }
        PersistScheduleAction::NONE
    }

    /// Called when the `STREAM_PERSIST_EVERY` slow timer fires.
    pub(super) fn on_slow_timer_fired(&mut self) -> PersistScheduleAction {
        self.slow_timer_armed = false;
        if self.urgency >= PersistUrgency::Streaming {
            self.urgency = PersistUrgency::Immediate;
            return self.action_for_pending();
        }
        PersistScheduleAction::NONE
    }

    /// Selects and starts the next background save if due and none is currently in flight.
    ///
    /// `has_any_dirty_in_sessions`: true if at least one id in `dirty_ids` exists in `order`.
    /// When `!all_dirty` and no persisted session was actually dirtied (e.g. only an unpromoted
    /// `draft_session` received events), returns `PersistPlan::None` without writing disk.
    pub(super) fn begin_flush<F>(
        &mut self,
        blocked: bool,
        order: Vec<String>,
        delta_possible: F,
    ) -> PersistPlan
    where
        F: FnOnce(&[String], &HashSet<String>) -> bool,
    {
        if self.urgency < PersistUrgency::Immediate {
            return PersistPlan::None;
        }
        if blocked {
            self.clear_all();
            return PersistPlan::None;
        }
        if self.inflight {
            return PersistPlan::None;
        }

        self.urgency = PersistUrgency::None;
        let dirty_ids = std::mem::take(&mut self.dirty_sessions);
        let was_all = std::mem::replace(&mut self.all_dirty, false);

        if !was_all {
            let any_persisted_dirty = order.iter().any(|id| dirty_ids.contains(id));
            if !any_persisted_dirty {
                return PersistPlan::None;
            }
        }

        let use_delta = !was_all
            && !dirty_ids.is_empty()
            && self.deltas_since_full < MAX_DELTAS_BETWEEN_FULL_SAVES
            && delta_possible(&order, &dirty_ids);

        self.inflight = true;
        if use_delta {
            self.deltas_since_full += 1;
            PersistPlan::Delta { order, dirty_ids }
        } else {
            self.deltas_since_full = 0;
            PersistPlan::Full
        }
    }

    /// Called when the background save finishes successfully.
    ///
    /// Only flushes immediately if pending urgency is `Immediate` (e.g. `RunCompleted` or an
    /// already-expired timer). Pending `Streaming` or `Debounced` work respects its timer!
    pub(super) fn on_flush_ok(&mut self) -> PersistScheduleAction {
        self.inflight = false;
        self.action_for_pending()
    }

    /// Called when the background save fails: forces the retry to be a full save on the slow
    /// cadence (preserving existing recovery behavior).
    pub(super) fn on_flush_err(&mut self) -> PersistScheduleAction {
        self.inflight = false;
        self.all_dirty = true;
        if self.urgency < PersistUrgency::Streaming {
            self.urgency = PersistUrgency::Streaming;
        }
        self.action_for_pending()
    }

    /// Called after a synchronous unconditional full save (`save_sessions_now` on quit/drop).
    pub(super) fn on_sync_full_save_result(&mut self, ok: bool) {
        self.urgency = PersistUrgency::None;
        if ok {
            self.all_dirty = false;
            self.dirty_sessions.clear();
            self.deltas_since_full = 0;
        }
    }

    fn clear_all(&mut self) {
        self.urgency = PersistUrgency::None;
        self.all_dirty = false;
        self.dirty_sessions.clear();
    }

    fn action_for_pending(&mut self) -> PersistScheduleAction {
        match self.urgency {
            PersistUrgency::None => PersistScheduleAction::NONE,
            PersistUrgency::Immediate => PersistScheduleAction {
                arm_fast_timer: false,
                arm_slow_timer: false,
                flush_now: !self.inflight,
            },
            PersistUrgency::Debounced => {
                if self.fast_timer_armed {
                    PersistScheduleAction::NONE
                } else {
                    self.fast_timer_armed = true;
                    PersistScheduleAction {
                        arm_fast_timer: true,
                        arm_slow_timer: false,
                        flush_now: false,
                    }
                }
            }
            PersistUrgency::Streaming => {
                if self.slow_timer_armed {
                    PersistScheduleAction::NONE
                } else {
                    self.slow_timer_armed = true;
                    PersistScheduleAction {
                        arm_fast_timer: false,
                        arm_slow_timer: true,
                        flush_now: false,
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Event Batch Coalescing (`coalesce_agent_events`)
// ---------------------------------------------------------------------------

/// Coalesces consecutive high-frequency streaming deltas in a drained batch while preserving
/// exact ordering and paragraph-break semantics.
///
/// Safe merges:
/// - Consecutive `TextDelta` for the same `(session_id, node_id)` are concatenated UNLESS
///   `prev.delta` is whitespace-only and `next.delta` is non-whitespace (where a pending
///   paragraph break from `text_break_pending` must fire *between* them, not before `prev`).
/// - Consecutive `ThinkingState { active: true }` for the same `(session_id, node_id)` merge
///   their optional thought text deltas (capped at `THOUGHT_TEXT_CAP_BYTES` so huge thinking
///   streams never allocate unbounded buffers).
pub(super) fn coalesce_agent_events(batch: Vec<AgentEvent>) -> Vec<AgentEvent> {
    if batch.len() <= 1 {
        return batch;
    }
    let mut out: Vec<AgentEvent> = Vec::with_capacity(batch.len());
    for ev in batch {
        match (out.last_mut(), ev) {
            (
                Some(AgentEvent::TextDelta {
                    session_id: ps,
                    node_id: pn,
                    delta: pd,
                }),
                AgentEvent::TextDelta {
                    session_id: ns,
                    node_id: nn,
                    delta: nd,
                },
            ) if *ps == ns
                && *pn == nn
                && (!pd.trim().is_empty() || nd.trim().is_empty()) =>
            {
                pd.push_str(&nd);
            }
            (
                Some(AgentEvent::ThinkingState {
                    session_id: ps,
                    node_id: pn,
                    active: true,
                    delta: pd,
                }),
                AgentEvent::ThinkingState {
                    session_id: ns,
                    node_id: nn,
                    active: true,
                    delta: nd,
                },
            ) if *ps == ns && *pn == nn => {
                if let Some(next_d) = nd {
                    match pd {
                        Some(prev_d) => {
                            if prev_d.len() < THOUGHT_TEXT_CAP_BYTES {
                                prev_d.push_str(&next_d);
                            }
                        }
                        None => {
                            *pd = Some(next_d);
                        }
                    }
                }
            }
            (_, ev) => out.push(ev),
        }
    }
    out
}

/// Returns true when `ev` is a read-only `RemoteCommand` that never mutates persisted sessions.
pub(super) fn is_readonly_remote_command(ev: &AgentEvent) -> bool {
    matches!(
        ev,
        AgentEvent::RemoteCommand { action, .. }
            if ["state", "upload_file", "view_session", "folders", "diff_files", "diff_file", "tool_details", "media"]
                .iter()
                .any(|a| action.trim().eq_ignore_ascii_case(a))
    )
}

// ---------------------------------------------------------------------------
// 3. O(1) Session / Active-Turn / Break Lookup Cache
// ---------------------------------------------------------------------------

#[derive(Default)]
struct SessionEventCache {
    /// `entry_id -> entry index hint` in `sess.entries`.
    turn_idx: HashMap<String, usize>,
    /// Negative cache: `entry_id -> entries.len()` when last confirmed absent.
    missing_turn_len: HashMap<String, usize>,
}

/// Verified, self-healing O(1) lookup cache for high-frequency agent events.
#[derive(Default)]
pub(super) struct EventLookupCache {
    session_idx: HashMap<String, usize>,
    by_session: HashMap<String, SessionEventCache>,
    text_break_pending: Vec<(String, String)>,
}

impl EventLookupCache {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// O(1) verified lookup of a session's index in `sessions`, self-healing on reorder/insert/delete.
    pub(super) fn find_session_index(&mut self, sessions: &[Session], sid: &str) -> Option<usize> {
        if let Some(&idx) = self.session_idx.get(sid) {
            if sessions.get(idx).is_some_and(|s| s.id == sid) {
                return Some(idx);
            }
        }
        let idx = sessions.iter().position(|s| s.id == sid)?;
        if self.session_idx.len() > sessions.len().saturating_mul(2).max(64) {
            self.session_idx.clear();
        }
        self.session_idx.insert(sid.to_string(), idx);
        Some(idx)
    }

    /// Drop all cached hints for a deleted session.
    pub(super) fn forget_session(&mut self, sid: &str) {
        self.session_idx.remove(sid);
        self.by_session.remove(sid);
        self.text_break_pending.retain(|(s, _)| s != sid);
    }

    /// Record the exact index of a newly added `AgentTurn` (called on `StageStarted`).
    pub(super) fn record_turn_index(&mut self, sid: &str, entry_id: &str, idx: usize) {
        if entry_id.is_empty() {
            return;
        }
        let sc = self.by_session.entry(sid.to_string()).or_default();
        if sc.turn_idx.len() >= MAX_TURN_HINTS_PER_SESSION && !sc.turn_idx.contains_key(entry_id) {
            sc.turn_idx.clear();
        }
        sc.turn_idx.insert(entry_id.to_string(), idx);
        sc.missing_turn_len.remove(entry_id);
    }

    /// Shift cached entry indices >= `at` up by `count` after an in-place `entries.insert`.
    pub(super) fn on_entries_inserted(&mut self, sid: &str, at: usize, count: usize) {
        if count == 0 {
            return;
        }
        if let Some(sc) = self.by_session.get_mut(sid) {
            for idx in sc.turn_idx.values_mut() {
                if *idx >= at {
                    *idx += count;
                }
            }
            sc.missing_turn_len.clear();
        }
    }

    /// Invalidate cached entry indices for `sid` after truncation/removal.
    pub(super) fn invalidate_session_entries(&mut self, sid: &str) {
        if let Some(sc) = self.by_session.get_mut(sid) {
            sc.turn_idx.clear();
            sc.missing_turn_len.clear();
        }
    }

    /// O(1) verified lookup of the newest `FlightEntry::AgentTurn` with `id == entry_id`.
    ///
    /// - Immediately returns `None` for empty `entry_id` (e.g. orchestrator worker `TokenUsage`
    ///   events which intentionally pass `node_id: ""`), eliminating full-history scans.
    /// - Uses the verified index hint on hit, or negative miss cache when unchanged.
    /// - Self-heals via reverse scan on miss.
    pub(super) fn find_turn_index(
        &mut self,
        sid: &str,
        entries: &[FlightEntry],
        entry_id: &str,
    ) -> Option<usize> {
        if entry_id.is_empty() {
            return None;
        }
        if let Some(sc) = self.by_session.get(sid) {
            if let Some(&idx) = sc.turn_idx.get(entry_id) {
                if matches!(entries.get(idx), Some(FlightEntry::AgentTurn { id, .. }) if id == entry_id)
                {
                    return Some(idx);
                }
            }
            if sc.missing_turn_len.get(entry_id).copied() == Some(entries.len()) {
                return None;
            }
        }

        let found = entries
            .iter()
            .rposition(|e| matches!(e, FlightEntry::AgentTurn { id, .. } if id == entry_id));
        let sc = self.by_session.entry(sid.to_string()).or_default();
        match found {
            Some(idx) => {
                if sc.turn_idx.len() >= MAX_TURN_HINTS_PER_SESSION
                    && !sc.turn_idx.contains_key(entry_id)
                {
                    sc.turn_idx.clear();
                }
                sc.turn_idx.insert(entry_id.to_string(), idx);
                sc.missing_turn_len.remove(entry_id);
                Some(idx)
            }
            None => {
                sc.turn_idx.remove(entry_id);
                if sc.missing_turn_len.len() >= MAX_MISSING_HINTS_PER_SESSION
                    && !sc.missing_turn_len.contains_key(entry_id)
                {
                    sc.missing_turn_len.clear();
                }
                sc.missing_turn_len
                    .insert(entry_id.to_string(), entries.len());
                None
            }
        }
    }

    /// Allocation-free check-and-insert for paragraph break tracking.
    pub(super) fn set_text_break_pending(&mut self, sid: &str, node_id: &str) {
        if self
            .text_break_pending
            .iter()
            .any(|(s, n)| s == sid && n == node_id)
        {
            return;
        }
        self.text_break_pending
            .push((sid.to_string(), node_id.to_string()));
    }

    /// Allocation-free check-and-remove for paragraph break tracking.
    pub(super) fn take_text_break_pending(&mut self, sid: &str, node_id: &str) -> bool {
        if self.text_break_pending.is_empty() {
            return false;
        }
        if let Some(pos) = self
            .text_break_pending
            .iter()
            .position(|(s, n)| s == sid && n == node_id)
        {
            self.text_break_pending.swap_remove(pos);
            true
        } else {
            false
        }
    }

    /// Clears pending break markers for one session whose `node_id` satisfies `pred`.
    pub(super) fn clear_text_breaks_where(&mut self, sid: &str, pred: impl Fn(&str) -> bool) {
        if self.text_break_pending.is_empty() {
            return;
        }
        self.text_break_pending
            .retain(|(s, n)| !(s == sid && pred(n)));
    }

    /// Clears pending break markers for one session whose `node_id` starts with `prefix`.
    pub(super) fn clear_text_breaks_for_prefix(&mut self, sid: &str, prefix: &str) {
        if self.text_break_pending.is_empty() {
            return;
        }
        self.text_break_pending
            .retain(|(s, n)| !(s == sid && n.starts_with(prefix)));
    }
}

// ---------------------------------------------------------------------------
// 4. Remote Snapshot Tracker & Single-Pass Borrowed JSON Serializer
// ---------------------------------------------------------------------------

/// Tracks remote push deduplication, idle tick skipping, and cached `sessions` summary JSON.
#[derive(Default)]
pub(super) struct RemoteSnapshotTracker {
    dirty_gen: u64,
    last_built_gen: u64,
    last_peers_hash: u64,
    last_snapshot_hash: u64,
    last_countdown_hash: u64,
    /// When anything was last sent, a sign of life included.
    last_push_at: Option<Instant>,
    last_snapshot_at: Option<Instant>,
    sessions_summary_cache: Option<String>,
    sessions_summary_dirty: bool,
    /// Latest attention event (see [`Attention`]); `seq` only ever grows.
    attention: Attention,
    /// Per-session state seen on the previous observation (attention diffing).
    seen: HashMap<String, SeenSession>,
}

/// What the attention observer remembers about one session.
#[derive(Clone, Default)]
struct SeenSession {
    approval: Option<String>,
    question: bool,
    running: bool,
}

/// The attention event (if any) a session's change from `prev` to now amounts to. Pure.
fn attention_events(
    prev: &SeenSession,
    s: &Session,
    running: bool,
    question: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some(req) = &s.pending_approval {
        if prev.approval.as_deref() != Some(req.id.as_str()) {
            let what = if req.title.trim().is_empty() {
                &req.command
            } else {
                &req.title
            };
            out.push(("approval", single_line(what, ATTENTION_TEXT_MAX)));
        }
    }
    if let Some(q) = question {
        if !prev.question {
            let text = if q.trim().is_empty() {
                "Waiting for your answer"
            } else {
                q
            };
            out.push(("question", single_line(text, ATTENTION_TEXT_MAX)));
        }
    }
    if prev.running && !running && !s.stopped_by_user {
        if super::last_turn_has_error(&s.entries) {
            let err = s
                .entries
                .iter()
                .rev()
                .find_map(|e| match e {
                    FlightEntry::SystemNote {
                        text,
                        is_error: true,
                    } if !text.starts_with(crate::model::WORKER_ERROR_PREFIX) => Some(text.as_str()),
                    _ => None,
                })
                .unwrap_or("Run failed");
            out.push(("run_failed", single_line(err, ATTENTION_TEXT_MAX)));
        } else {
            let last = remote_visible_entries(&s.entries).rev().find_map(|e| match e {
                FlightEntry::AgentTurn { body, .. } => body
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty()),
                _ => None,
            });
            out.push((
                "run_finished",
                single_line(last.unwrap_or("Run finished"), ATTENTION_TEXT_MAX),
            ));
        }
    }
    out
}

impl RemoteSnapshotTracker {
    pub(super) fn new() -> Self {
        Self {
            dirty_gen: 1,
            sessions_summary_dirty: true,
            attention: Attention {
                epoch: uuid::Uuid::new_v4().to_string(),
                ..Attention::default()
            },
            ..Self::default()
        }
    }

    pub(super) fn attention(&self) -> &Attention {
        &self.attention
    }

    /// Diffs every session against the previous call and records approval / question /
    /// run-finished / run-failed events (any session, not only the active one). Returns true when
    /// something new happened, so the caller wakes the push immediately. The first sight of a
    /// session only sets its baseline: nothing is reported for state that already existed.
    pub(super) fn observe_attention(
        &mut self,
        sessions: &[Session],
        is_running: &dyn Fn(&str) -> bool,
        question_of: &dyn Fn(&str) -> Option<String>,
    ) -> bool {
        let mut changed = false;
        for s in sessions {
            let running = is_running(&s.id);
            let question = question_of(&s.id);
            let now = SeenSession {
                approval: s.pending_approval.as_ref().map(|r| r.id.clone()),
                question: question.is_some(),
                running,
            };
            let prev = self.seen.insert(s.id.clone(), now);
            let Some(prev) = prev else { continue };
            for (kind, text) in attention_events(&prev, s, running, question.as_deref()) {
                let a = &mut self.attention;
                a.seq += 1;
                a.kind = Some(kind);
                a.session_id = s.id.clone();
                a.title = single_line(&s.title, ATTENTION_TEXT_MAX);
                a.text = text;
                a.recent.push_back(AttentionEvent {
                    seq: a.seq,
                    kind,
                    session_id: a.session_id.clone(),
                    title: a.title.clone(),
                    text: a.text.clone(),
                    at_ms: super::remote_cmds::now_epoch_ms(),
                });
                while a.recent.len() > ATTENTION_RECENT_MAX {
                    a.recent.pop_front();
                }
                changed = true;
            }
        }
        if self.seen.len() > sessions.len() {
            self.seen.retain(|id, _| sessions.iter().any(|s| &s.id == id));
        }
        if changed {
            self.mark_dirty();
        }
        changed
    }

    /// Marks that remote-visible state may have changed (active entries, approvals, workers, etc.).
    pub(super) fn mark_dirty(&mut self) {
        self.dirty_gen = self.dirty_gen.wrapping_add(1);
    }

    /// Marks that the `sessions` summary array (list order, titles, branches, running flags, or
    /// timestamps) may have changed and must be re-serialized on the next snapshot build.
    pub(super) fn mark_sessions_summary_dirty(&mut self) {
        self.sessions_summary_dirty = true;
        self.mark_dirty();
    }

    /// Makes the next push a full snapshot: while no remote peer is connected, and when a
    /// connection asks for one.
    pub(super) fn reset_push_dedup(&mut self) {
        // The attention observer keeps its state: events that happen while nobody is connected
        // are still recorded (`attention.recent`).
        self.last_snapshot_hash = 0;
        self.last_peers_hash = 0;
        self.last_push_at = None;
    }

    /// True if the 350ms remote ticker needs to build/hash a snapshot right now.
    ///
    /// Returns `false` on idle ticks when nothing changed, the peer set is unchanged, no turn in
    /// the remote tail has a live thinking timer, and the 5s keepalive has not elapsed.
    pub(super) fn should_build_snapshot(
        &self,
        connected_peers: &[String],
        active_has_live_clock: bool,
        now: Instant,
    ) -> (bool, bool) {
        if connected_peers.is_empty() {
            return (false, false);
        }
        let stale = self
            .last_push_at
            .is_none_or(|t| now.saturating_duration_since(t) >= REMOTE_KEEPALIVE_EVERY);
        let needed = stale
            || active_has_live_clock
            || self.last_snapshot_hash == 0
            || self.dirty_gen != self.last_built_gen
            || hash_peers(connected_peers) != self.last_peers_hash;
        (needed, stale)
    }

    /// Builds (single-pass, zero-`Value`) and hashes the remote snapshot, returning
    /// `Some(json_payload)` ONLY when it differs from the last pushed snapshot. An empty payload is
    /// the sign of life for a connection with nothing new.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn maybe_build_push_payload(
        &mut self,
        sessions: &[Session],
        active: &Session,
        is_running: impl Fn(&str) -> bool,
        reviewing: bool,
        pending_approval_queued: usize,
        pending_q: Option<&PendingQuestion>,
        quotas: &ProviderQuotas,
        gemini_on_ultra: bool,
        connected_peers: &[String],
        now: Instant,
    ) -> Option<String> {
        self.maybe_build_push_payload_with(
            sessions,
            active,
            is_running,
            reviewing,
            pending_approval_queued,
            pending_q,
            quotas,
            gemini_on_ultra,
            connected_peers,
            now,
            &RemoteSnapshotCtx::bare(),
        )
    }

    /// Same as [`Self::maybe_build_push_payload`] with the proto-2 context (queue, activity, ...).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn maybe_build_push_payload_with(
        &mut self,
        sessions: &[Session],
        active: &Session,
        is_running: impl Fn(&str) -> bool,
        reviewing: bool,
        pending_approval_queued: usize,
        pending_q: Option<&PendingQuestion>,
        quotas: &ProviderQuotas,
        gemini_on_ultra: bool,
        connected_peers: &[String],
        now: Instant,
        ctx: &RemoteSnapshotCtx<'_>,
    ) -> Option<String> {
        // Runs every tick (before the idle skip) so an event in a background session wakes the
        // push at once.
        self.observe_attention(sessions, &is_running, ctx.question_of);
        let ctx = &RemoteSnapshotCtx {
            attention: Some(&self.attention),
            ..*ctx
        };
        let active_has_live_clock = active_remote_tail_has_live_thinking(active);
        let (needed, stale) = self.should_build_snapshot(connected_peers, active_has_live_clock, now);
        if !needed {
            return None;
        }
        let force_refresh_sessions = self.sessions_summary_dirty || stale || self.sessions_summary_cache.is_none();
        let payload = serialize_remote_state_snapshot_json_ctx(
            sessions,
            active,
            is_running,
            reviewing,
            pending_approval_queued,
            pending_q,
            quotas,
            gemini_on_ultra,
            &mut self.sessions_summary_cache,
            force_refresh_sessions,
            ctx,
        );
        self.sessions_summary_dirty = false;
        self.last_built_gen = self.dirty_gen;
        let peers_hash = hash_peers(connected_peers);
        self.last_peers_hash = peers_hash;

        // `server_now_ms` is the last key and changes on every build: leave it out of the dedup
        // hash so an unchanged snapshot is still suppressed.
        let hashed = match payload.rfind(",\"server_now_ms\":") {
            Some(i) => &payload[..i],
            None => payload.as_str(),
        };
        let (content, countdowns) = split_countdowns(hashed);
        let key = remote_push_key(content, connected_peers);
        let countdown_due = countdowns != self.last_countdown_hash
            && self
                .last_snapshot_at
                .is_none_or(|t| now.saturating_duration_since(t) >= REMOTE_COUNTDOWN_EVERY);
        let changed = key != self.last_snapshot_hash || countdown_due;
        if !changed && !stale {
            return None;
        }
        self.last_push_at = Some(now);
        if !changed {
            return Some(String::new());
        }
        self.last_snapshot_hash = key;
        self.last_countdown_hash = countdowns;
        self.last_snapshot_at = Some(now);
        Some(payload)
    }
}

/// Hashes a snapshot as (everything else, the limits' `reset` texts, which change every minute).
fn split_countdowns(json: &str) -> (u64, u64) {
    // Inside JSON strings quotes are escaped, so these can only be the real keys.
    let Some((quotas, end)) = json.rfind(",\"quotas\":").and_then(|start| {
        let end = start + json[start..].find(",\"reviewing\":")?;
        Some((&json[start..end], end))
    }) else {
        return (snapshot_json_hash(json), 0);
    };
    let (mut content, mut countdowns) = (String::new(), String::new());
    for part in quotas.split("\"reset\":") {
        // The text before the first key has no value to skip.
        let value = if content.is_empty() { 0 } else { part.find('}').unwrap_or(0) };
        countdowns.push_str(&part[..value]);
        content.push_str(&part[value..]);
    }
    let start = end - quotas.len();
    let hashes = [&json[..start], &content, &json[end..]].map(snapshot_json_hash);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    hashes.hash(&mut h);
    (h.finish(), snapshot_json_hash(&countdowns))
}

/// True when any of the last 40 entries sent to remote peers has an active thinking stopwatch.
pub(super) fn active_remote_tail_has_live_thinking(active: &Session) -> bool {
    remote_visible_entries(&active.entries).rev().take(40).any(|e| {
        matches!(
            e,
            FlightEntry::AgentTurn {
                thinking_started_at: Some(_),
                ..
            }
        )
    })
}

/// Stable-within-process hash over an already-serialized snapshot JSON string.
pub(super) fn snapshot_json_hash(json: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    json.hash(&mut h);
    h.finish()
}

fn hash_peers(peers: &[String]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    peers.hash(&mut h);
    h.finish()
}

#[derive(Serialize)]
struct SessionSummaryWire<'a> {
    id: &'a str,
    title: &'a str,
    project: String,
    branch: &'a str,
    running: bool,
    updated_at: String,
    status: &'static str,
    pinned: bool,
    archived: bool,
    needs_input: bool,
    chat: bool,
    mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<&'a str>,
}

/// A session mode as the phone knows it.
pub(super) fn mode_str(mode: crate::model::SessionMode) -> &'static str {
    use crate::model::SessionMode;
    match mode {
        SessionMode::Build => "build",
        SessionMode::Plan => "plan",
        SessionMode::Research => "research",
        SessionMode::Chat => "chat",
    }
}

fn session_status_label(s: &Session, running: bool) -> &'static str {
    use crate::model::SessionStatus;
    match s.status {
        SessionStatus::NeedsApproval => "needs_approval",
        _ if running => "running",
        SessionStatus::Running => "running",
        SessionStatus::Done => "done",
        SessionStatus::Idle => "idle",
    }
}

#[derive(Serialize)]
pub(super) struct ToolWire<'a> {
    verb: &'a str,
    target: &'a str,
    id: &'a str,
    added: usize,
    removed: usize,
    /// `tool_details` has output or input to show.
    details: bool,
}

/// The pictures among `paths` (the phone fetches each with `media{src}`).
fn picture_paths(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    paths
        .into_iter()
        .filter(|p| crate::media::kind_of(std::path::Path::new(p)) == Some(crate::media::Kind::Picture))
        .collect()
}

#[derive(Serialize)]
#[serde(tag = "kind")]
pub(super) enum EntryWire<'a> {
    #[serde(rename = "prompt")]
    Prompt {
        text: std::borrow::Cow<'a, str>,
        time: String,
        badge: &'a Option<String>,
        id: &'a str,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        media: Vec<String>,
    },
    #[serde(rename = "turn")]
    Turn {
        id: &'a str,
        role: &'a str,
        model: &'a str,
        provider: &'static str,
        effort: &'static str,
        body: std::borrow::Cow<'a, str>,
        duration: &'a str,
        tokens: Option<String>,
        streaming: bool,
        thinking: bool,
        thinking_ms: u64,
        thought_text: &'a str,
        tools: Vec<ToolWire<'a>>,
        body_truncated: bool,
        body_len: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        tokens_per_sec: Option<f32>,
    },
    #[serde(rename = "note")]
    Note {
        text: &'a str,
        is_error: bool,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        media: Vec<String>,
    },
}

/// One transcript entry in its wire shape (shared by the snapshot and `entries_before`).
pub(super) fn entry_wire(e: &FlightEntry) -> EntryWire<'_> {
    match e {
        FlightEntry::Prompt {
            id,
            text,
            timestamp,
            badge,
            ..
        } => EntryWire::Prompt {
            text: match crate::media::plain_prompt(text) {
                std::borrow::Cow::Borrowed(t) => head_str(t, REMOTE_BODY_CAP).into(),
                std::borrow::Cow::Owned(t) => head_str(&t, REMOTE_BODY_CAP).to_string().into(),
            },
            time: timestamp.format("%H:%M").to_string(),
            badge,
            id,
            media: picture_paths(crate::media::prompt_media(text).1.into_iter().map(|m| m.1)),
        },
        FlightEntry::AgentTurn {
            id,
            role,
            model,
            effort,
            body,
            duration_label,
            tokens,
            tokens_per_sec,
            tools,
            streaming,
            thinking,
            thinking_ms,
            thinking_started_at,
            thought_text,
            ..
        } => {
            let live_think_ms = *thinking_ms
                + thinking_started_at
                    .map(|t| t.elapsed().as_millis() as u64)
                    .unwrap_or(0);
            // The phone shows a map as the list of its steps.
            let body = crate::code_map::maps_as_lists(body);
            let body_len = body.len();
            EntryWire::Turn {
                id,
                role,
                model: &model.display_name,
                provider: model.provider.cli_label(),
                effort: effort.label(),
                body: match body {
                    std::borrow::Cow::Borrowed(b) => tail_str(b, REMOTE_BODY_CAP).into(),
                    std::borrow::Cow::Owned(b) => tail_str(&b, REMOTE_BODY_CAP).to_string().into(),
                },
                duration: duration_label,
                tokens: tokens.compact_label(),
                streaming: *streaming,
                thinking: *thinking,
                thinking_ms: live_think_ms,
                thought_text: tail_str(thought_text, REMOTE_BODY_CAP),
                tools: tools
                    .iter()
                    .take(ENTRY_TOOLS_MAX)
                    .map(|t| ToolWire {
                        verb: head_str(&t.verb, TOOL_VERB_MAX),
                        target: head_str(&t.target, TOOL_TARGET_MAX),
                        id: head_str(&t.id, 256),
                        added: t.added,
                        removed: t.removed,
                        details: !t.lines.is_empty(),
                    })
                    .collect(),
                body_truncated: body_len > REMOTE_BODY_CAP,
                body_len,
                tokens_per_sec: tokens_per_sec.map(|v| (v * 10.0).round() / 10.0),
            }
        }
        FlightEntry::SystemNote { text, is_error } => EntryWire::Note {
            text: head_str(crate::media::plain_note(text), REMOTE_BODY_CAP),
            is_error: *is_error,
            media: match crate::media::parse_note(text) {
                Some((files, _)) if !is_error => picture_paths(files),
                _ => Vec::new(),
            },
        },
    }
}

#[derive(Serialize)]
struct WorkerWire<'a> {
    id: &'a str,
    role: &'a str,
    model: &'a str,
    status: &'static str,
    preview: &'a str,
    changed_files: usize,
    task: &'a str,
    duration_ms: u64,
    tokens: u64,
    provider: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    activity: Option<WorkerActivityWire<'a>>,
}

#[derive(Serialize)]
struct NodeWire<'a> {
    role: &'a str,
    model: &'a str,
    effort: &'static str,
    sandbox: &'static str,
    trigger: &'static str,
}

#[derive(Serialize)]
pub(super) struct PendingQuestionItemWire<'a> {
    question: &'a str,
    options: &'a [String],
    multi_select: bool,
    header: &'a str,
    /// Parallel to `options`; may be empty.
    descriptions: &'a [String],
    recommended: Option<usize>,
    /// One per option ("" for none), fetched with `media`. Left out when there are none.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    pictures: &'a [String],
    /// The answer is a key or password: the phone hides what is typed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    secret: bool,
}

impl PendingQuestionItemWire<'_> {
    /// At most `n` options, with their descriptions and the recommendation still in step.
    fn keep_options(&mut self, n: usize) {
        self.options = &self.options[..self.options.len().min(n)];
        self.descriptions = &self.descriptions[..self.descriptions.len().min(n)];
        self.pictures = &self.pictures[..self.pictures.len().min(n)];
        self.recommended = self.recommended.filter(|&i| i < self.options.len());
    }
}

#[derive(Serialize)]
pub(super) struct PendingQuestionWire<'a> {
    id: &'a str,
    active_idx: usize,
    items: Vec<PendingQuestionItemWire<'a>>,
}

impl PendingQuestionWire<'_> {
    pub(super) fn drop_descriptions(&mut self) {
        for it in &mut self.items {
            it.descriptions = &[];
        }
    }
}

/// A side task waiting on its card (its prompt stays on the desktop).
#[derive(Serialize)]
struct SideTaskWire<'a> {
    id: &'a str,
    title: &'a str,
    why: &'a str,
}

pub(super) fn question_wire(pq: &PendingQuestion) -> PendingQuestionWire<'_> {
    PendingQuestionWire {
        id: &pq.id,
        active_idx: pq.active_idx,
        items: pq
            .items
            .iter()
            .map(|it: &QuestionPromptItem| {
                let mut wire = PendingQuestionItemWire {
                    question: &it.question,
                    options: &it.options,
                    multi_select: it.multi_select,
                    header: &it.header,
                    descriptions: &it.descriptions,
                    recommended: it.recommended,
                    pictures: &it.pictures,
                    secret: pq.secret.is_some(),
                };
                // "Choose another folder…" opens a dialog on the desktop, so a phone is not
                // offered it. Answers go by text, so the rest still match.
                if it.header == SWITCH_HEADER && it.options.last().is_some_and(|o| o == SWITCH_OTHER) {
                    wire.keep_options(it.options.len() - 1);
                }
                wire
            })
            .collect(),
    }
}

#[derive(Serialize)]
struct ActiveSessionWire<'a> {
    id: &'a str,
    title: &'a str,
    project: String,
    working_dir: &'a str,
    branch: &'a str,
    entries: Vec<EntryWire<'a>>,
    checklist: &'a [ChecklistItem],
    active_workers: Vec<WorkerWire<'a>>,
    pending_approval: &'a Option<ApprovalRequest>,
    pending_approval_queued: usize,
    pending_question: Option<PendingQuestionWire<'a>>,
    nodes: Vec<NodeWire<'a>>,
    queued: usize,
    context: ContextWire,
    lead: Option<LeadWire<'a>>,
    activity: Option<ActivityWire<'a>>,
    diff: DiffWire<'a>,
    delegated: Vec<DelegatedWire<'a>>,
    truncated_older: bool,
    held: &'a [HeldWire],
    actions: ActionsWire,
    mode: &'static str,
    suggestion: Option<&'a str>,
    side_tasks: Vec<SideTaskWire<'a>>,
    check: Option<&'a CheckWire>,
}

#[derive(Serialize)]
struct QuotaWindowWire {
    used_pct: f32,
    reset: Option<String>,
}

#[derive(Serialize)]
struct ProviderQuotaWire<'a> {
    five_hour: Option<QuotaWindowWire>,
    weekly: Option<QuotaWindowWire>,
    #[serde(skip_serializing_if = "Option::is_none")]
    monthly: Option<QuotaWindowWire>,
    plan: &'a Option<String>,
}

#[derive(Serialize)]
struct QuotasWire<'a> {
    claude: Option<ProviderQuotaWire<'a>>,
    codex: Option<ProviderQuotaWire<'a>>,
    gemini: Option<ProviderQuotaWire<'a>>,
    /// Left out until a Grok account is connected.
    #[serde(skip_serializing_if = "Option::is_none")]
    grok: Option<ProviderQuotaWire<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pace: Vec<PaceWire>,
}

/// A limit that runs out before it resets. `reset` must stay before `runs_out`: `split_countdowns`
/// treats everything from `"reset":` to the closing brace as text that must not cause a push.
#[derive(Serialize)]
struct PaceWire {
    name: &'static str,
    limit: &'static str,
    reset: String,
    runs_out: String,
}

/// Serializes the remote control state snapshot directly to a JSON string in a single pass
/// using borrowed structs (no intermediate `serde_json::Value` DOM trees) and reuses the
/// cached `sessions` summary array when session metadata/order has not changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn serialize_remote_state_snapshot_json(
    sessions: &[Session],
    active: &Session,
    is_running: impl Fn(&str) -> bool,
    reviewing: bool,
    pending_approval_queued: usize,
    pending_q: Option<&PendingQuestion>,
    quotas: &ProviderQuotas,
    gemini_on_ultra: bool,
    sessions_summary_cache: &mut Option<String>,
    force_refresh_sessions: bool,
) -> String {
    serialize_remote_state_snapshot_json_ctx(
        sessions,
        active,
        is_running,
        reviewing,
        pending_approval_queued,
        pending_q,
        quotas,
        gemini_on_ultra,
        sessions_summary_cache,
        force_refresh_sessions,
        &RemoteSnapshotCtx::bare(),
    )
}

/// The single snapshot serializer (proto 2). `app.rs`'s `state` command parses this output, so
/// there is no second implementation to keep in step.
#[allow(clippy::too_many_arguments)]
pub(super) fn serialize_remote_state_snapshot_json_ctx(
    sessions: &[Session],
    active: &Session,
    is_running: impl Fn(&str) -> bool,
    reviewing: bool,
    pending_approval_queued: usize,
    pending_q: Option<&PendingQuestion>,
    quotas: &ProviderQuotas,
    gemini_on_ultra: bool,
    sessions_summary_cache: &mut Option<String>,
    force_refresh_sessions: bool,
    ctx: &RemoteSnapshotCtx<'_>,
) -> String {
    if force_refresh_sessions || sessions_summary_cache.is_none() {
        // Pinned first (stable, so the existing most-recent-first order is kept inside each
        // group), capped, with the active session always kept.
        let mut ordered: Vec<&Session> = sessions
            .iter()
            .filter(|s| s.pinned)
            .chain(sessions.iter().filter(|s| !s.pinned))
            .collect();
        if ordered.len() > REMOTE_SESSIONS_CAP {
            let active_pos = ordered.iter().position(|s| s.id == active.id);
            let active_ref = active_pos.map(|p| ordered[p]);
            ordered.truncate(REMOTE_SESSIONS_CAP);
            if let (Some(p), Some(a)) = (active_pos, active_ref) {
                if p >= REMOTE_SESSIONS_CAP {
                    ordered[REMOTE_SESSIONS_CAP - 1] = a;
                }
            }
        }
        let summaries: Vec<SessionSummaryWire<'_>> = ordered
            .into_iter()
            .map(|s| {
                let running = is_running(&s.id);
                SessionSummaryWire {
                    id: &s.id,
                    title: &s.title,
                    project: s.project_name(),
                    branch: &s.branch,
                    running,
                    updated_at: s.updated_at.to_rfc3339(),
                    status: session_status_label(s, running),
                    pinned: s.pinned,
                    archived: s.archived,
                    needs_input: (ctx.question_of)(&s.id).is_some(),
                    chat: s.chat,
                    mode: mode_str(s.mode()),
                    parent_id: s.parent_id.as_deref(),
                }
            })
            .collect();
        *sessions_summary_cache = Some(
            serde_json::to_string(&summaries).unwrap_or_else(|_| "[]".to_string()),
        );
    }
    let sessions_json = sessions_summary_cache.as_deref().unwrap_or("[]");

    let active_sid = active.id.as_str();
    let running = is_running(active_sid);

    // Delegated worker bubbles and their failure notes are display-only: never sent to the phone
    // as entries (they travel in `delegated`).
    let mut visible: Vec<&FlightEntry> = remote_visible_entries(&active.entries)
        .rev()
        .take(40)
        .collect();
    visible.reverse();
    let entries: Vec<EntryWire<'_>> = visible.into_iter().map(entry_wire).collect();

    let approval_pending = active.pending_approval.is_some();
    let lead = ctx
        .activity
        .map(|l| build_lead(l, approval_pending, ctx.now));
    let activity = ctx.activity.map(|l| build_activity(l, ctx.now));

    // Owned copy of a size-capped approval card (only filled when over budget).
    #[allow(unused_assignments)]
    let mut approval_store: Option<ApprovalRequest> = None;
    let mut active_session = ActiveSessionWire {
        id: &active.id,
        title: &active.title,
        project: active.project_name(),
        working_dir: &active.working_dir,
        branch: &active.branch,
        entries,
        checklist: &active.checklist,
        active_workers: active
            .active_workers
            .iter()
            .map(|w| WorkerWire {
                id: &w.id,
                role: &w.role,
                model: &w.model_name,
                status: w.status.label(),
                preview: &w.preview,
                changed_files: w.changed_files.len(),
                task: &w.task,
                duration_ms: w.duration_ms,
                tokens: w.tokens.total(),
                provider: w.provider.cli_label(),
                activity: worker_activity_wire(w),
            })
            .collect(),
        pending_approval: &active.pending_approval,
        pending_approval_queued,
        pending_question: pending_q.map(question_wire),
        nodes: active
            .nodes
            .iter()
            .map(|n| NodeWire {
                role: &n.role,
                model: &n.model.display_name,
                effort: n.effort.label(),
                sandbox: n.sandbox.label(),
                trigger: n.trigger.label(),
            })
            .collect(),
        queued: ctx.queued,
        context: build_context(active),
        lead,
        activity,
        diff: build_diff(&active.diffs),
        delegated: build_delegated(&active.entries),
        truncated_older: false,
        held: ctx.held,
        actions: ctx.actions,
        mode: mode_str(active.mode()),
        suggestion: ctx.suggestion,
        side_tasks: active
            .side_tasks
            .iter()
            .map(|t| SideTaskWire { id: &t.id, title: &t.title, why: &t.why })
            .collect(),
        check: ctx.check,
    };

    // The same alerts the usage card shows (see `render_usage_limits_card`).
    let now = chrono::Local::now();
    let pace = [
        (Provider::Anthropic, "Claude"),
        (Provider::OpenAI, "Codex"),
        (Provider::Google, "Gemini"),
        (Provider::XAi, "Grok"),
    ]
    .into_iter()
    .filter(|(p, _)| !(gemini_on_ultra && *p == Provider::Google))
    .filter_map(|(p, name)| {
        let a = quotas.get(p)?.pace_alert(now)?;
        Some(PaceWire { name, limit: a.limit, reset: a.resets, runs_out: a.runs_out })
    })
    .collect();

    let map_quota = |p: Provider| -> Option<ProviderQuotaWire<'_>> {
        quotas.get(p).map(|q| ProviderQuotaWire {
            five_hour: q.five_hour.as_ref().and_then(|w| w.unexpired()).map(|w| QuotaWindowWire {
                used_pct: w.used_pct.round(),
                reset: w.reset_countdown(),
            }),
            weekly: q.weekly.as_ref().and_then(|w| w.unexpired()).map(|w| QuotaWindowWire {
                used_pct: w.used_pct.round(),
                reset: w.reset_countdown(),
            }),
            monthly: q.monthly.as_ref().and_then(|w| w.unexpired()).map(|w| QuotaWindowWire {
                used_pct: w.used_pct.round(),
                reset: w.reset_countdown(),
            }),
            plan: &q.plan_label,
        })
    };
    let quotas_wire = QuotasWire {
        claude: map_quota(Provider::Anthropic),
        codex: map_quota(Provider::OpenAI),
        gemini: if gemini_on_ultra {
            None
        } else {
            map_quota(Provider::Google)
        },
        grok: map_quota(Provider::XAi),
        pace,
    };

    let active_sid_json = serde_json::to_string(active_sid).unwrap_or_else(|_| "\"\"".into());
    let quotas_json = serde_json::to_string(&quotas_wire).unwrap_or_else(|_| "{}".into());

    // Budget: drop the oldest entries until the whole line fits. Sizing is skipped (it costs a
    // counting pass) while the raw text is far below the budget even if every byte were escaped.
    // This is a hard cap on everything that is serialized, not just entry text: the line is
    // measured once; only when it is over budget do the squeeze stages run (cap free text, then
    // drop secondary sections, then, as a last resort, a minimal snapshot).
    let default_attention = Attention::default();
    let attention_json = serde_json::to_string(ctx.attention.unwrap_or(&default_attention))
        .unwrap_or_else(|_| "{}".into());
    let mut sessions_json: &str = sessions_json;
    let desktop_sid_json = serde_json::to_string(ctx.desktop_id.unwrap_or(active_sid))
        .unwrap_or_else(|_| "\"\"".into());
    let mut needs_you_json: &str = ctx.needs_you;
    let fixed_len = quotas_json.len()
        + active_sid_json.len()
        + desktop_sid_json.len()
        + attention_json.len()
        + 1024;
    let needs_you_len = needs_you_json.len();
    let others_len = |sessions: &str| sessions.len() + fixed_len + needs_you_len;
    let mut active_session_json =
        serde_json::to_string(&active_session).unwrap_or_else(|_| "{}".into());
    if active_session_json.len() + others_len(sessions_json) > REMOTE_SNAPSHOT_BUDGET {
        let all = std::mem::take(&mut active_session.entries);
        let half = REMOTE_SNAPSHOT_BUDGET / 2;
        // Stage 1: cap the free-text fields outside the transcript.
        if json_len(&active_session) + others_len(sessions_json) > half {
            active_session.title = head_str(active_session.title, 512);
            active_session.working_dir = head_str(active_session.working_dir, 512);
            active_session.branch = head_str(active_session.branch, 512);
            active_session.active_workers.truncate(32);
            for w in &mut active_session.active_workers {
                w.id = head_str(w.id, 128);
                w.role = head_str(w.role, 128);
                w.model = head_str(w.model, 128);
                w.preview = head_str(w.preview, SQUEEZE_TEXT_MAX);
                w.task = head_str(w.task, SQUEEZE_TEXT_MAX);
                w.activity = None;
            }
            if let Some(a) = active.pending_approval.as_ref() {
                let mut c = a.clone();
                c.id = head_str(&a.id, 256).to_string();
                c.title = head_str(&a.title, 512).to_string();
                c.command = head_str(&a.command, REMOTE_COMMAND_CAP).to_string();
                if c.command.len() < a.command.len() {
                    c.command.push_str("\n[cut: approve this on the desktop]");
                }
                c.origin = head_str(&a.origin, 512).to_string();
                approval_store = Some(c);
                active_session.pending_approval = &approval_store;
            }
            if let Some(q) = active_session.pending_question.as_mut() {
                q.items.truncate(16);
                for it in &mut q.items {
                    it.question = head_str(it.question, SQUEEZE_TEXT_MAX);
                    it.keep_options(20);
                }
            }
            active_session.checklist = &active_session.checklist[..active_session.checklist.len().min(100)];
        }
        // Stage 2: drop the secondary sections (all of them derived/optional for the phone).
        if json_len(&active_session) + others_len(sessions_json) > half {
            active_session.delegated.clear();
            active_session.activity = None;
            active_session.lead = None;
            active_session.active_workers.clear();
            active_session.held = &[];
            active_session.checklist = &[];
            active_session.nodes.clear();
            active_session.diff = build_diff(&[]);
            active_session.side_tasks.clear();
            active_session.suggestion = None;
            active_session.check = None;
            if let Some(q) = active_session.pending_question.as_mut() {
                for it in &mut q.items {
                    it.keep_options(0);
                }
            }
        }
        // Stage 3 (last resort): a minimal but valid snapshot. Approval/question were capped in
        // stage 1, so what is left is bounded by construction.
        let mut fixed = json_len(&active_session) + others_len(sessions_json);
        if fixed > REMOTE_SNAPSHOT_BUDGET {
            fixed -= needs_you_json.len() - 2;
            needs_you_json = "[]";
        }
        if fixed > REMOTE_SNAPSHOT_BUDGET {
            sessions_json = "[]";
            active_session.pending_question = None;
            active_session.title = head_str(active_session.title, 64);
            // `needs_you` is already "[]" here.
            fixed = json_len(&active_session) + others_len(sessions_json) - needs_you_len + 2;
        }
        let sizes: Vec<usize> = all.iter().map(|e| json_len(e) + 1).collect();
        let mut total: usize = sizes.iter().sum::<usize>() + fixed;
        let mut drop_n = 0usize;
        while total > REMOTE_SNAPSHOT_BUDGET && drop_n < all.len() {
            total -= sizes[drop_n];
            drop_n += 1;
        }
        active_session.entries = all.into_iter().skip(drop_n).collect();
        active_session.truncated_older = drop_n > 0;
        active_session_json =
            serde_json::to_string(&active_session).unwrap_or_else(|_| "{}".into());
    }

    let mut out = String::with_capacity(
        sessions_json.len() + active_session_json.len() + quotas_json.len() + needs_you_json.len() + 256,
    );
    out.push_str("{\"active_session\":");
    out.push_str(&active_session_json);
    out.push_str(",\"active_session_id\":");
    out.push_str(&active_sid_json);
    out.push_str(",\"plan_mode\":");
    out.push_str(if active.plan_mode { "true" } else { "false" });
    out.push_str(",\"quotas\":");
    out.push_str(&quotas_json);
    out.push_str(",\"reviewing\":");
    out.push_str(if reviewing { "true" } else { "false" });
    out.push_str(",\"running\":");
    out.push_str(if running { "true" } else { "false" });
    out.push_str(",\"sessions\":");
    out.push_str(sessions_json);
    out.push_str(",\"stopped_by_user\":");
    out.push_str(if active.can_continue() { "true" } else { "false" });
    out.push_str(",\"bypass\":");
    out.push_str(if ctx.bypass { "true" } else { "false" });
    out.push_str(",\"attention\":");
    out.push_str(&attention_json);
    out.push_str(",\"proto\":");
    out.push_str(&REMOTE_PROTO.to_string());
    out.push_str(",\"caps\":");
    out.push_str(&serde_json::to_string(&REMOTE_CAPS).unwrap_or_else(|_| "[]".into()));
    out.push_str(",\"desktop_session_id\":");
    out.push_str(&desktop_sid_json);
    out.push_str(",\"needs_you\":");
    out.push_str(needs_you_json);
    // Keep this the LAST key: the push dedup hash ignores everything from here on.
    out.push_str(",\"server_now_ms\":");
    out.push_str(&ctx.now_ms.to_string());
    out.push('}');
    out
}

// ---------------------------------------------------------------------------
// 5. Streaming-to-UI Repaint Coalescing (`EventNotifyScheduler`)
// ---------------------------------------------------------------------------

/// Minimum interval between throttled streaming UI repaints (~60 Hz target).
/// Immediate events (stage transitions, first visible text token, tool cards, approvals,
/// run completion) bypass this cooldown completely.
pub(super) const EVENT_NOTIFY_COOLDOWN: Duration = Duration::from_millis(16);

/// Action returned by [`EventNotifyScheduler::on_batch`] for the UI event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotifyPlan {
    /// No visible state changed; skip `cx.notify()` and do not consume cooldown budget.
    Skip,
    /// Repaint immediately on this batch.
    Now,
    /// Repaint after cooldown; spawn a timer for `delay` ONLY when `Some(delay)`.
    /// `None` means a timer is already armed and will repaint when it fires.
    Defer(Option<Duration>),
}

/// Schedules streaming UI repaints with exact remaining-cooldown timers (avoiding fixed-delay
/// double-waits) and zero-cost skipping of non-visual bookkeeping or background-session batches.
#[derive(Debug, Default)]
pub(super) struct EventNotifyScheduler {
    pending: bool,
    last_notify: Option<Instant>,
    timer_scheduled: bool,
}

impl EventNotifyScheduler {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn on_batch(
        &mut self,
        needs_immediate: bool,
        any_visible: bool,
        now: Instant,
    ) -> NotifyPlan {
        if !needs_immediate && !any_visible {
            return NotifyPlan::Skip;
        }
        let remaining = self
            .last_notify
            .map(|t| EVENT_NOTIFY_COOLDOWN.saturating_sub(now.saturating_duration_since(t)))
            .unwrap_or(Duration::ZERO);
        if needs_immediate || remaining.is_zero() {
            self.pending = false;
            self.last_notify = Some(now);
            NotifyPlan::Now
        } else {
            self.pending = true;
            if !self.timer_scheduled {
                self.timer_scheduled = true;
                NotifyPlan::Defer(Some(remaining))
            } else {
                NotifyPlan::Defer(None)
            }
        }
    }

    /// Called when the deferred repaint timer fires. Returns `true` when `cx.notify()` should run.
    pub(super) fn on_timer_fired(&mut self, now: Instant) -> bool {
        self.timer_scheduled = false;
        if self.pending {
            self.pending = false;
            self.last_notify = Some(now);
            true
        } else {
            false
        }
    }
}

/// True when a non-immediate `AgentEvent` can change visible pixels in the active session.
/// Internal bookkeeping events (`MemoryBound`, `PreambleRecorded`, `PreTurnTiming`, `StageTiming`)
/// and high-frequency streaming events targeting non-active sessions return `false`, preventing
/// pointless active-window repaints and avoiding throttling the active session's next token.
pub(super) fn event_is_visible_for_active(ev: &AgentEvent, active_sid: &str) -> bool {
    match ev {
        AgentEvent::TextDelta { session_id, .. }
        | AgentEvent::ThinkingState { session_id, .. }
        | AgentEvent::TokenUsage { session_id, .. }
        | AgentEvent::ContextSize { session_id, .. }
        | AgentEvent::WorkersUpdated { session_id, .. }
        | AgentEvent::BackgroundWaveUpdated { session_id, .. }
        | AgentEvent::ToolEnded { session_id, .. }
        | AgentEvent::CheckpointCreated { session_id, .. } => session_id == active_sid,
        AgentEvent::MemoryBound { .. }
        | AgentEvent::PreambleRecorded { .. }
        | AgentEvent::LeadContextSynced { .. }
        | AgentEvent::PreTurnTiming { .. }
        | AgentEvent::StageTiming { .. } => false,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 7. Opt-in Frame Render Meter (`MU_FRAME_PERF=1` -> `frame-perf.log`)
// ---------------------------------------------------------------------------

const FRAME_PERF_CAP: usize = 512;
static FRAME_PERF_ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
static FRAME_PERF_METER: std::sync::Mutex<Option<FramePerfMeter>> = std::sync::Mutex::new(None);

#[inline]
pub(super) fn frame_perf_enabled() -> bool {
    *FRAME_PERF_ENABLED.get_or_init(|| std::env::var("MU_FRAME_PERF").ok().as_deref() == Some("1"))
}

#[derive(Clone, Copy, Default)]
struct FrameSample {
    render_us: u64,
    interval_us: Option<u64>,
    animating: bool,
}

struct FramePerfMeter {
    samples: [FrameSample; FRAME_PERF_CAP],
    len: usize,
    write_idx: usize,
    last_start: Option<Instant>,
    last_flush: Instant,
}

impl FramePerfMeter {
    fn new(now: Instant) -> Self {
        Self {
            samples: [FrameSample::default(); FRAME_PERF_CAP],
            len: 0,
            write_idx: 0,
            last_start: None,
            last_flush: now,
        }
    }

    fn pct_triple(vals: &mut [u64]) -> (u64, u64, u64) {
        if vals.is_empty() {
            return (0, 0, 0);
        }
        vals.sort_unstable();
        let last = vals.len() - 1;
        (vals[last * 50 / 100], vals[last * 95 / 100], vals[last])
    }

    fn record(&mut self, start: Instant, end: Instant, animating: bool) -> Option<String> {
        let render_us = end.saturating_duration_since(start).as_micros() as u64;
        let interval_us = self
            .last_start
            .map(|prev| start.saturating_duration_since(prev).as_micros() as u64);
        self.last_start = Some(start);
        self.samples[self.write_idx] = FrameSample { render_us, interval_us, animating };
        self.write_idx = (self.write_idx + 1) % FRAME_PERF_CAP;
        self.len = (self.len + 1).min(FRAME_PERF_CAP);

        if end.saturating_duration_since(self.last_flush) < Duration::from_secs(1) {
            return None;
        }
        self.last_flush = end;
        let total = self.len;
        let (mut anim_r, mut anim_i, mut idle_r, mut idle_i) = (
            Vec::with_capacity(total),
            Vec::with_capacity(total),
            Vec::with_capacity(total),
            Vec::with_capacity(total),
        );
        for s in &self.samples[..total] {
            let (r, i) = if s.animating {
                (&mut anim_r, &mut anim_i)
            } else {
                (&mut idle_r, &mut idle_i)
            };
            r.push(s.render_us);
            if let Some(iv) = s.interval_us {
                i.push(iv);
            }
        }
        self.len = 0;
        self.write_idx = 0;
        let (ar50, ar95, armax) = Self::pct_triple(&mut anim_r);
        let (ai50, ai95, aimax) = Self::pct_triple(&mut anim_i);
        let (ir50, ir95, irmax) = Self::pct_triple(&mut idle_r);
        let (ii50, ii95, iimax) = Self::pct_triple(&mut idle_i);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Some(format!(
            "ts={ts} count={total} animating(n={} render_us={ar50}/{ar95}/{armax} interval_us={ai50}/{ai95}/{aimax}) idle(n={} render_us={ir50}/{ir95}/{irmax} interval_us={ii50}/{ii95}/{iimax})",
            anim_r.len(),
            idle_r.len(),
        ))
    }
}

pub(super) fn record_render_frame(start: Instant, pane_animating: bool) {
    let end = Instant::now();
    let line = {
        let mut guard = FRAME_PERF_METER.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .get_or_insert_with(|| FramePerfMeter::new(start))
            .record(start, end, pane_animating)
    };
    if let Some(line) = line {
        #[cfg(test)]
        let _ = line;
        #[cfg(not(test))]
        {
            const CAP_BYTES: u64 = 512 * 1024;
            let work = move || {
                let path = crate::config::MuConfig::config_dir().join("frame-perf.log");
                let _ = crate::backend::timing::append_line_to(&path, &line, CAP_BYTES);
            };
            match tokio::runtime::Handle::try_current() {
                Ok(handle) => drop(handle.spawn_blocking(work)),
                Err(_) => {
                    let _ = std::thread::Builder::new()
                        .name("mu-frame-perf".into())
                        .spawn(work);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Local;
    use serde_json::json;

    use crate::model::{
        ActiveWorkerSnapshot, AgentNode, AgentRoleKind, ChecklistStatus, EffortLevel, ModelSpec,
        TokenUsage, ToolCallEntry, WorkerActivity, WorkerRunStatus, split_markdown_code_blocks,
    };
    use crate::quota::{ProviderQuota, QuotaWindow};
    use crate::storage;
    use crate::ui::transcript_nav::{
        DEFAULT_VIEWPORT_HEIGHT_PX, SHOW_EARLIER_CHROME_STRIDE_PX, TRANSCRIPT_CONTENT_PAD_TOP_PX,
        TranscriptHeightIndex, VIRTUAL_OVERSCAN_PX, ViewportAnchor,
        refresh_markdown_segments_in_range,
    };
    use super::super::FLIGHT_PAGE;

    fn make_turn(id: &str, body: &str, streaming: bool) -> FlightEntry {
        let parsed = if body.is_empty() {
            Vec::new()
        } else {
            split_markdown_code_blocks(body)
        };
        FlightEntry::AgentTurn {
            id: id.to_string(),
            role: "Lead".into(),
            kind: AgentRoleKind::Lead,
            model: ModelSpec::opus(),
            effort: EffortLevel::Medium,
            ultracode: false,
            worker_badge: None,
            body: body.to_string(),
            duration_label: if streaming { "live".into() } else { "1.2s".into() },
            tokens: TokenUsage::default(),
            tokens_per_sec: None,
            tools: Vec::new(),
            streaming,
            thinking: false,
            thinking_ms: 0,
            thinking_started_at: None,
            thought_text: String::new(),
            details_expanded: false,
            parsed_segments: parsed,
            parsed_body_len: body.len(),
        }
    }

    fn make_session(id: &str, n_entries: usize) -> Session {
        let mut s = Session::new_blank(
            format!("C:/repo/{id}"),
            "main".into(),
            AgentNode::default_chain(),
            1,
        );
        s.id = id.to_string();
        s.title = format!("Session {id}");
        for i in 0..n_entries {
            if i % 2 == 0 {
                s.entries.push(FlightEntry::Prompt {
                    id: format!("p-{i}"),
                    text: format!("prompt number {i}"),
                    timestamp: Local::now(),
                    checkpoint: None,
                    badge: None,
                });
            } else {
                s.entries.push(make_turn(
                    &format!("t-{i}"),
                    &format!("response body {i}\n```rust\nlet x = {i};\n```"),
                    false,
                ));
            }
        }
        s
    }

    /// Removes the additive proto-2 fields from a snapshot `Value`.
    fn strip_proto2_fields(v: &mut serde_json::Value) {
        let o = v.as_object_mut().unwrap();
        for k in ["proto", "caps", "server_now_ms", "bypass", "attention", "desktop_session_id", "needs_you"] {
            o.remove(k);
        }
        for s in o["sessions"].as_array_mut().unwrap() {
            let m = s.as_object_mut().unwrap();
            for k in ["status", "pinned", "archived", "needs_input", "chat", "mode"] {
                m.remove(k);
            }
        }
        let a = o["active_session"].as_object_mut().unwrap();
        for k in [
            "queued",
            "context",
            "lead",
            "activity",
            "diff",
            "delegated",
            "truncated_older",
            "held",
            "actions",
            "mode",
            "suggestion",
            "side_tasks",
            "check",
        ] {
            a.remove(k);
        }
        if let Some(q) = a["pending_question"].as_object_mut() {
            q.remove("id");
            for it in q["items"].as_array_mut().unwrap() {
                let m = it.as_object_mut().unwrap();
                for k in ["header", "descriptions", "recommended"] {
                    m.remove(k);
                }
            }
        }
        for w in a["active_workers"].as_array_mut().unwrap() {
            let m = w.as_object_mut().unwrap();
            for k in ["task", "duration_ms", "tokens", "provider", "activity"] {
                m.remove(k);
            }
        }
        for e in a["entries"].as_array_mut().unwrap() {
            let m = e.as_object_mut().unwrap();
            let kind = m["kind"].as_str().unwrap().to_string();
            let drop: &[&str] = match kind.as_str() {
                "prompt" => &["id"],
                "turn" => &["body_truncated", "body_len", "tokens_per_sec"],
                _ => &[],
            };
            for k in drop {
                m.remove(*k);
            }
            for t in m.get_mut("tools").and_then(|t| t.as_array_mut()).into_iter().flatten() {
                let t = t.as_object_mut().unwrap();
                for k in ["id", "added", "removed", "details"] {
                    t.remove(k);
                }
            }
        }
    }

    /// Reference baseline matching the original `build_remote_state_snapshot` in `src/ui/app.rs`.
    fn baseline_remote_state_snapshot(
        sessions: &[Session],
        active: &Session,
        is_running: impl Fn(&str) -> bool,
        reviewing: bool,
        pending_approval_queued: usize,
        pending_q: Option<&PendingQuestion>,
        quotas: &ProviderQuotas,
        gemini_on_ultra: bool,
    ) -> serde_json::Value {
        let active_sid = active.id.clone();
        let running = is_running(&active_sid);
        let sessions_summary: Vec<serde_json::Value> = sessions
            .iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "title": s.title,
                    "project": s.project_name(),
                    "branch": s.branch,
                    "running": is_running(&s.id),
                    "updated_at": s.updated_at.to_rfc3339(),
                })
            })
            .collect();

        let entries: Vec<serde_json::Value> = remote_visible_entries(&active.entries)
            .rev()
            .take(40)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|e| match e {
                FlightEntry::Prompt {
                    text,
                    timestamp,
                    badge,
                    ..
                } => json!({
                    "kind": "prompt",
                    "text": text,
                    "time": timestamp.format("%H:%M").to_string(),
                    "badge": badge,
                }),
                FlightEntry::AgentTurn {
                    id,
                    role,
                    model,
                    effort,
                    body,
                    duration_label,
                    tokens,
                    tools,
                    streaming,
                    thinking,
                    thinking_ms,
                    thinking_started_at,
                    thought_text,
                    ..
                } => {
                    let live_think_ms = *thinking_ms
                        + thinking_started_at
                            .map(|t| t.elapsed().as_millis() as u64)
                            .unwrap_or(0);
                    json!({
                        "kind": "turn",
                        "id": id,
                        "role": role,
                        "model": model.display_name,
                        "provider": model.provider.cli_label(),
                        "effort": effort.label(),
                        "body": body,
                        "duration": duration_label,
                        "tokens": tokens.compact_label(),
                        "streaming": streaming,
                        "thinking": thinking,
                        "thinking_ms": live_think_ms,
                        "thought_text": thought_text,
                        "tools": tools.iter().map(|t| json!({
                            "verb": t.verb,
                            "target": t.target,
                        })).collect::<Vec<_>>(),
                    })
                }
                FlightEntry::SystemNote { text, is_error } => json!({
                    "kind": "note",
                    "text": crate::media::plain_note(text),
                    "is_error": is_error,
                }),
            })
            .collect();

        let pending_q_json = pending_q.map(|pq| {
            json!({
                "active_idx": pq.active_idx,
                "items": pq.items.iter().map(|it| json!({
                    "question": it.question,
                    "options": it.options,
                    "multi_select": it.multi_select,
                })).collect::<Vec<_>>(),
            })
        });

        let quota_json = |p: Provider| -> serde_json::Value {
            match quotas.get(p) {
                Some(q) => json!({
                    "five_hour": q.five_hour.as_ref().and_then(|w| w.unexpired()).map(|w| json!({
                        "used_pct": w.used_pct.round(),
                        "reset": w.reset_countdown(),
                    })),
                    "weekly": q.weekly.as_ref().and_then(|w| w.unexpired()).map(|w| json!({
                        "used_pct": w.used_pct.round(),
                        "reset": w.reset_countdown(),
                    })),
                    "plan": q.plan_label,
                }),
                None => serde_json::Value::Null,
            }
        };

        json!({
            "active_session_id": active_sid,
            "running": running,
            "reviewing": reviewing,
            "stopped_by_user": active.can_continue(),
            "plan_mode": active.plan_mode,
            "sessions": sessions_summary,
            "active_session": {
                "id": active.id,
                "title": active.title,
                "project": active.project_name(),
                "working_dir": active.working_dir,
                "branch": active.branch,
                "entries": entries,
                "checklist": active.checklist,
                "active_workers": active.active_workers.iter().map(|w| json!({
                    "id": w.id,
                    "role": w.role,
                    "model": w.model_name,
                    "status": w.status.label(),
                    "preview": w.preview,
                    "changed_files": w.changed_files.len(),
                })).collect::<Vec<_>>(),
                "pending_approval": active.pending_approval,
                "pending_approval_queued": pending_approval_queued,
                "pending_question": pending_q_json,
                "nodes": active.nodes.iter().map(|n| json!({
                    "role": n.role,
                    "model": n.model.display_name,
                    "effort": n.effort.label(),
                    "sandbox": n.sandbox.label(),
                    "trigger": n.trigger.label(),
                })).collect::<Vec<_>>(),
            },
            "quotas": {
                "claude": quota_json(Provider::Anthropic),
                "codex": quota_json(Provider::OpenAI),
                "gemini": if gemini_on_ultra {
                    serde_json::Value::Null
                } else {
                    quota_json(Provider::Google)
                },
            },
        })
    }

    // ---- Focused Regression Tests ----

    #[test]
    fn persist_scheduler_prevents_back_to_back_streaming_save_storm() {
        let mut sched = PersistScheduler::new();
        let order = vec!["s1".to_string(), "s2".to_string()];

        // 1. Streaming event arms slow timer, does not flush immediately.
        sched.note_session_dirty("s1");
        let act = sched.request_streaming(false);
        assert!(act.arm_slow_timer);
        assert!(!act.flush_now);

        // 2. Slow timer fires -> begins delta flush for only s1.
        let act = sched.on_slow_timer_fired();
        assert!(act.flush_now);
        let plan = sched.begin_flush(false, order.clone(), |_, _| true);
        assert!(matches!(plan, PersistPlan::Delta { ref dirty_ids, .. } if dirty_ids.len() == 1 && dirty_ids.contains("s1")));

        // 3. Another streaming event arrives WHILE save #1 is in flight.
        sched.note_session_dirty("s1");
        let act = sched.request_streaming(false);
        assert!(act.arm_slow_timer);
        assert!(!act.flush_now);

        // 4. Save #1 completes: MUST NOT immediately flush again (must wait for slow timer!).
        let act = sched.on_flush_ok();
        assert!(!act.flush_now, "streaming completion must not cause back-to-back save storm");
        assert!(!act.arm_slow_timer, "slow timer already armed");
        assert_eq!(sched.begin_flush(false, order.clone(), |_, _| true), PersistPlan::None);

        // 5. Only when slow timer actually fires does save #2 start.
        let act = sched.on_slow_timer_fired();
        assert!(act.flush_now);
        let plan = sched.begin_flush(false, order, |_, _| true);
        assert!(matches!(plan, PersistPlan::Delta { .. }));
    }

    #[test]
    fn persist_scheduler_honors_immediate_final_flush_and_expired_debounce_while_inflight() {
        let mut sched = PersistScheduler::new();
        let order = vec!["s1".to_string(), "s2".to_string()];

        // Start an in-flight streaming save.
        sched.note_session_dirty("s1");
        let _ = sched.request_streaming(false);
        let _ = sched.on_slow_timer_fired();
        let plan = sched.begin_flush(false, order.clone(), |_, _| true);
        assert!(matches!(plan, PersistPlan::Delta { .. }));

        // RunCompleted arrives while save is in flight -> Immediate flush queued.
        let act = sched.request_immediate_session("s1", false);
        assert!(!act.flush_now, "cannot overlap in-flight save");

        // As soon as in-flight save finishes, final flush runs IMMEDIATELY (still as delta!).
        let act = sched.on_flush_ok();
        assert!(act.flush_now, "RunCompleted final flush must run immediately on completion");
        let plan = sched.begin_flush(false, order.clone(), |_, _| true);
        assert!(matches!(plan, PersistPlan::Delta { ref dirty_ids, .. } if dirty_ids.contains("s1")));

        // Now test a 350ms debounced save whose timer expires while save #2 is in flight.
        let act = sched.request_session_debounced("s2", false);
        assert!(act.arm_fast_timer);
        let act = sched.on_fast_timer_fired();
        assert!(!act.flush_now, "still waiting for inflight save #2");
        let act = sched.on_flush_ok();
        assert!(act.flush_now, "expired debounce must flush immediately once inflight completes");
        let plan = sched.begin_flush(false, order, |_, _| true);
        assert!(matches!(plan, PersistPlan::Delta { ref dirty_ids, .. } if dirty_ids.contains("s2")));
    }

    #[test]
    fn persist_scheduler_recovers_from_error_with_full_save_and_handles_draft_only_noop() {
        let mut sched = PersistScheduler::new();
        let order = vec!["s1".to_string(), "s2".to_string()];

        // Events touching only an unpersisted draft id skip disk writes cleanly.
        sched.note_session_dirty("draft-unpromoted");
        let _ = sched.request_streaming(false);
        let _ = sched.on_slow_timer_fired();
        assert_eq!(sched.begin_flush(false, order.clone(), |_, _| true), PersistPlan::None);

        // Start a delta save, then fail it -> retry MUST be Full on slow cadence.
        let _ = sched.request_immediate_session("s1", false);
        assert!(matches!(
            sched.begin_flush(false, order.clone(), |_, _| true),
            PersistPlan::Delta { .. }
        ));
        let act = sched.on_flush_err();
        assert!(act.arm_slow_timer);
        assert!(!act.flush_now);
        let act = sched.on_slow_timer_fired();
        assert!(act.flush_now);
        assert_eq!(
            sched.begin_flush(false, order.clone(), |_, _| true),
            PersistPlan::Full
        );

        // Sync quit save resets pending state cleanly.
        let _ = sched.on_flush_ok();
        let _ = sched.request_session_debounced("s1", false);
        sched.on_sync_full_save_result(true);
        let act = sched.on_fast_timer_fired();
        assert!(!act.flush_now);
    }

    #[test]
    fn coalesce_agent_events_merges_safe_deltas_and_preserves_whitespace_break_boundary() {
        let batch = vec![
            AgentEvent::TextDelta {
                session_id: "s1".into(),
                node_id: "n1".into(),
                delta: "   ".into(),
            },
            AgentEvent::TextDelta {
                session_id: "s1".into(),
                node_id: "n1".into(),
                delta: "hello".into(),
            },
            AgentEvent::TextDelta {
                session_id: "s1".into(),
                node_id: "n1".into(),
                delta: " world".into(),
            },
            AgentEvent::TextDelta {
                session_id: "s1".into(),
                node_id: "n1".into(),
                delta: "!".into(),
            },
            AgentEvent::ThinkingState {
                session_id: "s1".into(),
                node_id: "n1".into(),
                active: true,
                delta: Some("step 1 ".into()),
            },
            AgentEvent::ThinkingState {
                session_id: "s1".into(),
                node_id: "n1".into(),
                active: true,
                delta: Some("step 2".into()),
            },
            AgentEvent::ThinkingState {
                session_id: "s1".into(),
                node_id: "n1".into(),
                active: false,
                delta: None,
            },
        ];

        let coalesced = coalesce_agent_events(batch);
        assert_eq!(coalesced.len(), 4);
        assert!(matches!(&coalesced[0], AgentEvent::TextDelta { delta, .. } if delta == "   "));
        assert!(
            matches!(&coalesced[1], AgentEvent::TextDelta { delta, .. } if delta == "hello world!")
        );
        assert!(matches!(
            &coalesced[2],
            AgentEvent::ThinkingState { active: true, delta: Some(d), .. } if d == "step 1 step 2"
        ));
        assert!(matches!(
            &coalesced[3],
            AgentEvent::ThinkingState { active: false, delta: None, .. }
        ));
    }

    #[test]
    fn event_lookup_cache_handles_duplicate_ids_inserts_truncates_and_empty_worker_token_id() {
        let mut cache = EventLookupCache::new();
        let mut s = make_session("s1", 6);
        // Simulate two turns in the same session sharing the lead node id (multi-turn conversation).
        s.entries.push(make_turn("lead-1", "old reply", false));
        let old_idx = s.entries.len() - 1;
        cache.record_turn_index("s1", "lead-1", old_idx);
        s.entries.push(make_turn("lead-1", "", true));
        let new_idx = s.entries.len() - 1;
        cache.record_turn_index("s1", "lead-1", new_idx);
        assert_eq!(cache.find_turn_index("s1", &s.entries, "lead-1"), Some(new_idx));

        // Insert a background review entry right BEFORE new_idx: indices must shift so we never
        // accidentally hit the older duplicate "lead-1" turn!
        let rev_at = new_idx;
        s.entries.insert(rev_at, make_turn("rv1~rev", "", true));
        cache.on_entries_inserted("s1", rev_at, 1);
        cache.record_turn_index("s1", "rv1~rev", rev_at);
        assert_eq!(
            cache.find_turn_index("s1", &s.entries, "lead-1"),
            Some(new_idx + 1)
        );
        assert_eq!(
            cache.find_turn_index("s1", &s.entries, "rv1~rev"),
            Some(rev_at)
        );

        // Empty node_id (orchestrator worker TokenUsage) short-circuits to None immediately.
        assert_eq!(cache.find_turn_index("s1", &s.entries, ""), None);

        // Missing node_id caches negatively and invalidates when StageStarted adds it.
        assert_eq!(cache.find_turn_index("s1", &s.entries, "future-turn"), None);
        s.entries.push(make_turn("future-turn", "", true));
        let future_idx = s.entries.len() - 1;
        cache.record_turn_index("s1", "future-turn", future_idx);
        assert_eq!(
            cache.find_turn_index("s1", &s.entries, "future-turn"),
            Some(future_idx)
        );

        // Mutate body and refresh via the bounded viewport range refresher (single source of truth).
        if let FlightEntry::AgentTurn { body, .. } = &mut s.entries[future_idx] {
            body.push_str("hi\n```rs\n1+1\n```");
        }
        assert_eq!(
            refresh_markdown_segments_in_range(&mut s.entries, future_idx..future_idx + 1),
            1
        );
        // Second refresh on the same range is a zero-work no-op.
        assert_eq!(
            refresh_markdown_segments_in_range(&mut s.entries, future_idx..future_idx + 1),
            0
        );

        // Truncation invalidates cached turn indices safely.
        s.entries.truncate(2);
        cache.invalidate_session_entries("s1");
        assert_eq!(cache.find_turn_index("s1", &s.entries, "future-turn"), None);
    }

    #[test]
    fn remote_snapshot_fast_serializer_matches_baseline_wire_format_exactly() {
        let mut s1 = make_session("s1", 45);
        s1.plan_mode = true;
        s1.stopped_by_user = true;
        s1.checklist.push(crate::model::ChecklistItem {
            title: "Verify perf".into(),
            status: ChecklistStatus::InProgress,
        });
        s1.active_workers.push(ActiveWorkerSnapshot {
            task_id: None,
            waits_for: None,
            id: "w1".into(),
            index: 0,
            role: "Worker".into(),
            model_name: "Claude Opus 5.5".into(),
            provider: Provider::Anthropic,
            effort_label: "medium".into(),
            sandbox: "worktree".into(),
            task: "perf pass".into(),
            status: WorkerRunStatus::Running,
            preview: "editing".into(),
            full_output: String::new(),
            tokens: TokenUsage::default(),
            duration_ms: 420,
            worktree_path: Some("/tmp/wt".into()),
            folder: None,
            changed_files: vec!["src/model.rs".into()],
            expanded: false,
            activity: WorkerActivity::default(),
        });
        s1.pending_approval = Some(ApprovalRequest {
            id: "req-1".into(),
            title: "Run tests".into(),
            command: "cargo test".into(),
            dangerous: false,
            origin: "Lead".into(),
        });
        if let FlightEntry::AgentTurn {
            tools,
            tokens,
            thought_text,
            thinking_ms,
            ..
        } = s1.entries.last_mut().unwrap()
        {
            tools.push(ToolCallEntry {
                id: "tc1".into(),
                verb: "read".into(),
                target: "src/main.rs".into(),
                added: 0,
                removed: 0,
                lines: vec!["line1".into()],
                expanded: false,
            });
            tokens.input_tokens = 1200;
            tokens.output_tokens = 350;
            *thought_text = "reasoning".into();
            *thinking_ms = 250;
        }
        s1.entries.push(FlightEntry::SystemNote {
            text: "Done".into(),
            is_error: false,
        });

        let s2 = make_session("s2", 4);
        let sessions = vec![s1, s2];
        let pq = PendingQuestion {
            id: "q-1".into(),
            asked_at: Instant::now(),
            items: vec![QuestionPromptItem {
                question: "Proceed?".into(),
                header: String::new(),
                options: vec!["Yes".into(), "No".into()],
                descriptions: vec![String::new(), String::new()],
                pictures: Vec::new(),
                recommended: None,
                multi_select: false,
                selected: Vec::new(),
                custom_answer: String::new(),
            }],
            active_idx: 0,
            reply: None,
            secret: None,
        };
        let quotas = ProviderQuotas {
            xai: None,
            anthropic: Some(ProviderQuota {
                five_hour: Some(QuotaWindow {
                    used_pct: 42.6,
                    resets_at_unix: None,
                }),
                weekly: None,
                monthly: None,
                plan_label: Some("Max".into()),
                updated_at_unix: 0,
            }),
            openai: None,
            google: Some(ProviderQuota {
                five_hour: Some(QuotaWindow {
                    used_pct: 12.2,
                    resets_at_unix: None,
                }),
                weekly: None,
                monthly: None,
                plan_label: Some("Pro".into()),
                updated_at_unix: 0,
            }),
        };

        let baseline = baseline_remote_state_snapshot(
            &sessions,
            &sessions[0],
            |id| id == "s1",
            true,
            2,
            Some(&pq),
            &quotas,
            false,
        );
        let mut cache = None;
        let fast_json = serialize_remote_state_snapshot_json(
            &sessions,
            &sessions[0],
            |id| id == "s1",
            true,
            2,
            Some(&pq),
            &quotas,
            false,
            &mut cache,
            true,
        );
        let mut fast_val: serde_json::Value = serde_json::from_str(&fast_json).unwrap();
        // The baseline is the pre-proto-2 shape: every existing field must be unchanged once the
        // additive proto-2 fields are removed.
        strip_proto2_fields(&mut fast_val);
        assert_eq!(baseline, fast_val);

        // Cached sessions summary produces identical JSON on subsequent call.
        let fast_json_cached = serialize_remote_state_snapshot_json(
            &sessions,
            &sessions[0],
            |id| id == "s1",
            true,
            2,
            Some(&pq),
            &quotas,
            false,
            &mut cache,
            false,
        );
        assert_eq!(fast_json, fast_json_cached);
    }

    #[test]
    fn phone_snapshots_omit_expired_quota_windows_and_keep_future_ones() {
        let sessions = vec![make_session("s1", 4)];
        let quota = |resets_at_unix| ProviderQuotas {
            xai: None,
            anthropic: Some(ProviderQuota {
                five_hour: Some(QuotaWindow {
                    used_pct: 42.6,
                    resets_at_unix,
                }),
                weekly: None,
                monthly: None,
                plan_label: Some("Max".into()),
                updated_at_unix: 0,
            }),
            openai: None,
            google: None,
        };
        let render = |quotas: &ProviderQuotas| -> (serde_json::Value, serde_json::Value) {
            let typed = baseline_remote_state_snapshot(
                &sessions,
                &sessions[0],
                |id| id == "s1",
                true,
                2,
                None,
                quotas,
                false,
            );
            let mut cache = None;
            let fast: serde_json::Value = serde_json::from_str(&serialize_remote_state_snapshot_json(
                &sessions,
                &sessions[0],
                |id| id == "s1",
                true,
                2,
                None,
                quotas,
                false,
                &mut cache,
                true,
            ))
            .unwrap();
            (typed, fast)
        };

        let (typed, fast) = render(&quota(Some(1)));
        assert!(typed["quotas"]["claude"]["five_hour"].is_null());
        assert!(fast["quotas"]["claude"]["five_hour"].is_null());

        let (typed, fast) = render(&quota(Some(i64::MAX)));
        assert_eq!(typed["quotas"]["claude"]["five_hour"]["used_pct"], 43.0);
        assert_eq!(fast["quotas"]["claude"]["five_hour"]["used_pct"], 43.0);
    }

    #[test]
    fn remote_snapshot_tracker_skips_idle_ticks_and_wakes_on_mutation_peer_change_or_keepalive() {
        let sessions = vec![make_session("s1", 4)];
        let quotas = ProviderQuotas::default();
        let peers1 = vec!["peer-a".to_string()];
        let peers2 = vec!["peer-a".to_string(), "peer-b".to_string()];
        let mut tracker = RemoteSnapshotTracker::new();
        let t0 = Instant::now();

        // First tick pushes immediately.
        let first = tracker.maybe_build_push_payload(
            &sessions,
            &sessions[0],
            |_| false,
            false,
            0,
            None,
            &quotas,
            false,
            &peers1,
            t0,
        );
        assert!(first.is_some());

        // Idle tick 350ms later skips building entirely.
        assert!(!tracker.should_build_snapshot(&peers1, false, t0 + Duration::from_millis(350)).0);
        let idle = tracker.maybe_build_push_payload(
            &sessions,
            &sessions[0],
            |_| false,
            false,
            0,
            None,
            &quotas,
            false,
            &peers1,
            t0 + Duration::from_millis(350),
        );
        assert!(idle.is_none());

        // Peer join wakes immediately even without state mutation.
        let on_join = tracker.maybe_build_push_payload(
            &sessions,
            &sessions[0],
            |_| false,
            false,
            0,
            None,
            &quotas,
            false,
            &peers2,
            t0 + Duration::from_millis(700),
        );
        assert!(on_join.is_some());

        // Idle for 5s: only the sign of life (an empty payload).
        let keepalive = tracker.maybe_build_push_payload(
            &sessions,
            &sessions[0],
            |_| false,
            false,
            0,
            None,
            &quotas,
            false,
            &peers2,
            t0 + Duration::from_secs(6),
        );
        assert_eq!(keepalive.as_deref(), Some(""));

        // A connection asked for a snapshot: the next tick sends all of it, once.
        tracker.reset_push_dedup();
        let mut push = |ms| {
            tracker.maybe_build_push_payload(
                &sessions, &sessions[0], |_| false, false, 0, None, &quotas, false, &peers2, t0 + Duration::from_millis(ms),
            )
        };
        assert!(push(6_350).is_some_and(|p| !p.is_empty()));
        assert_eq!(push(6_700), None);
        assert_eq!(push(11_400).as_deref(), Some(""));
    }

    #[test]
    fn an_idle_countdown_is_refreshed_once_a_minute_and_a_changed_limit_at_once() {
        let sessions = vec![make_session("s1", 4)];
        let peers = vec!["peer-a".to_string()];
        let mut tracker = RemoteSnapshotTracker::new();
        let t0 = Instant::now();
        let start = chrono::Utc::now().timestamp() + 2 * 3600 + 30;
        // Time passing is played by moving the reset closer: the texts count down the same way.
        let mut push = |secs: i64, used_pct| {
            let window = |at| Some(QuotaWindow { used_pct, resets_at_unix: Some(at - secs) });
            let quotas = ProviderQuotas {
                anthropic: Some(ProviderQuota { five_hour: window(start), weekly: window(start + 7200), ..ProviderQuota::default() }),
                ..ProviderQuotas::default()
            };
            tracker.maybe_build_push_payload(
                &sessions, &sessions[0], |_| false, false, 0, None, &quotas, false, &peers, t0 + Duration::from_secs(secs as u64),
            )
        };
        assert!(push(0, 20.0).unwrap().contains("\"reset\":\"2h\""));
        // The text changed after half a minute, but that alone is not worth a snapshot yet.
        assert_eq!(push(40, 20.0).as_deref(), Some(""));
        assert!(push(61, 20.0).unwrap().contains("\"reset\":\"1h 59m\""));
        assert_eq!(push(100, 20.0).as_deref(), Some(""));
        assert!(push(106, 21.0).unwrap().contains("\"used_pct\":21"));
    }

    #[test]
    fn attention_reports_events_in_any_session_and_baselines_first_sight() {
        let s1 = make_session("s1", 2);
        let mut s2 = make_session("s2", 2);
        let mut t = RemoteSnapshotTracker::new();
        let none = |_: &str| None;
        let idle = |_: &str| false;
        let sessions = vec![s1.clone(), s2.clone()];
        // First sight is a baseline: nothing is reported for state that already exists.
        assert!(!t.observe_attention(&sessions, &idle, &none));
        assert_eq!(t.attention().seq, 0);
        assert_eq!(t.attention().kind, None);

        // An approval in the NON-active session s2.
        s2.pending_approval = Some(ApprovalRequest {
            id: "a1".into(),
            title: "Run  a\nshell command".into(),
            command: "rm -rf x".into(),
            dangerous: true,
            origin: String::new(),
        });
        let sessions = vec![s1.clone(), s2.clone()];
        assert!(t.observe_attention(&sessions, &idle, &none));
        let a = t.attention().clone();
        assert_eq!((a.seq, a.kind), (1, Some("approval")));
        assert_eq!(a.session_id, "s2");
        assert_eq!(a.title, "Session s2");
        assert_eq!(a.text, "Run a shell command");
        // Seen once: not again.
        assert!(!t.observe_attention(&sessions, &idle, &none));
        assert_eq!(t.attention().seq, 1);

        // A question in s1.
        let ask = |id: &str| (id == "s1").then(|| "Proceed?\nreally".to_string());
        assert!(t.observe_attention(&sessions, &idle, &ask));
        let a = t.attention();
        assert_eq!((a.seq, a.kind, a.session_id.as_str()), (2, Some("question"), "s1"));
        assert_eq!(a.text, "Proceed? really");
        assert!(!t.observe_attention(&sessions, &idle, &ask));

        // A run that starts is no event; when it ends it is "run_finished".
        let run = |id: &str| id == "s1";
        assert!(!t.observe_attention(&sessions, &run, &ask));
        assert!(t.observe_attention(&sessions, &idle, &ask));
        let a = t.attention();
        assert_eq!((a.seq, a.kind, a.session_id.as_str()), (3, Some("run_finished"), "s1"));
        assert_eq!(a.text, "response body 1");

        // A run that ends with an error note is "run_failed".
        let mut s1_failed = s1.clone();
        s1_failed.entries.push(FlightEntry::SystemNote {
            text: "boom\nline two".into(),
            is_error: true,
        });
        let sessions = vec![s1_failed.clone(), s2.clone()];
        assert!(!t.observe_attention(&sessions, &run, &ask));
        assert!(t.observe_attention(&sessions, &idle, &ask));
        let a = t.attention();
        assert_eq!((a.seq, a.kind), (4, Some("run_failed")));
        assert_eq!(a.text, "boom line two");

        // A run the user stopped is not news.
        let mut stopped = s1.clone();
        stopped.stopped_by_user = true;
        let sessions = vec![stopped, s2.clone()];
        assert!(!t.observe_attention(&sessions, &run, &ask));
        assert!(!t.observe_attention(&sessions, &idle, &ask));
        assert_eq!(t.attention().seq, 4);

        // Several events in one tick each count.
        let mut t2 = RemoteSnapshotTracker::new();
        let bare = vec![make_session("a", 2), make_session("b", 2)];
        assert!(!t2.observe_attention(&bare, &idle, &none));
        let mut a2 = bare[0].clone();
        let mut b2 = bare[1].clone();
        for (s, id) in [(&mut a2, "x"), (&mut b2, "y")] {
            s.pending_approval = Some(ApprovalRequest {
                id: id.into(),
                title: String::new(),
                command: "ls".into(),
                dangerous: false,
                origin: String::new(),
            });
        }
        assert!(t2.observe_attention(&[a2, b2], &idle, &none));
        assert_eq!(t2.attention().seq, 2);
        assert_eq!(t2.attention().session_id, "b");
        assert_eq!(t2.attention().text, "ls");

        // A disconnect keeps the observer's state, so nothing already reported comes back.
        t2.reset_push_dedup();
        let cleared = vec![make_session("a", 2)];
        assert!(!t2.observe_attention(&cleared, &idle, &none));
        assert_eq!(t2.attention().seq, 2);
    }

    #[test]
    fn attention_keeps_recording_without_a_phone_and_caps_recent() {
        let mut t = RemoteSnapshotTracker::new();
        assert!(!t.attention().epoch.is_empty());
        assert_ne!(t.attention().epoch, RemoteSnapshotTracker::new().attention().epoch);
        let none = |_: &str| None;
        let idle = |_: &str| false;
        let run = |_: &str| true;
        let sessions = vec![make_session("a", 2)];
        t.observe_attention(&sessions, &idle, &none);
        for _ in 0..25 {
            t.reset_push_dedup();
            t.observe_attention(&sessions, &run, &none);
            t.observe_attention(&sessions, &idle, &none);
        }
        let a = t.attention();
        assert_eq!(a.seq, 25);
        assert_eq!(a.recent.len(), 20);
        assert_eq!(a.recent[0].seq, 6, "oldest first");
        assert_eq!(a.recent[19].seq, 25);
        assert!(a.recent[19].at_ms > 0);
        assert_eq!(a.recent[19].kind, "run_finished");
    }

    #[test]
    fn attention_text_is_one_line_and_at_most_160_chars() {
        let mut s = make_session("s", 2);
        s.pending_approval = Some(ApprovalRequest {
            id: "a".into(),
            title: format!("{}\n{}", "x".repeat(100), "y".repeat(100)),
            command: String::new(),
            dangerous: false,
            origin: String::new(),
        });
        let prev = SeenSession::default();
        let ev = attention_events(&prev, &s, false, None);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].1.chars().count(), 160);
        assert!(!ev[0].1.contains('\n'));
    }

    #[test]
    fn a_background_event_wakes_the_push_at_once_and_reaches_the_snapshot() {
        let s1 = make_session("s1", 4);
        let mut s2 = make_session("s2", 4);
        let quotas = ProviderQuotas::default();
        let peers = vec!["peer-a".to_string()];
        let mut tracker = RemoteSnapshotTracker::new();
        let t0 = Instant::now();
        let ctx = RemoteSnapshotCtx::bare();
        let push = |tracker: &mut RemoteSnapshotTracker, sessions: &[Session], at: Instant| {
            tracker.maybe_build_push_payload_with(
                sessions,
                &sessions[0],
                |_| false,
                false,
                0,
                None,
                &quotas,
                false,
                &peers,
                at,
                &ctx,
            )
        };
        let sessions = vec![s1.clone(), s2.clone()];
        assert!(push(&mut tracker, &sessions, t0).is_some());
        // Idle tick: nothing, no state mutation flagged by the app.
        assert!(push(&mut tracker, &sessions, t0 + Duration::from_millis(350)).is_none());
        // s2 (not active) asks for approval; the app marked nothing dirty.
        s2.pending_approval = Some(ApprovalRequest {
            id: "req-9".into(),
            title: "Edit a file".into(),
            command: "edit".into(),
            dangerous: false,
            origin: String::new(),
        });
        let sessions = vec![s1.clone(), s2.clone()];
        let payload = push(&mut tracker, &sessions, t0 + Duration::from_millis(700))
            .expect("the event must wake the push");
        let v: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(v["attention"]["seq"], 1);
        assert_eq!(v["attention"]["kind"], "approval");
        assert_eq!(v["attention"]["session_id"], "s2");
        assert_eq!(v["attention"]["text"], "Edit a file");
        // The same state next tick is quiet again.
        assert!(push(&mut tracker, &sessions, t0 + Duration::from_millis(1050)).is_none());
    }

    #[test]
    fn server_clock_alone_does_not_defeat_push_dedup() {
        let sessions = vec![make_session("s1", 4)];
        let quotas = ProviderQuotas::default();
        let peers = vec!["peer-a".to_string()];
        let mut tracker = RemoteSnapshotTracker::new();
        let t0 = Instant::now();
        let mut ctx = RemoteSnapshotCtx::bare();
        ctx.now_ms = 1_000;
        let first = tracker.maybe_build_push_payload_with(
            &sessions, &sessions[0], |_| false, false, 0, None, &quotas, false, &peers, t0, &ctx,
        );
        assert!(first.is_some());
        tracker.mark_dirty();
        ctx.now_ms = 2_000;
        // Rebuilt (dirty) but identical but for the clock: suppressed.
        let again = tracker.maybe_build_push_payload_with(
            &sessions, &sessions[0], |_| false, false, 0, None, &quotas, false, &peers,
            t0 + Duration::from_millis(350), &ctx,
        );
        assert!(again.is_none());
    }

    // ---- Synthetic Ignored Benchmarks (1k / 10k / 100k workloads) ----
    // Run with:
    //   cargo test --locked --target-dir C:/Users/ASJS/claude-code/projects/app/mu/target --bin mu perf_bench_ -- --ignored --nocapture

    #[test]
    #[ignore = "synthetic 1k/10k/100k performance benchmark contrasting baseline vs optimized paths"]
    fn perf_bench_agent_events_and_markdown_1k_10k_100k() {
        fn refresh_turn_markdown_baseline(entry: &mut FlightEntry) {
            if let FlightEntry::AgentTurn {
                body,
                parsed_segments,
                parsed_body_len,
                ..
            } = entry
                && *parsed_body_len != body.len()
            {
                if body.is_empty() {
                    parsed_segments.clear();
                } else {
                    *parsed_segments = split_markdown_code_blocks(body);
                }
                *parsed_body_len = body.len();
            }
        }

        println!("\n=== Benchmark 1: Agent Event Application + Bounded Viewport Markdown Refresh (1k / 10k / 100k entries) ===");
        for &history_len in &[1_000usize, 10_000, 100_000] {
            let events_count = 2_000usize;
            let mut base_sess = make_session("s1", history_len);
            base_sess.entries.push(make_turn("active-lead", "", true));
            let mut opt_sess = base_sess.clone();

            // Build a representative mixed burst: TextDeltas + worker TokenUsage(node_id="") + ToolUpserts.
            let mut raw_events = Vec::with_capacity(events_count + 200);
            for i in 0..events_count {
                raw_events.push(AgentEvent::TextDelta {
                    session_id: "s1".into(),
                    node_id: "active-lead".into(),
                    delta: "tok ".into(),
                });
                if i % 20 == 0 {
                    // Orchestrator worker TokenUsage carries empty node_id (baseline scanned full history!).
                    raw_events.push(AgentEvent::TokenUsage {
                        session_id: "s1".into(),
                        node_id: String::new(),
                        usage: TokenUsage {
                            input_tokens: 10,
                            output_tokens: 5,
                            cache_read_tokens: 0,
                        },
                    });
                }
            }
            let opt_events = raw_events.clone();

            // Baseline: per-event reverse scan + full-history markdown refresh every 64 events.
            let t0 = Instant::now();
            let mut base_breaks: HashSet<(String, String)> = HashSet::new();
            for (idx, ev) in raw_events.into_iter().enumerate() {
                match ev {
                    AgentEvent::TextDelta {
                        session_id,
                        node_id,
                        delta,
                    } => {
                        let _ = !delta.trim().is_empty()
                            && base_breaks.remove(&(session_id.clone(), node_id.clone()));
                        if let Some(FlightEntry::AgentTurn { body, .. }) =
                            base_sess.entries.iter_mut().rev().find(
                                |e| matches!(e, FlightEntry::AgentTurn { id, .. } if id == &node_id),
                            )
                        {
                            body.push_str(&delta);
                        }
                    }
                    AgentEvent::TokenUsage { node_id, usage, .. } => {
                        base_sess.total_tokens.add(usage);
                        if let Some(FlightEntry::AgentTurn { tokens, .. }) =
                            base_sess.entries.iter_mut().rev().find(
                                |e| matches!(e, FlightEntry::AgentTurn { id, .. } if id == &node_id),
                            )
                        {
                            tokens.add(usage);
                        }
                    }
                    _ => {}
                }
                if idx % 64 == 63 {
                    // Original refresh_stale_markdown_segments_for_active: scans ALL entries.
                    for entry in &mut base_sess.entries {
                        refresh_turn_markdown_baseline(entry);
                    }
                }
            }
            for entry in &mut base_sess.entries {
                refresh_turn_markdown_baseline(entry);
            }
            let base_ms = t0.elapsed().as_secs_f64() * 1000.0;

            // Optimized: batch coalescing (64-event chunks) + EventLookupCache + render-time
            // bounded viewport markdown refresh (single source of truth).
            let t1 = Instant::now();
            let mut cache = EventLookupCache::new();
            let mut height_index = TranscriptHeightIndex::default();
            let active_idx = opt_sess.entries.len() - 1;
            let ws_tail = opt_sess.entries.len().saturating_sub(FLIGHT_PAGE);
            cache.record_turn_index("s1", "active-lead", active_idx);
            let mut cursor = 0;
            while cursor < opt_events.len() {
                let end = (cursor + 64).min(opt_events.len());
                let batch = coalesce_agent_events(opt_events[cursor..end].to_vec());
                cursor = end;
                for ev in batch {
                    match ev {
                        AgentEvent::TextDelta {
                            session_id,
                            node_id,
                            delta,
                        } => {
                            let _ = !delta.trim().is_empty()
                                && cache.take_text_break_pending(&session_id, &node_id);
                            if let Some(pos) =
                                cache.find_turn_index(&session_id, &opt_sess.entries, &node_id)
                            {
                                if let FlightEntry::AgentTurn { body, .. } =
                                    &mut opt_sess.entries[pos]
                                {
                                    body.push_str(&delta);
                                }
                            }
                        }
                        AgentEvent::TokenUsage {
                            session_id,
                            node_id,
                            usage,
                        } => {
                            opt_sess.total_tokens.add(usage);
                            if let Some(pos) =
                                cache.find_turn_index(&session_id, &opt_sess.entries, &node_id)
                            {
                                if let FlightEntry::AgentTurn { tokens, .. } =
                                    &mut opt_sess.entries[pos]
                                {
                                    tokens.add(usage);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let plan = height_index.plan_viewport(
                    ws_tail,
                    opt_sess.entries.len(),
                    0.0,
                    DEFAULT_VIEWPORT_HEIGHT_PX,
                    TRANSCRIPT_CONTENT_PAD_TOP_PX + SHOW_EARLIER_CHROME_STRIDE_PX,
                    VIRTUAL_OVERSCAN_PX,
                    ViewportAnchor::Tail,
                );
                refresh_markdown_segments_in_range(&mut opt_sess.entries, plan.visible_range);
            }
            let opt_ms = t1.elapsed().as_secs_f64() * 1000.0;

            // Verify identical final state.
            assert_eq!(base_sess.total_tokens.total(), opt_sess.total_tokens.total());
            match (base_sess.entries.last(), opt_sess.entries.last()) {
                (
                    Some(FlightEntry::AgentTurn {
                        body: b1,
                        parsed_segments: p1,
                        ..
                    }),
                    Some(FlightEntry::AgentTurn {
                        body: b2,
                        parsed_segments: p2,
                        ..
                    }),
                ) => {
                    assert_eq!(b1, b2);
                    assert_eq!(p1, p2);
                }
                _ => panic!("expected AgentTurn"),
            }
            println!(
                "  history={history_len:>7} entries | baseline={base_ms:>8.2} ms | optimized={opt_ms:>7.2} ms | speedup={:>6.1}x",
                base_ms / opt_ms.max(0.001)
            );
        }
    }

    #[test]
    #[ignore = "synthetic 1k/10k/100k performance benchmark contrasting baseline vs optimized paths"]
    fn perf_bench_pi_streaming_json_and_recap_1k_10k_100k() {
        println!("\n=== Benchmark 2: Pi RPC `message_update` Streaming JSON (1k / 10k / 100k byte partial payload) ===");
        for &payload_bytes in &[1_000usize, 10_000, 100_000] {
            let iters = match payload_bytes {
                1_000 => 2_000,
                10_000 => 500,
                _ => 100,
            };
            let blob = "a".repeat(payload_bytes);
            let line = json!({
                "type": "message_update",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": blob }] },
                "assistantMessageEvent": {
                    "type": "text_delta",
                    "delta": "tok ",
                    "partial": { "role": "assistant", "content": [{ "type": "text", "text": blob }] }
                }
            })
            .to_string();

            let t0 = Instant::now();
            let mut base_bytes = 0usize;
            for _ in 0..iters {
                let val: serde_json::Value = serde_json::from_str(&line).unwrap();
                if let Some(d) = val
                    .get("assistantMessageEvent")
                    .and_then(|e| e.get("delta"))
                    .and_then(|d| d.as_str())
                {
                    base_bytes += d.len();
                }
            }
            let base_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let t1 = Instant::now();
            let mut opt_bytes = 0usize;
            for _ in 0..iters {
                if let Some(crate::backend::pi::PiMessageUpdateEvent::TextDelta(d)) =
                    crate::backend::pi::try_parse_pi_message_update_fast(&line)
                {
                    opt_bytes += d.len();
                }
            }
            let opt_ms = t1.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(base_bytes, opt_bytes);
            println!(
                "  partial={payload_bytes:>7} B x {iters:>4} | baseline={base_ms:>8.2} ms | optimized={opt_ms:>7.2} ms | speedup={:>6.1}x",
                base_ms / opt_ms.max(0.001)
            );
        }

        println!("\n=== Benchmark 3: Session `recent_recap` on Run Launch (1k / 10k / 100k entries) ===");
        for &history_len in &[1_000usize, 10_000, 100_000] {
            let sess = make_session("s1", history_len);
            let t0 = Instant::now();
            let mut base_lines = Vec::new();
            for entry in &sess.entries {
                match entry {
                    FlightEntry::Prompt { text, .. } => {
                        let short: String = text
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .chars()
                            .take(320)
                            .collect();
                        if !short.is_empty() {
                            base_lines.push(format!("- User: {short}"));
                        }
                    }
                    FlightEntry::AgentTurn { role, body, .. } if !body.trim().is_empty() => {
                        let short: String = body
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .chars()
                            .take(320)
                            .collect();
                        if !short.is_empty() {
                            base_lines.push(format!("- {role}: {short}"));
                        }
                    }
                    _ => {}
                }
            }
            let drop_n = base_lines.len().saturating_sub(8);
            base_lines.drain(0..drop_n);
            let base_out = base_lines.join("\n");
            let base_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let t1 = Instant::now();
            let opt_out = sess.recent_recap(8, 320);
            let opt_ms = t1.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(base_out, opt_out);
            println!(
                "  history={history_len:>7} entries | baseline={base_ms:>8.2} ms | optimized={opt_ms:>7.3} ms | speedup={:>6.1}x",
                base_ms / opt_ms.max(0.0001)
            );
        }
    }

    #[test]
    #[ignore = "synthetic 1k/10k/100k performance benchmark contrasting baseline vs optimized paths"]
    fn perf_bench_remote_snapshots_and_save_scheduling_1k_10k_100k() {
        println!("\n=== Benchmark 4: Remote 350ms Push Ticker (100 ticks: 50 streaming + 50 idle) ===");
        let quotas = ProviderQuotas::default();
        let peers = vec!["peer-1".to_string()];
        for &n_sessions in &[100usize, 1_000, 10_000] {
            let mut sessions: Vec<Session> = (0..n_sessions)
                .map(|i| make_session(&format!("s{i}"), if i == 0 { 60 } else { 2 }))
                .collect();

            // Baseline: every 350ms tick builds Value DOM + to_string() hash + second json! serialize on push.
            let t0 = Instant::now();
            let mut last_hash = 0u64;
            let mut base_pushes = 0usize;
            for tick in 0..100usize {
                if tick < 50 {
                    if let Some(FlightEntry::AgentTurn { body, .. }) = sessions[0].entries.last_mut()
                    {
                        body.push_str("chunk ");
                    }
                }
                let snap = baseline_remote_state_snapshot(
                    &sessions,
                    &sessions[0],
                    |id| id == "s0" && tick < 50,
                    false,
                    0,
                    None,
                    &quotas,
                    false,
                );
                let key = remote_push_key(super::super::snapshot_hash(&snap), &peers);
                if key != last_hash {
                    last_hash = key;
                    let _wire = format!("{}\n", json!({ "type": "snapshot", "data": snap }));
                    base_pushes += 1;
                }
            }
            let base_ms = t0.elapsed().as_secs_f64() * 1000.0;

            // Reset session 0 body.
            sessions[0] = make_session("s0", 60);
            let t1 = Instant::now();
            let mut tracker = RemoteSnapshotTracker::new();
            let mut opt_pushes = 0usize;
            let base_time = Instant::now();
            for tick in 0..100usize {
                if tick < 50 {
                    if let Some(FlightEntry::AgentTurn { body, .. }) = sessions[0].entries.last_mut()
                    {
                        body.push_str("chunk ");
                    }
                    tracker.mark_dirty();
                }
                if tick == 50 {
                    tracker.mark_sessions_summary_dirty();
                }
                let now = base_time + Duration::from_millis(350 * tick as u64);
                if let Some(payload) = tracker.maybe_build_push_payload(
                    &sessions,
                    &sessions[0],
                    |id| id == "s0" && tick < 50,
                    false,
                    0,
                    None,
                    &quotas,
                    false,
                    &peers,
                    now,
                ) {
                    let mut wire = String::with_capacity(payload.len() + 28);
                    wire.push_str("{\"data\":");
                    wire.push_str(&payload);
                    wire.push_str(",\"type\":\"snapshot\"}\n");
                    let _ = wire;
                    opt_pushes += 1;
                }
            }
            let opt_ms = t1.elapsed().as_secs_f64() * 1000.0;
            assert!(opt_pushes >= base_pushes); // includes 5s keepalive ticks
            println!(
                "  sessions={n_sessions:>6} | baseline={base_ms:>8.2} ms | optimized={opt_ms:>7.2} ms | speedup={:>6.1}x",
                base_ms / opt_ms.max(0.001)
            );
        }

        println!("\n=== Benchmark 5: Save Scheduling UI-Thread Snapshots Over a 60s Turn (1k / 10k / 100k total entries) ===");
        for &total_entries in &[1_000usize, 10_000, 100_000] {
            // 20 sessions sharing total_entries; only session 0 is actively streaming + finishing.
            let n_sessions = 20usize;
            let per_inactive = (total_entries.saturating_sub(200)) / (n_sessions - 1);
            let sessions: Vec<Session> = (0..n_sessions)
                .map(|i| make_session(&format!("s{i}"), if i == 0 { 200 } else { per_inactive }))
                .collect();
            let order: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();

            // Baseline simulation:
            // - 5 lifecycle persist_sessions() calls (prompt, MemoryBound, Checkpoint, Preamble, RunCompleted) -> ALL full clones.
            // - During 60s streaming with a 400ms save duration, back-to-back streaming storm triggers ~150 saves (every 10th full).
            let t0 = Instant::now();
            let mut base_cloned_entries = 0usize;
            let mut base_flushes = 0usize;
            for step in 0..60usize {
                // 5 full lifecycle saves + 15 storm saves (scaled 10x down for reasonable bench runtime, reported proportionally)
                let is_full = step < 5 || step % 10 == 0;
                if is_full {
                    let snaps: Vec<Session> = sessions.iter().map(storage::snapshot_for_save).collect();
                    base_cloned_entries += snaps.iter().map(|s| s.entries.len()).sum::<usize>();
                } else {
                    let snap = storage::snapshot_for_save(&sessions[0]);
                    base_cloned_entries += snap.entries.len();
                }
                base_flushes += 1;
            }
            let base_ms = t0.elapsed().as_secs_f64() * 1000.0;

            // Optimized simulation with PersistScheduler:
            // - Lifecycle calls + 60s streaming (15 slow ticks at 4s) + RunCompleted final flush.
            let t1 = Instant::now();
            let mut sched = PersistScheduler::new();
            let mut opt_cloned_entries = 0usize;
            let mut opt_flushes = 0usize;
            // Warm cache assumed from startup full save; run 15 slow-timer ticks + 5 single-session lifecycle events.
            for tick in 0..20usize {
                if tick < 4 {
                    let _ = sched.request_session_debounced("s0", false);
                    let _ = sched.on_fast_timer_fired();
                } else if tick == 19 {
                    let _ = sched.request_immediate_session("s0", false);
                } else {
                    sched.note_session_dirty("s0");
                    let _ = sched.request_streaming(false);
                    let _ = sched.on_slow_timer_fired();
                }
                match sched.begin_flush(false, order.clone(), |_, _| true) {
                    PersistPlan::Delta { dirty_ids, .. } => {
                        let snaps: Vec<Session> = sessions
                            .iter()
                            .filter(|s| dirty_ids.contains(&s.id))
                            .map(storage::snapshot_for_save)
                            .collect();
                        opt_cloned_entries += snaps.iter().map(|s| s.entries.len()).sum::<usize>();
                        opt_flushes += 1;
                        // Simulate streaming delta arriving while save is in flight: must NOT re-flush immediately.
                        sched.note_session_dirty("s0");
                        let _ = sched.request_streaming(false);
                        let after = sched.on_flush_ok();
                        assert!(!after.flush_now);
                    }
                    PersistPlan::Full => {
                        let snaps: Vec<Session> = sessions.iter().map(storage::snapshot_for_save).collect();
                        opt_cloned_entries += snaps.iter().map(|s| s.entries.len()).sum::<usize>();
                        opt_flushes += 1;
                        let _ = sched.on_flush_ok();
                    }
                    PersistPlan::None => {}
                }
            }
            let opt_ms = t1.elapsed().as_secs_f64() * 1000.0;
            println!(
                "  total={total_entries:>7} entries | flushes: {base_flushes}->{opt_flushes} | cloned_entries: {base_cloned_entries}->{opt_cloned_entries} | baseline={base_ms:>8.2} ms | optimized={opt_ms:>7.2} ms | speedup={:>6.1}x",
                base_ms / opt_ms.max(0.001)
            );
        }
    }

    #[test]
    fn event_notify_scheduler_skips_invisible_and_uses_remaining_cooldown() {
        let mut sched = EventNotifyScheduler::new();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);

        // Invisible batch (e.g. PreTurnTiming / MemoryBound / background TextDelta):
        // must Skip and must NOT consume the cooldown before the first real event.
        assert_eq!(sched.on_batch(false, false, at(0)), NotifyPlan::Skip);
        assert_eq!(sched.on_batch(false, true, at(1)), NotifyPlan::Now);

        // Visible delta 11ms after last paint (at 12ms): schedules ONLY the remaining 5ms,
        // NOT a full cooldown window.
        assert_eq!(
            sched.on_batch(false, true, at(12)),
            NotifyPlan::Defer(Some(Duration::from_millis(5)))
        );
        // Another delta while timer is already armed does not spawn a second timer.
        assert_eq!(sched.on_batch(false, true, at(14)), NotifyPlan::Defer(None));

        // Timer fires at 17ms -> repaints once and advances last_notify.
        assert!(sched.on_timer_fired(at(17)));

        // Immediate event (e.g. first text token / StageStarted / ToolUpsert) 2ms later
        // bypasses cooldown completely.
        assert_eq!(sched.on_batch(true, true, at(19)), NotifyPlan::Now);

        // Deferred event at 24ms arms timer for 11ms; an immediate event at 26ms clears
        // pending so when the earlier timer fires at 35ms it does NOT trigger a redundant repaint.
        assert_eq!(
            sched.on_batch(false, true, at(24)),
            NotifyPlan::Defer(Some(Duration::from_millis(11)))
        );
        assert_eq!(sched.on_batch(true, true, at(26)), NotifyPlan::Now);
        assert!(!sched.on_timer_fired(at(35)));
    }

    #[test]
    fn event_is_visible_for_active_filters_bookkeeping_and_background_streams() {
        let active = "sess-a";
        let bg = "sess-b";

        assert!(event_is_visible_for_active(
            &AgentEvent::TextDelta {
                session_id: active.into(),
                node_id: "n".into(),
                delta: "hi".into(),
            },
            active
        ));
        assert!(!event_is_visible_for_active(
            &AgentEvent::TextDelta {
                session_id: bg.into(),
                node_id: "n".into(),
                delta: "hi".into(),
            },
            active
        ));
        assert!(event_is_visible_for_active(
            &AgentEvent::CheckpointCreated {
                session_id: active.into(),
                prompt_id: "p1".into(),
                checkpoint: "abc".into(),
            },
            active
        ));
        assert!(!event_is_visible_for_active(
            &AgentEvent::CheckpointCreated {
                session_id: bg.into(),
                prompt_id: "p1".into(),
                checkpoint: "abc".into(),
            },
            active
        ));
        assert!(!event_is_visible_for_active(
            &AgentEvent::PreTurnTiming {
                session_id: active.into(),
                timing: crate::backend::PreTurnTiming::default(),
            },
            active
        ));
        assert!(!event_is_visible_for_active(
            &AgentEvent::MemoryBound {
                session_id: active.into(),
                handle: crate::backend::MemoryHandle::Claude("c1".into()),
            },
            active
        ));
        assert!(!event_is_visible_for_active(
            &AgentEvent::PreambleRecorded {
                session_id: active.into(),
                key: "k".into(),
                fingerprint: 1,
            },
            active
        ));
        assert!(!event_is_visible_for_active(
            &AgentEvent::StageTiming {
                session_id: active.into(),
                node_id: "n".into(),
                label: "Lead".into(),
                timing: crate::backend::StageTiming::default(),
            },
            active
        ));
        assert!(event_is_visible_for_active(
            &AgentEvent::ToolEnded {
                session_id: active.into(),
                node_id: "n".into(),
                tool_id: "t1".into(),
            },
            active
        ));
    }

    #[test]
    fn frame_perf_meter_flushes_after_one_second_and_resets() {
        let t0 = Instant::now();
        let mut meter = FramePerfMeter::new(t0);

        assert!(meter
            .record(
                t0 + Duration::from_millis(100),
                t0 + Duration::from_millis(102),
                true,
            )
            .is_none());
        assert!(meter
            .record(
                t0 + Duration::from_millis(200),
                t0 + Duration::from_millis(203),
                false,
            )
            .is_none());
        assert!(meter
            .record(
                t0 + Duration::from_millis(500),
                t0 + Duration::from_millis(501),
                true,
            )
            .is_none());
        assert!(meter
            .record(
                t0 + Duration::from_millis(999),
                t0 + Duration::from_millis(999) + Duration::from_micros(500),
                true,
            )
            .is_none());

        let line = meter
            .record(
                t0 + Duration::from_millis(1050),
                t0 + Duration::from_millis(1054),
                false,
            )
            .expect("expected flush line after one second");

        assert!(line.contains("count=5"), "unexpected line: {line}");
        assert!(line.contains("animating(n=3 "), "unexpected line: {line}");
        assert!(line.contains("idle(n=2 "), "unexpected line: {line}");
        assert_eq!(meter.len, 0);
        assert_eq!(meter.write_idx, 0);
    }
}
