//! Wire builders for the phone remote's proto-2 snapshot additions (see `mobile/PROTOCOL.md`).
//!
//! Everything here is additive: the pre-existing snapshot fields are produced by
//! `runtime_perf::serialize_remote_state_snapshot_json`, the single source of truth for the
//! snapshot, which calls into this module for the new parts.

use std::time::Instant;

use serde::Serialize;

use crate::model::{
    ActiveWorkerSnapshot, FileDiff, FlightEntry, Session, WORKER_ERROR_PREFIX, WorkerAction,
    WorkerActivity, WorkerWait, is_delegated_worker_id,
};
use crate::ui::activity::{ActivityLog, LeadWait, SegKind, TrackOutcome, TrackRole};

/// A turn body larger than this is cut to its tail (`body_truncated: true`).
pub(super) const REMOTE_BODY_CAP: usize = 64 * 1024;
/// Whole-snapshot budget; the oldest entries are dropped beyond it (`truncated_older`).
pub(super) const REMOTE_SNAPSHOT_BUDGET: usize = 1_500_000;
/// Longest approval command a phone is guaranteed to be shown whole. The phone may never approve
/// text it did not see, so a longer one can only be approved on the desktop.
pub(super) const REMOTE_COMMAND_CAP: usize = 128 * 1024;
pub(super) const REMOTE_SESSIONS_CAP: usize = 60;
pub(super) const DELEGATED_TAIL_CAP: usize = 4 * 1024;
pub(super) const MAX_DELEGATED: usize = 8;
pub(super) const MAX_ACTIVITY_TOOLS: usize = 64;
pub(super) const MAX_ACTIVITY_SEGS: usize = 200;
pub(super) const MAX_DIFF_TOP: usize = 20;
const MAX_WORKER_RECENT: usize = 5;
const MAX_WORKER_SLOWEST: usize = 3;

/// Per-snapshot inputs that do not live on the `Session`s themselves.
#[derive(Clone, Copy)]
pub(super) struct RemoteSnapshotCtx<'a> {
    /// Follow-up prompts queued behind the active session's run.
    pub queued: usize,
    /// Activity log of the active session's latest run, if any.
    pub activity: Option<&'a ActivityLog>,
    /// The first pending question's text for a (possibly background) session, if it waits for
    /// the user's answer.
    pub question_of: &'a dyn Fn(&str) -> Option<String>,
    /// Monotonic "now" used for live elapsed values.
    pub now: Instant,
    /// Epoch milliseconds, announced as `server_now_ms`.
    pub now_ms: u64,
    /// `config.safety.bypass_permissions`.
    pub bypass: bool,
    /// Latest attention event (filled in by the push tracker; `None` = none yet).
    pub attention: Option<&'a Attention>,
    /// The desktop's own session when the shown one may differ (`None`: the shown one).
    pub desktop_id: Option<&'a str>,
    /// The `needs_you` array, already serialized.
    pub needs_you: &'a str,
    /// Held follow-ups of the shown session.
    pub held: &'a [HeldWire],
    pub actions: ActionsWire,
    /// The suggested reply of the shown session, if one should show.
    pub suggestion: Option<&'a str>,
    /// The shown session's "Check the work", if it was ever run.
    pub check: Option<&'a CheckWire>,
}

#[derive(Serialize)]
pub(super) struct CheckWire {
    /// `"running" | "passed" | "failed" | "broken"`.
    pub state: &'static str,
    pub command: String,
    pub headline: String,
    pub stale: bool,
}

#[derive(Serialize)]
pub(super) struct HeldWire {
    pub id: String,
    pub text: String,
    pub truncated: bool,
    pub attachments: usize,
}

/// Which `run_action`s are allowed right now.
#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct ActionsWire {
    pub review: bool,
    pub retry: bool,
    pub execute_plan: bool,
    pub check: bool,
}

fn no_question(_: &str) -> Option<String> {
    None
}

impl RemoteSnapshotCtx<'_> {
    /// A context with no activity, no queue and no pending questions.
    pub(super) fn bare() -> RemoteSnapshotCtx<'static> {
        RemoteSnapshotCtx {
            queued: 0,
            activity: None,
            question_of: &no_question,
            now: Instant::now(),
            now_ms: 0,
            bypass: false,
            attention: None,
            desktop_id: None,
            needs_you: "[]",
            held: &[],
            actions: ActionsWire::default(),
            suggestion: None,
            check: None,
        }
    }
}

/// The latest attention-worthy event in ANY session (approval asked, question asked, run
/// finished, run failed). `seq` grows by one per event so the phone can notify without diffing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Attention {
    pub seq: u64,
    /// `"approval" | "question" | "run_finished" | "run_failed"`, `null` before the first event.
    pub kind: Option<&'static str>,
    pub session_id: String,
    pub title: String,
    pub text: String,
    /// New at each desktop start, so a phone knows when `seq` started over.
    pub epoch: String,
    /// The latest events, oldest first.
    pub recent: std::collections::VecDeque<AttentionEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct AttentionEvent {
    pub seq: u64,
    pub kind: &'static str,
    pub session_id: String,
    pub title: String,
    pub text: String,
    pub at_ms: u64,
}

/// Single-line, whitespace-collapsed, at most `max` chars.
pub(super) fn single_line(raw: &str, max: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max).collect()
}

/// The last `max` bytes of `s`, cut on a char boundary. Zero-copy.
/// The first `max` bytes of `s`, cut back to a char boundary.
pub(super) fn head_str(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut cut = max;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

pub(super) fn tail_str(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut cut = s.len() - max;
    while cut < s.len() && !s.is_char_boundary(cut) {
        cut += 1;
    }
    &s[cut..]
}

// ---------------------------------------------------------------------------
// context / lead / activity / diff
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(super) struct ContextWire {
    used: u64,
    cap: u64,
    pct: f32,
}

pub(super) fn build_context(active: &Session) -> ContextWire {
    let used = active.active_context_tokens();
    let cap = active
        .nodes
        .first()
        .map(|n| n.model.context_window_tokens())
        .unwrap_or(200_000)
        .max(1);
    let pct = ((used as f32 / cap as f32) * 100.0).clamp(0.0, 100.0);
    ContextWire {
        used,
        cap,
        pct: (pct * 10.0).round() / 10.0,
    }
}

#[derive(Serialize)]
pub(super) struct LeadToolWire<'a> {
    verb: &'a str,
    target: &'a str,
    /// Run-relative start of the open tool (compare with `elapsed_ms`).
    since_ms: u32,
}

#[derive(Serialize)]
pub(super) struct LeadWire<'a> {
    wait: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool: Option<LeadToolWire<'a>>,
    model_ms: u64,
    tool_ms: u64,
    workers_ms: u64,
    elapsed_ms: u64,
}

pub(super) fn build_lead<'a>(
    log: &'a ActivityLog,
    approval_pending: bool,
    now: Instant,
) -> LeadWire<'a> {
    let (wait, tool) = if log.is_finished() {
        (None, None)
    } else if approval_pending {
        (Some("approval"), None)
    } else {
        match log.lead_wait() {
            Some(LeadWait::Tool(t)) => (
                Some("tool"),
                Some(LeadToolWire {
                    verb: &t.verb,
                    target: &t.target,
                    since_ms: log.rel_ms_of(t.start),
                }),
            ),
            Some(LeadWait::Workers(_)) => (Some("workers"), None),
            Some(LeadWait::Model(_)) => (Some("model"), None),
            None => (None, None),
        }
    };
    let (model_ms, tool_ms, workers_ms) = log.lead_time_split_ms(now).unwrap_or((0, 0, 0));
    let elapsed_ms = match log.finished {
        Some((t, _)) => t.saturating_duration_since(log.started_at).as_millis() as u64,
        None => now.saturating_duration_since(log.started_at).as_millis() as u64,
    };
    LeadWire {
        wait,
        tool,
        model_ms,
        tool_ms,
        workers_ms,
        elapsed_ms,
    }
}

#[derive(Serialize)]
pub(super) struct SegWire {
    kind: &'static str,
    start_ms: u32,
    end_ms: Option<u32>,
}

#[derive(Serialize)]
pub(super) struct TrackWire<'a> {
    name: &'a str,
    role: &'static str,
    model: &'a str,
    provider: &'static str,
    outcome: &'static str,
    model_ms: u64,
    tool_ms: u64,
    workers_ms: u64,
    segs: Vec<SegWire>,
}

#[derive(Serialize)]
pub(super) struct ActToolWire<'a> {
    track: usize,
    verb: &'a str,
    target: &'a str,
    start_ms: u32,
    end_ms: Option<u32>,
}

#[derive(Serialize)]
pub(super) struct ActivityWire<'a> {
    total_ms: u32,
    finished: bool,
    tracks: Vec<TrackWire<'a>>,
    tools: Vec<ActToolWire<'a>>,
}

fn seg_kind_label(k: SegKind) -> &'static str {
    match k {
        SegKind::Queued => "queued",
        SegKind::Thinking => "thinking",
        SegKind::Working => "working",
        SegKind::Tool => "tool",
        SegKind::Approval => "approval",
    }
}

fn outcome_label(o: TrackOutcome) -> &'static str {
    match o {
        TrackOutcome::Running => "running",
        TrackOutcome::Done => "done",
        TrackOutcome::Failed => "failed",
        TrackOutcome::Stopped | TrackOutcome::Retrying => "stopped",
    }
}

pub(super) fn build_activity<'a>(log: &'a ActivityLog, now: Instant) -> ActivityWire<'a> {
    let stop = log.finished.map(|(t, _)| t).unwrap_or(now);
    let n = log.tracks.len().max(1);
    let seg_quota = (MAX_ACTIVITY_SEGS / n).max(1);
    let tracks = log
        .tracks
        .iter()
        .map(|t| {
            let (model_ms, tool_ms, workers_ms) = t.split.totals(stop);
            let skip = t.segs.len().saturating_sub(seg_quota);
            TrackWire {
                name: &t.name,
                role: match t.role {
                    TrackRole::Lead => "lead",
                    TrackRole::Worker => "worker",
                },
                model: &t.model_name,
                provider: t.provider.cli_label(),
                outcome: outcome_label(t.outcome),
                model_ms,
                tool_ms,
                workers_ms,
                segs: t
                    .segs
                    .iter()
                    .skip(skip)
                    .map(|s| SegWire {
                        kind: seg_kind_label(s.kind),
                        start_ms: log.rel_ms_of(s.start),
                        end_ms: s.end.map(|e| log.rel_ms_of(e)),
                    })
                    .collect(),
            }
        })
        .collect();
    let skip = log.tools.len().saturating_sub(MAX_ACTIVITY_TOOLS);
    let tools = log
        .tools
        .iter()
        .skip(skip)
        .map(|t| ActToolWire {
            track: t.track,
            verb: &t.verb,
            target: &t.target,
            start_ms: log.rel_ms_of(t.start),
            end_ms: t.end.map(|e| log.rel_ms_of(e)),
        })
        .collect();
    ActivityWire {
        total_ms: log.total_ms(),
        finished: log.is_finished(),
        tracks,
        tools,
    }
}

#[derive(Serialize)]
pub(super) struct DiffTopWire<'a> {
    path: &'a str,
    added: usize,
    removed: usize,
}

#[derive(Serialize)]
pub(super) struct DiffWire<'a> {
    files: usize,
    added: usize,
    removed: usize,
    top: Vec<DiffTopWire<'a>>,
}

pub(super) fn build_diff(diffs: &[FileDiff]) -> DiffWire<'_> {
    let mut top: Vec<&FileDiff> = diffs.iter().collect();
    top.sort_by(|a, b| {
        (b.added + b.removed)
            .cmp(&(a.added + a.removed))
            .then_with(|| a.path.cmp(&b.path))
    });
    top.truncate(MAX_DIFF_TOP);
    DiffWire {
        files: diffs.len(),
        added: diffs.iter().map(|d| d.added).sum(),
        removed: diffs.iter().map(|d| d.removed).sum(),
        top: top
            .into_iter()
            .map(|d| DiffTopWire {
                path: &d.path,
                added: d.added,
                removed: d.removed,
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// delegated worker bubbles + Subagents rows
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(super) struct DelegatedToolWire<'a> {
    verb: &'a str,
    target: &'a str,
}

#[derive(Serialize)]
pub(super) struct DelegatedWire<'a> {
    id: &'a str,
    parent_id: &'a str,
    /// The last prompt before this bubble: a lead reuses one turn id for every reply, so `parent_id`
    /// alone does not say which reply the worker belongs to.
    #[serde(skip_serializing_if = "str::is_empty")]
    prompt_id: &'a str,
    wave: usize,
    idx: usize,
    role: &'a str,
    model: &'a str,
    provider: &'static str,
    streaming: bool,
    body_tail: &'a str,
    body_len: usize,
    thinking: bool,
    tool_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_tool: Option<DelegatedToolWire<'a>>,
    duration: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

/// `(parent_id, wave, idx)` of a delegated worker turn id (`<lead>~dw<wave>-<idx>`).
fn split_delegated_id(id: &str) -> Option<(&str, usize, usize)> {
    let (parent, tail) = id.rsplit_once("~dw")?;
    let (wave, idx) = tail.split_once('-')?;
    Some((parent, wave.parse().ok()?, idx.parse().ok()?))
}

/// The worker chat bubbles that `remote_visible_entries` filters out of `entries`, newest wave
/// first, at most [`MAX_DELEGATED`].
pub(super) fn build_delegated(entries: &[FlightEntry]) -> Vec<DelegatedWire<'_>> {
    let mut out: Vec<DelegatedWire<'_>> = Vec::new();
    let mut prompt_id = "";
    for (i, e) in entries.iter().enumerate() {
        if let FlightEntry::Prompt { id, .. } = e {
            prompt_id = id;
        }
        let FlightEntry::AgentTurn {
            id,
            role,
            model,
            body,
            duration_label,
            tools,
            streaming,
            thinking,
            ..
        } = e
        else {
            continue;
        };
        if !is_delegated_worker_id(id) {
            continue;
        }
        let Some((parent_id, wave, idx)) = split_delegated_id(id) else {
            continue;
        };
        let error = match entries.get(i + 1) {
            Some(FlightEntry::SystemNote {
                text,
                is_error: true,
            }) => text.strip_prefix(WORKER_ERROR_PREFIX),
            _ => None,
        };
        out.push(DelegatedWire {
            id,
            parent_id,
            prompt_id,
            wave,
            idx,
            role,
            model: &model.display_name,
            provider: model.provider.cli_label(),
            streaming: *streaming,
            body_tail: tail_str(body, DELEGATED_TAIL_CAP),
            body_len: body.len(),
            thinking: *thinking,
            tool_count: tools.len(),
            last_tool: tools.last().map(|t| DelegatedToolWire {
                verb: &t.verb,
                target: &t.target,
            }),
            duration: duration_label,
            error,
        });
    }
    out.sort_by(|a, b| b.wave.cmp(&a.wave).then(a.idx.cmp(&b.idx)));
    out.truncate(MAX_DELEGATED);
    out
}

#[derive(Serialize)]
pub(super) struct WorkerActivityWire<'a> {
    phase: &'static str,
    tool: &'a str,
    arg: &'a str,
    tool_started_ms: u64,
    phase_started_ms: u64,
    started_ms: u64,
    last_event_ms: u64,
    steps: u32,
    model_ms: u64,
    tool_ms: u64,
    recent: &'a [WorkerAction],
    slowest: &'a [WorkerAction],
}

/// `None` when the worker reported no activity at all.
pub(super) fn worker_activity_wire(w: &ActiveWorkerSnapshot) -> Option<WorkerActivityWire<'_>> {
    let a: &WorkerActivity = &w.activity;
    if *a == WorkerActivity::default() {
        return None;
    }
    let recent_from = a.recent.len().saturating_sub(MAX_WORKER_RECENT);
    Some(WorkerActivityWire {
        phase: match a.phase {
            WorkerWait::Starting => "starting",
            WorkerWait::Model => "model",
            WorkerWait::Tool => "tool",
            WorkerWait::Approval => "approval",
            WorkerWait::Idle => "idle",
        },
        tool: &a.tool,
        arg: &a.arg,
        tool_started_ms: a.tool_started_ms,
        phase_started_ms: a.phase_started_ms,
        started_ms: a.started_ms,
        last_event_ms: a.last_event_ms,
        steps: a.steps,
        model_ms: a.model_ms,
        tool_ms: a.tool_ms,
        recent: &a.recent[recent_from..],
        slowest: &a.slowest[..a.slowest.len().min(MAX_WORKER_SLOWEST)],
    })
}

/// Byte counter that discards what is written (sizes a value without allocating it).
pub(super) struct CountingWriter(pub usize);

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn json_len<T: Serialize>(v: &T) -> usize {
    let mut w = CountingWriter(0);
    let _ = serde_json::to_writer(&mut w, v);
    w.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_str_keeps_the_end_on_a_char_boundary() {
        assert_eq!(tail_str("hello", 10), "hello");
        assert_eq!(tail_str("hello", 3), "llo");
        // 'é' is two bytes: cutting inside it moves forward to the next boundary.
        assert_eq!(tail_str("aéb", 2), "b");
        assert_eq!(tail_str("aéb", 3), "éb");
        assert_eq!(tail_str("", 4), "");
    }

    #[test]
    fn delegated_id_parses_parent_wave_and_index() {
        assert_eq!(
            split_delegated_id("lead-t1-m2~dw3-1"),
            Some(("lead-t1-m2", 3, 1))
        );
        assert_eq!(split_delegated_id("lead-t1"), None);
        assert_eq!(split_delegated_id("lead~dwx-1"), None);
    }
}
