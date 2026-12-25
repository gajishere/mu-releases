//! Pure helpers for session search, rail ordering/rename, prompt history and palette
//! selection. Nothing here touches GPUI state; everything is unit-tested.
//!
//! Behaviours the plan left open are marked with `CHOICE:`.

use crate::model::{FlightEntry, Session, WorkerAction, WorkerActivity, WorkerWait};
use std::collections::HashSet;
use std::ops::Range;

// ---------------------------------------------------------------------------
// Search (transcript + rail filter)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHit {
    pub session_id: String,
    pub entry_idx: Option<usize>,
    pub snippet: Option<String>,
    pub title_match: bool,
}

/// Snippet context (chars on each side of the match) used by `search_sessions`.
const SNIPPET_RADIUS: usize = 40;

/// Case-insensitive search over title / project name / branch (the rail's existing
/// filter fields) and over prompt and agent-turn bodies (earliest matching entry).
/// Title matches come first, then body-only matches, each in input order.
/// The query is trimmed; fewer than 2 chars yields no hits.
pub fn search_sessions(sessions: &[Session], query: &str, limit: usize) -> Vec<SessionHit> {
    let q = query.trim();
    if limit == 0 || q.chars().count() < 2 {
        return Vec::new();
    }
    let mut title_hits: Vec<SessionHit> = Vec::new();
    let mut body_hits: Vec<SessionHit> = Vec::new();
    for s in sessions {
        let title_match = find_ci(&s.title, q).is_some()
            || find_ci(&s.project_name(), q).is_some()
            || find_ci(&s.branch, q).is_some();
        // Once the title bucket alone fills the limit nothing else can survive truncation.
        if !title_match && title_hits.len() >= limit {
            continue;
        }
        let body = s.entries.iter().enumerate().find_map(|(i, e)| {
            let text = match e {
                FlightEntry::Prompt { text, .. } => text.as_str(),
                FlightEntry::AgentTurn { body, .. } => body.as_str(),
                _ => return None, // system notes etc. are skipped
            };
            find_ci(text, q).map(|m| (i, make_snippet(text, m, SNIPPET_RADIUS)))
        });
        let (entry_idx, snippet) = match body {
            Some((i, sn)) => (Some(i), Some(sn)),
            None => (None, None),
        };
        if !title_match && entry_idx.is_none() {
            continue;
        }
        let hit = SessionHit {
            session_id: s.id.clone(),
            entry_idx,
            snippet,
            title_match,
        };
        if title_match {
            title_hits.push(hit);
        } else {
            body_hits.push(hit);
        }
    }
    title_hits.extend(body_hits);
    title_hits.truncate(limit);
    title_hits
}

/// Case-insensitive find returning a byte range valid in the ORIGINAL `hay`.
/// ASCII needle: byte-wise ASCII-insensitive scan (match edges are always char
/// boundaries because ASCII bytes never occur inside multibyte sequences).
/// Non-ASCII needle: per-char comparison of `char::to_lowercase()` streams from each
/// char boundary; a match must end exactly at a char boundary of `hay`.
/// The haystack is never lowercased wholesale (offsets would not map back, e.g. `İ`).
/// CHOICE: an empty needle returns `None`. An ASCII needle does not match through
/// multi-char lowercase expansions (`İ` does not match `i`), and Unicode case
/// folding beyond `to_lowercase` (e.g. Kelvin sign vs `k`) is not applied.
pub fn find_ci(hay: &str, needle: &str) -> Option<Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    if needle.is_ascii() {
        let nb = needle.as_bytes();
        let hb = hay.as_bytes();
        let n = nb.len();
        if hb.len() < n {
            return None;
        }
        // First-byte prefilter: only compare the tail where the first byte matches.
        let (lo, up) = (nb[0].to_ascii_lowercase(), nb[0].to_ascii_uppercase());
        for i in 0..=hb.len() - n {
            let c = hb[i];
            if (c == lo || c == up) && hb[i + 1..i + n].eq_ignore_ascii_case(&nb[1..]) {
                return Some(i..i + n);
            }
        }
        return None;
    }
    let needle_lc: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    for (start, _) in hay.char_indices() {
        let mut ni = 0usize;
        let mut matched_end = None;
        'scan: for (off, c) in hay[start..].char_indices() {
            for lc in c.to_lowercase() {
                if ni >= needle_lc.len() || lc != needle_lc[ni] {
                    break 'scan;
                }
                ni += 1;
            }
            if ni == needle_lc.len() {
                matched_end = Some(start + off + c.len_utf8());
                break;
            }
        }
        if let Some(end) = matched_end {
            return Some(start..end);
        }
    }
    None
}

/// Largest char boundary <= `i` (and <= `s.len()`).
fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Text around match `m` with `radius_chars` chars of context each side, whitespace
/// runs collapsed to a single space, and `…` marking each cut end. Out-of-range or
/// mid-char range ends are clamped to valid char boundaries rather than panicking.
pub fn make_snippet(text: &str, m: Range<usize>, radius_chars: usize) -> String {
    let s = floor_boundary(text, m.start);
    let e = floor_boundary(text, m.end).max(s);
    let mut ws = s;
    for (i, _) in text[..s].char_indices().rev().take(radius_chars) {
        ws = i;
    }
    let mut we = e;
    for (i, c) in text[e..].char_indices().take(radius_chars) {
        we = e + i + c.len_utf8();
    }
    let body = text[ws..we].split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(body.len() + 6);
    if ws > 0 {
        out.push('…');
    }
    out.push_str(&body);
    if we < text.len() {
        out.push('…');
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailRow {
    pub idx: usize,
    pub entry_idx: Option<usize>,
    pub snippet: Option<String>,
}

/// Map hits to rail rows via `index_of(session_id)`; hits whose session no longer
/// exists are dropped. Hit order is preserved.
pub fn rows_from_hits(
    hits: &[SessionHit],
    index_of: &dyn Fn(&str) -> Option<usize>,
) -> Vec<RailRow> {
    hits.iter()
        .filter_map(|h| {
            index_of(&h.session_id).map(|idx| RailRow {
                idx,
                entry_idx: h.entry_idx,
                snippet: h.snippet.clone(),
            })
        })
        .collect()
}

/// First transcript entry index to render so `entry_idx` is in the window, keeping one
/// entry of lead-in context, never moving the window start later than `start`, and
/// never past the last entry.
pub fn reveal_window_start(start: usize, entry_idx: usize, len: usize) -> usize {
    start
        .min(entry_idx.saturating_sub(1))
        .min(len.saturating_sub(1))
}

// ---------------------------------------------------------------------------
// Rename / pin / archive
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailMeta {
    pub pinned: bool,
    pub archived: bool,
    pub keep_visible: bool,
}

/// Indices (into `items`) to show: visible = `!archived || show_archived || keep_visible`;
/// pinned first, otherwise stable original order.
pub fn rail_order(items: &[RailMeta], show_archived: bool) -> Vec<usize> {
    let visible = |m: &RailMeta| !m.archived || show_archived || m.keep_visible;
    let mut out: Vec<usize> = (0..items.len())
        .filter(|&i| visible(&items[i]) && items[i].pinned)
        .collect();
    out.extend((0..items.len()).filter(|&i| visible(&items[i]) && !items[i].pinned));
    out
}

/// Neighbour to select when `idx` is archived: the next row in `order`, else the
/// previous. `None` if no other row exists.
/// CHOICE: if `idx` is not in `order`, the first row that is not `idx` is returned.
pub fn next_after_archive(order: &[usize], idx: usize) -> Option<usize> {
    match order.iter().position(|&i| i == idx) {
        Some(p) => order
            .get(p + 1)
            .or_else(|| p.checked_sub(1).and_then(|q| order.get(q)))
            .copied(),
        None => order.iter().copied().find(|&i| i != idx),
    }
}

/// Trim, collapse whitespace runs (incl. newlines) to one space, truncate to
/// `max_chars` chars on a char boundary (trailing space after the cut is trimmed).
/// `None` if the result is empty (or `max_chars == 0`).
pub fn sanitize_title(raw: &str, max_chars: usize) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = collapsed.chars().take(max_chars).collect();
    let cut = cut.trim_end();
    if cut.is_empty() {
        None
    } else {
        Some(cut.to_string())
    }
}

/// Whether the AI-naming pass should rename this session. Mirrors the placeholder
/// check in `submit_prompt` ("Workspace Session", "New Session", "Session N...").
/// Locked (user-renamed) titles are never auto-named.
pub fn title_needs_auto(title: &str, locked: bool) -> bool {
    !locked
        && (title == "Workspace Session" || title == "New Session" || title.starts_with("Session "))
}

// ---------------------------------------------------------------------------
// Prompt history
// ---------------------------------------------------------------------------

const HISTORY_CAP: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct PromptHistory {
    /// Newest first, deduped, capped at `HISTORY_CAP`.
    entries: Vec<String>,
    pos: Option<usize>,
    draft: String,
    shown: String,
}

impl PromptHistory {
    /// `entries` are newest first. CHOICE: duplicates (first occurrence wins) and
    /// empty entries are dropped here as well, then the list is capped at 200.
    pub fn new(entries: Vec<String>) -> Self {
        let mut seen = HashSet::new();
        let entries = entries
            .into_iter()
            .filter(|e| !e.trim().is_empty() && seen.insert(e.clone()))
            .take(HISTORY_CAP)
            .collect();
        Self {
            entries,
            ..Self::default()
        }
    }

    pub fn is_browsing(&self) -> bool {
        self.pos.is_some()
    }

    /// True while browsing and `current` is exactly the recalled (unedited) entry.
    pub fn is_showing(&self, current: &str) -> bool {
        self.pos.is_some() && current == self.shown
    }

    pub fn reset(&mut self) {
        self.pos = None;
        self.draft.clear();
        self.shown.clear();
    }

    /// Up key. `None` = let the textarea handle the key. Hijacks only when `current` is
    /// empty (starts browsing, remembering the draft) or equals the recalled entry.
    /// At the oldest entry it stays put (returns the same text).
    pub fn prev(&mut self, current: &str) -> Option<String> {
        match self.pos {
            None => {
                if current.is_empty() && !self.entries.is_empty() {
                    self.draft = current.to_string();
                    self.pos = Some(0);
                    self.shown = self.entries[0].clone();
                    Some(self.shown.clone())
                } else {
                    None
                }
            }
            Some(p) => {
                if current != self.shown {
                    self.reset();
                    return None;
                }
                if p + 1 < self.entries.len() {
                    self.pos = Some(p + 1);
                    self.shown = self.entries[p + 1].clone();
                }
                Some(self.shown.clone())
            }
        }
    }

    /// Down key. `None` = let the textarea handle it (not browsing, or text was edited).
    /// From the newest entry, exits browsing and returns the remembered draft.
    pub fn next(&mut self, current: &str) -> Option<String> {
        let p = self.pos?;
        if current != self.shown {
            self.reset();
            return None;
        }
        if p == 0 {
            let draft = std::mem::take(&mut self.draft);
            self.reset();
            return Some(draft);
        }
        self.pos = Some(p - 1);
        self.shown = self.entries[p - 1].clone();
        Some(self.shown.clone())
    }
}

/// The active session's user prompts newest first, then the other sessions (in the given
/// order, each newest first); deduped keeping the first occurrence; capped at `cap`.
/// Automation ("Auto" badge) prompts and empty prompts are skipped.
/// CHOICE: the trailing `[Attached: …]` display line is stripped here (idempotent with a
/// caller that also calls `strip_attachment_suffix`), so a prompt that was only
/// attachments counts as empty and is skipped.
pub fn collect_prompt_history(sessions: &[Session], active_id: &str, cap: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let ordered = sessions
        .iter()
        .filter(|s| s.id == active_id)
        .chain(sessions.iter().filter(|s| s.id != active_id));
    for s in ordered {
        for e in s.entries.iter().rev() {
            if out.len() >= cap {
                return out;
            }
            if let FlightEntry::Prompt { text, badge, .. } = e {
                if badge.as_deref() == Some("Auto") {
                    continue;
                }
                let t = strip_attachment_suffix(text);
                if t.trim().is_empty() {
                    continue;
                }
                if seen.insert(t.to_string()) {
                    out.push(t.to_string());
                }
            }
        }
    }
    out
}

/// Whether Up/Down may step prompt history: only on an empty composer (no popup can show)
/// or while the composer holds an unedited recalled entry (a recalled `@file` / `/skill`
/// must not trap the user behind the popup guard).
pub fn history_may_step(composer_empty: bool, history_showing_current: bool) -> bool {
    composer_empty || history_showing_current
}

/// `submit_prompt` stores display text as `"{text}\n[Attached: a, b]"` (or just
/// `"[Attached: a, b]"` when there is no text). Strip that final line (and the newline
/// before it); the mobile form `"{text}\n📎 a  📎 b"` (last line starting with a paperclip chip)
/// is stripped the same way; anything else is returned unchanged.
pub fn strip_attachment_suffix(s: &str) -> &str {
    let t = s.trim_end();
    let (head, last) = match t.rfind('\n') {
        Some(nl) => (&t[..nl], &t[nl + 1..]),
        None => ("", t),
    };
    if (last.starts_with("[Attached: ") && last.ends_with(']')) || last.starts_with('📎') {
        head
    } else {
        s
    }
}

// ---------------------------------------------------------------------------
// Held (app-side) message queue
// ---------------------------------------------------------------------------

/// Plans what to launch when a run completes or "Send now" is pressed.
/// Returns `(to_launch, keep_held)`; every input item ends up in exactly one of the two
/// (except `unconsumed` when cancelled, which is discarded as it always was).
/// Held items are released ONE AT A TIME and never join a launch that already has items, so
/// they never go onto a run's channel and stay editable until they actually start:
/// - Not cancelled, `unconsumed ++ deferred` non-empty: launch exactly that, keep all `held`.
/// - Not cancelled, nothing else to launch: launch only the first held item (via `to_launch`),
///   keep the rest.
/// - Cancelled (user pressed Stop): `unconsumed` is discarded, `deferred` (typed while the run
///   was cancelling) is still launched, all `held` is kept.
pub fn plan_release<T, H>(
    cancelled: bool,
    unconsumed: Vec<T>,
    deferred: Vec<T>,
    held: Vec<H>,
    to_launch: impl FnOnce(H) -> T,
) -> (Vec<T>, Vec<H>) {
    if cancelled {
        return (deferred, held);
    }
    let mut out = unconsumed;
    out.extend(deferred);
    if !out.is_empty() {
        return (out, held);
    }
    let mut rest = held.into_iter();
    match rest.next() {
        Some(first) => (vec![to_launch(first)], rest.collect()),
        None => (out, Vec::new()),
    }
}

/// Single-line preview of a queued message: whitespace runs (incl. newlines) collapse to one
/// space, and text longer than `max_chars` characters is cut and ends with an ellipsis (the
/// ellipsis counts toward `max_chars`). Counts `char`s, so multibyte text never splits.
/// Only a bounded prefix (`max_chars * 4` chars) is scanned, so huge inputs stay cheap.
pub fn queue_preview(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let bounded: String = text.chars().take(max_chars.saturating_mul(4)).collect();
    let collapsed = bounded.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = collapsed.chars().take(keep).collect();
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('…');
    out
}

/// Editing a held message restores it into the composer, which is only allowed when nothing
/// would be overwritten: no text and no staged images/files.
pub fn composer_blank_for_restore(text: &str, images: usize, files: usize) -> bool {
    text.trim().is_empty() && images == 0 && files == 0
}

// ---------------------------------------------------------------------------
// Palette selection
// ---------------------------------------------------------------------------

/// Move the selection by `delta`, wrapping at both ends; 0 when `len == 0`.
/// CHOICE: a stale `cur >= len` is clamped to the last row before stepping.
pub fn step_selection(cur: usize, len: usize, delta: i32) -> usize {
    if len == 0 {
        return 0;
    }
    let cur = cur.min(len - 1) as i64;
    (cur + delta as i64).rem_euclid(len as i64) as usize
}

pub fn clamp_selection(cur: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        cur.min(len - 1)
    }
}

// ---------------------------------------------------------------------------
// Background review helpers
// ---------------------------------------------------------------------------

/// A prompt sent while a run was live: badged "Queued" / "Queued · Mobile" or "Steer" / "Steer · Mobile".
fn is_queued_prompt(e: &FlightEntry) -> bool {
    matches!(e, FlightEntry::Prompt { badge: Some(b), .. }
        if b.starts_with("Queued") || b.starts_with("Steer"))
}

/// Where a background reviewer's turn belongs: before the first queued/steer prompt that follows
/// the last non-queued prompt (so it stays with the turn it reviewed), else at the end.
pub fn review_insert_index(entries: &[FlightEntry]) -> usize {
    let last_normal = entries
        .iter()
        .rposition(|e| matches!(e, FlightEntry::Prompt { .. }) && !is_queued_prompt(e));
    let start = last_normal.map_or(0, |i| i + 1);
    entries[start..]
        .iter()
        .position(is_queued_prompt)
        .map_or(entries.len(), |off| start + off)
}

/// Drops every approval request that is not review-tagged or worker-tagged, keeping tagged ones
/// in order, and promotes the first backlog item if `pending` ends up empty.
pub fn strip_run_approvals(
    pending: &mut Option<crate::model::ApprovalRequest>,
    backlog: &mut std::collections::VecDeque<crate::model::ApprovalRequest>,
) {
    use crate::backend::review::is_review_request_id;
    use crate::backend::workers::is_worker_request_id;
    let keep = |id: &str| is_review_request_id(id) || is_worker_request_id(id);
    if pending.as_ref().is_some_and(|p| !keep(&p.id)) {
        *pending = None;
    }
    backlog.retain(|r| keep(&r.id));
    if pending.is_none() {
        *pending = backlog.pop_front();
    }
}

/// Whether `node_id` is a turn of the first stage (`<id>`, later rounds `<id>-t2`), whose
/// conversation the context gauge shows.
pub fn is_first_stage_turn(nodes: &[crate::model::AgentNode], node_id: &str) -> bool {
    nodes.first().is_some_and(|n| {
        node_id.strip_prefix(n.id.as_str()).is_some_and(|round| {
            round.is_empty() || round.strip_prefix("-t").is_some_and(|r| r.parse::<u32>().is_ok())
        })
    })
}

pub fn reviewing_chip_label(elapsed_secs: u64) -> String {
    if elapsed_secs < 60 {
        format!("Reviewing diff\u{2026} {elapsed_secs}s")
    } else {
        format!("Reviewing diff\u{2026} {}m {:02}s", elapsed_secs / 60, elapsed_secs % 60)
    }
}

// ---------------------------------------------------------------------------
// Live activity wording (workers and the lead turn)
// ---------------------------------------------------------------------------

/// "8s", "3m 05s", "1h 02m".
pub fn format_elapsed_ms(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    }
}

/// Single-line display text: whitespace runs and control characters collapse to one space,
/// capped at `max` chars (the ellipsis counts toward `max`).
pub fn one_line(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let bounded: String = s
        .chars()
        .take(max.saturating_mul(4))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = bounded.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max.saturating_sub(1)).collect();
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('…');
    out
}

/// True for tools that run a shell command (so the UI can say "Running command").
pub fn is_command_tool(tool: &str) -> bool {
    let t = tool.trim().to_ascii_lowercase();
    if matches!(t.as_str(), "sh" | "cmd" | "run") {
        return true;
    }
    ["bash", "shell", "exec", "fastsh", "powershell", "terminal", "command"]
        .iter()
        .any(|k| t.contains(k))
}

/// "Running command: cargo test" / "Running read: src/model.rs" (no elapsed time).
pub fn tool_status_label(is_command: bool, tool: &str, arg: &str) -> String {
    let arg = one_line(arg, 100);
    let name = one_line(tool, 40);
    let head = if is_command {
        "Running command".to_string()
    } else if name.is_empty() {
        "Running tool".to_string()
    } else {
        format!("Running {name}")
    };
    if arg.is_empty() { head } else { format!("{head}: {arg}") }
}

/// Elapsed time since `start` (0 = unknown), never longer than the worker has been running.
fn elapsed_since(a: &WorkerActivity, start: u64, now_ms: u64) -> u64 {
    if start == 0 {
        return 0;
    }
    let open = now_ms.saturating_sub(start);
    if a.started_ms > 0 { open.min(now_ms.saturating_sub(a.started_ms)) } else { open }
}

/// The open phase's elapsed time. For a tool phase this is the whole continuous tool span (the
/// time that lands in `tool_ms` when it closes), not just the currently displayed call.
fn open_phase_ms(a: &WorkerActivity, now_ms: u64) -> u64 {
    elapsed_since(a, a.phase_started_ms, now_ms)
}

/// One-line live status of a worker: what it is waiting on right now.
pub fn worker_status_text(a: &WorkerActivity, now_ms: u64) -> String {
    match a.phase {
        WorkerWait::Starting => "Starting…".to_string(),
        WorkerWait::Idle => "Idle".to_string(),
        WorkerWait::Model => format!("Waiting for model · {}", format_elapsed_ms(open_phase_ms(a, now_ms))),
        WorkerWait::Approval => {
            format!("Waiting for approval · {}", format_elapsed_ms(open_phase_ms(a, now_ms)))
        }
        WorkerWait::Tool => {
            // The displayed call's own elapsed time (falls back to the span when unknown).
            let call = if a.tool_started_ms > 0 {
                elapsed_since(a, a.tool_started_ms, now_ms)
            } else {
                open_phase_ms(a, now_ms)
            };
            format!(
                "{} · {}",
                tool_status_label(is_command_tool(&a.tool), &a.tool, &a.arg),
                format_elapsed_ms(call)
            )
        }
    }
}

/// "model 4m 02s · commands & tools 12m 10s · workers 3m 00s"; a zero bucket is left out.
pub fn time_split_text(model_ms: u64, tool_ms: u64, workers_ms: u64) -> String {
    let mut parts = Vec::new();
    if model_ms > 0 {
        parts.push(format!("model {}", format_elapsed_ms(model_ms)));
    }
    if tool_ms > 0 {
        parts.push(format!("commands & tools {}", format_elapsed_ms(tool_ms)));
    }
    if workers_ms > 0 {
        parts.push(format!("workers {}", format_elapsed_ms(workers_ms)));
    }
    parts.join(" · ")
}

/// (model_ms, tool_ms): completed time plus the phase that is still open (approval waits count
/// as neither).
pub fn worker_time_split(a: &WorkerActivity, now_ms: u64) -> (u64, u64) {
    let open = open_phase_ms(a, now_ms);
    match a.phase {
        WorkerWait::Model => (a.model_ms.saturating_add(open), a.tool_ms),
        WorkerWait::Tool => (a.model_ms, a.tool_ms.saturating_add(open)),
        _ => (a.model_ms, a.tool_ms),
    }
}

/// Compact meta line: elapsed · steps · tokens · time split. `duration_ms` is the finished
/// duration (0 = unknown).
pub fn worker_meta_text(
    a: &WorkerActivity,
    tokens: Option<String>,
    running: bool,
    duration_ms: u64,
    now_ms: u64,
) -> String {
    let elapsed = if running {
        now_ms.saturating_sub(a.started_ms)
    } else if duration_ms > 0 {
        duration_ms
    } else {
        a.last_event_ms.saturating_sub(a.started_ms)
    };
    let mut parts = vec![format_elapsed_ms(elapsed)];
    if a.steps > 0 {
        parts.push(format!("{} step{}", a.steps, if a.steps == 1 { "" } else { "s" }));
    }
    parts.extend(tokens);
    let (m, t) = if running { worker_time_split(a, now_ms) } else { (a.model_ms, a.tool_ms) };
    if m + t > 0 {
        parts.push(time_split_text(m, t, 0));
    }
    parts.join(" · ")
}

/// "bash: cargo test --locked · 1m 32s · failed".
pub fn worker_action_text(a: &WorkerAction) -> String {
    let arg = one_line(&a.arg, 80);
    let name = one_line(&a.tool, 40);
    let head = if arg.is_empty() { name } else { format!("{name}: {arg}") };
    format!("{head} · {}{}", format_elapsed_ms(a.ms), if a.ok { "" } else { " · failed" })
}

// ---------------------------------------------------------------------------
// Settings search (word-prefix matching, highlight ranges)
// ---------------------------------------------------------------------------

/// Byte ranges of the alphanumeric runs ("words") of `text`.
fn alnum_spans(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            out.push(s..i);
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

/// If the lowercase of `word` starts with the (already lowercase) `qword`, returns the byte
/// end, within `word`, of the shortest whole-char prefix that covers it. Lowercasing can change
/// byte lengths, so the prefix is grown char by char instead of slicing at `qword.len()`.
fn prefix_end(word: &str, qword: &str) -> Option<usize> {
    let mut lower = String::with_capacity(qword.len() + 4);
    for (i, ch) in word.char_indices() {
        lower.extend(ch.to_lowercase());
        if lower.len() >= qword.len() {
            return if lower.starts_with(qword) { Some(i + ch.len_utf8()) } else { None };
        }
        if !qword.starts_with(lower.as_str()) {
            return None;
        }
    }
    None
}

fn word_prefix_hit(text: &str, spans: &[Range<usize>], qword: &str) -> bool {
    spans.iter().any(|s| prefix_end(&text[s.clone()], qword).is_some())
}

/// A multi-word query as a phrase over consecutive words of `text` (first word may match at
/// its end, middle words exactly, last word as a prefix), i.e. a substring of the title with
/// separators collapsed. Returns the byte range it covers.
fn phrase_in(text: &str, spans: &[Range<usize>], qwords: &[String]) -> Option<Range<usize>> {
    let k = qwords.len();
    if k < 2 || spans.len() < k {
        return None;
    }
    let lw: Vec<String> = spans.iter().map(|s| text[s.clone()].to_lowercase()).collect();
    for i in 0..=(lw.len() - k) {
        if !lw[i].ends_with(qwords[0].as_str()) || !lw[i + k - 1].starts_with(qwords[k - 1].as_str()) {
            continue;
        }
        if (1..k - 1).all(|j| lw[i + j] == qwords[j]) {
            let last = &spans[i + k - 1];
            // A failing window must not abort the scan: later windows may still match.
            if let Some(end) = prefix_end(&text[last.clone()], &qwords[k - 1]) {
                return Some(spans[i].start..last.start + end);
            }
        }
    }
    None
}

/// Length tier of a query word (in characters, not bytes): 1-char words match only title
/// prefixes, 2-char words also match an exact whole word elsewhere, 3+ match any word prefix.
fn qchars(q: &str) -> usize {
    q.chars().count()
}

fn word_exact_hit(text: &str, spans: &[Range<usize>], qword: &str) -> bool {
    spans.iter().any(|s| text[s.clone()].to_lowercase() == qword)
}

/// Hit of `qword` in a non-title text (description or keywords) under the length tiers.
fn loose_word_hit(text: &str, spans: &[Range<usize>], qword: &str) -> bool {
    match qchars(qword) {
        0 | 1 => false,
        2 => word_exact_hit(text, spans, qword),
        _ => word_prefix_hit(text, spans, qword),
    }
}

/// Sorts and merges overlapping or touching ranges.
fn merge_ranges(mut v: Vec<Range<usize>>) -> Vec<Range<usize>> {
    v.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(v.len());
    for r in v {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// Result of matching one settings row: where to highlight in the visible title and
/// description, and (when the row matched only through hidden keywords) which keyword.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingMatch {
    pub title_ranges: Vec<Range<usize>>,
    pub desc_ranges: Vec<Range<usize>>,
    /// First hidden keyword that satisfied a query word which matched nothing visible.
    pub via_keyword: Option<String>,
}

/// A settings search query, split and lowercased once so rows can be tested cheaply.
/// Words are split on non-alphanumerics (so `read-only` is `read` + `only`). A row matches
/// iff EVERY word is a prefix of some word in its title, description or hidden keywords
/// (case-insensitive), or the whole multi-word query is a phrase inside the title.
#[derive(Debug, Clone, Default)]
pub struct SettingsQuery {
    words: Vec<String>,
}

impl SettingsQuery {
    pub fn new(raw: &str) -> Self {
        let words = alnum_spans(raw).into_iter().map(|s| raw[s].to_lowercase()).collect();
        Self { words }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// `None` when the row does not match. An empty query matches everything with no highlights.
    pub fn match_row(&self, title: &str, desc: &str, keywords: &str) -> Option<SettingMatch> {
        if self.words.is_empty() {
            return Some(SettingMatch::default());
        }
        let tspans = alnum_spans(title);
        let dspans = alnum_spans(desc);
        let kspans = alnum_spans(keywords);
        let phrase = phrase_in(title, &tspans, &self.words).is_some();
        let mut all = true;
        let mut via: Option<String> = None;
        for q in &self.words {
            if word_prefix_hit(title, &tspans, q) || loose_word_hit(desc, &dspans, q) {
                continue;
            }
            let kw = kspans.iter().find(|s| loose_word_hit(keywords, std::slice::from_ref(*s), q));
            match kw {
                Some(s) => {
                    if via.is_none() {
                        via = Some(keywords[s.clone()].to_lowercase());
                    }
                }
                None => {
                    all = false;
                    break;
                }
            }
        }
        if !all && !phrase {
            return None;
        }
        Some(SettingMatch {
            title_ranges: self.highlight(title),
            desc_ranges: self.highlight_desc(desc),
            via_keyword: if all { via } else { None },
        })
    }

    /// Whether every query word hits some text of `texts` under the title tier (any word
    /// prefix). For visible labels such as shortcut names and key chips. Empty query: true.
    pub fn matches_all(&self, texts: &[&str]) -> bool {
        let spans: Vec<Vec<Range<usize>>> = texts.iter().map(|t| alnum_spans(t)).collect();
        self.words
            .iter()
            .all(|q| texts.iter().zip(&spans).any(|(t, s)| word_prefix_hit(t, s, q)))
    }

    /// Like [`Self::highlight`] but for descriptions: applies the length tiers (1-char words
    /// never highlight, 2-char words only as an exact whole word) and no phrase hit.
    pub fn highlight_desc(&self, text: &str) -> Vec<Range<usize>> {
        if self.words.is_empty() || text.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for s in alnum_spans(text) {
            let w = &text[s.clone()];
            for q in &self.words {
                match qchars(q) {
                    0 | 1 => {}
                    2 => {
                        if w.to_lowercase() == *q {
                            out.push(s.clone());
                        }
                    }
                    _ => {
                        if let Some(e) = prefix_end(w, q) {
                            out.push(s.start..s.start + e);
                        }
                    }
                }
            }
        }
        merge_ranges(out)
    }

    /// Byte ranges (char boundaries, sorted, merged) of title-like `text` to highlight.
    pub fn highlight(&self, text: &str) -> Vec<Range<usize>> {
        if self.words.is_empty() || text.is_empty() {
            return Vec::new();
        }
        let spans = alnum_spans(text);
        let mut out = Vec::new();
        for s in &spans {
            let w = &text[s.clone()];
            for q in &self.words {
                if let Some(e) = prefix_end(w, q) {
                    out.push(s.start..s.start + e);
                }
            }
        }
        if let Some(r) = phrase_in(text, &spans, &self.words) {
            out.push(r);
        }
        merge_ranges(out)
    }
}

/// `text` cut to at most `max` characters, with an ellipsis when something was dropped.
pub fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut s: String = text.chars().take(max).collect();
    s.push('\u{2026}');
    s
}

/// One-shot form of [`SettingsQuery::match_row`] (the overlay parses the query once per
/// render and uses the struct directly).
#[allow(dead_code)]
pub fn setting_match(query: &str, title: &str, desc: &str, keywords: &str) -> Option<SettingMatch> {
    SettingsQuery::new(query).match_row(title, desc, keywords)
}

/// One-shot form of [`SettingsQuery::highlight`].
#[allow(dead_code)]
pub fn highlight_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    SettingsQuery::new(query).highlight(text)
}

/// In-memory store that restores a tampered state file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreTarget {
    Config,
    /// `mcp_and_skills.toml` and `mcp-servers.json` are both written by one save.
    McpAndSkills,
    Templates,
    Automations,
}

/// Which stores to re-save for tampered guard labels (see `guard::guarded_files`). Deduplicated,
/// in first-seen order. Unknown labels (e.g. the paired-devices file, which mu does not guard
/// during runs) map to nothing.
pub fn restore_targets(labels: &[&str]) -> Vec<RestoreTarget> {
    let mut out = Vec::new();
    for l in labels {
        let t = match *l {
            "config.toml" => RestoreTarget::Config,
            "MCP server list" | "MCP servers and skills" => RestoreTarget::McpAndSkills,
            "templates" => RestoreTarget::Templates,
            "automations" => RestoreTarget::Automations,
            _ => continue,
        };
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Transcript notice after a run in which mu's settings files changed behind its back; one entry.
/// All lists hold guard labels except `kept`, which holds file names.
/// - `restored`: changed, and mu's in-memory copy was put back.
/// - `unverified`: could not be read at the final check (so not known to be changed); mu re-saved
///   its own copy anyway.
/// - `failed`: changed (or unverifiable) and the restore did not work.
/// - `kept`: names of the `.tampered-<ts>` copies of the changed files, so a hand edit is not lost.
///
/// Empty when `restored`, `unverified` and `failed` are all empty.
pub fn tamper_notice(
    restored: &[&str],
    failed: &[&str],
    unverified: &[&str],
    kept: &[String],
) -> String {
    fn s(n: usize) -> &'static str {
        if n == 1 { "" } else { "s" }
    }
    let mut parts: Vec<String> = Vec::new();
    if !restored.is_empty() {
        parts.push(format!(
            "mu's settings file{} {} {} changed outside mu during this run and {} been restored.",
            s(restored.len()),
            restored.join(", "),
            if restored.len() == 1 { "was" } else { "were" },
            if restored.len() == 1 { "has" } else { "have" },
        ));
    }
    if !unverified.is_empty() {
        parts.push(format!(
            "mu's settings file{} {} could not be verified after this run (not readable); mu re-saved its own copy.",
            s(unverified.len()),
            unverified.join(", "),
        ));
    }
    if !failed.is_empty() {
        parts.push(format!(
            "mu's settings file{} {} changed outside mu during this run and could not be restored. Check {} by hand.",
            s(failed.len()),
            failed.join(", "),
            if failed.len() == 1 { "it" } else { "them" },
        ));
    }
    if parts.is_empty() {
        return String::new();
    }
    if !kept.is_empty() {
        parts.push(format!(
            "The changed cop{} kept as {}. If you edited {} yourself, redo the edit after the run.",
            if kept.len() == 1 { "y was" } else { "ies were" },
            kept.join(", "),
            if kept.len() == 1 { "it" } else { "them" },
        ));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AgentNode, AgentRoleKind, EffortLevel, ModelSpec};

    fn act(phase: WorkerWait) -> WorkerActivity {
        WorkerActivity {
            phase,
            started_ms: 1_000_000,
            ..Default::default()
        }
    }

    #[test]
    fn format_elapsed_ms_buckets() {
        assert_eq!(format_elapsed_ms(0), "0s");
        assert_eq!(format_elapsed_ms(8_400), "8s");
        assert_eq!(format_elapsed_ms(59_999), "59s");
        assert_eq!(format_elapsed_ms(185_000), "3m 05s");
        assert_eq!(format_elapsed_ms(3_720_000), "1h 02m");
    }

    #[test]
    fn one_line_collapses_and_caps() {
        assert_eq!(one_line("a \n\t b\u{7}c", 20), "a b c");
        assert_eq!(one_line("abcdefghij", 5), "abcd…");
        assert_eq!(one_line("héllo wörld", 20), "héllo wörld");
        assert_eq!(one_line("x", 0), "");
    }

    #[test]
    fn command_tools_are_recognised() {
        for t in ["bash", "Bash", "fastsh_run", "fastsh_batch", "shell", "execute", "powershell"] {
            assert!(is_command_tool(t), "{t}");
        }
        for t in ["read", "write", "grep", "edit", ""] {
            assert!(!is_command_tool(t), "{t}");
        }
    }

    #[test]
    fn worker_status_text_per_phase() {
        let now = 1_100_000;
        let mut a = act(WorkerWait::Tool);
        a.tool = "bash".into();
        a.arg = "cargo test --locked".into();
        a.tool_started_ms = now - 92_000;
        a.phase_started_ms = now - 100_000;
        assert_eq!(worker_status_text(&a, now), "Running command: cargo test --locked · 1m 32s");
        a.tool = "read".into();
        a.arg = "src/model.rs".into();
        a.tool_started_ms = now - 2_000;
        assert_eq!(worker_status_text(&a, now), "Running read: src/model.rs · 2s");
        let mut m = act(WorkerWait::Model);
        m.phase_started_ms = now - 14_000;
        assert_eq!(worker_status_text(&m, now), "Waiting for model · 14s");
        assert_eq!(worker_status_text(&act(WorkerWait::Starting), now), "Starting…");
    }

    #[test]
    fn worker_status_text_survives_odd_clocks() {
        // Phase start in the future, or older than the worker itself: never panics or exceeds the run.
        let mut m = act(WorkerWait::Model);
        m.phase_started_ms = 2_000_000;
        assert_eq!(worker_status_text(&m, 1_100_000), "Waiting for model · 0s");
        m.phase_started_ms = 5;
        assert_eq!(worker_status_text(&m, 1_100_000), "Waiting for model · 1m 40s");
    }

    #[test]
    fn time_split_adds_the_open_phase() {
        let now = 1_100_000;
        let mut a = act(WorkerWait::Tool);
        a.model_ms = 5_000;
        a.tool_ms = 10_000;
        // The span began 40s ago; the displayed call (a later one of an overlap) only 30s ago.
        // Live time follows the span so it agrees with what `tool_ms` becomes when the span closes.
        a.phase_started_ms = now - 40_000;
        a.tool_started_ms = now - 30_000;
        assert_eq!(worker_time_split(&a, now), (5_000, 50_000));
        a.phase = WorkerWait::Model;
        a.phase_started_ms = now - 4_000;
        assert_eq!(worker_time_split(&a, now), (9_000, 10_000));
        // Approval waits are neither model nor tool time.
        a.phase = WorkerWait::Approval;
        assert_eq!(worker_time_split(&a, now), (5_000, 10_000));
    }

    #[test]
    fn time_split_text_omits_zero_buckets() {
        assert_eq!(time_split_text(242_000, 730_000, 0), "model 4m 02s · commands & tools 12m 10s");
        assert_eq!(
            time_split_text(10_000, 20_000, 180_000),
            "model 10s · commands & tools 20s · workers 3m 00s"
        );
        assert_eq!(time_split_text(10_000, 0, 180_000), "model 10s · workers 3m 00s");
        assert_eq!(time_split_text(0, 0, 0), "");
    }

    #[test]
    fn approval_status_text() {
        let now = 1_100_000;
        let mut a = act(WorkerWait::Approval);
        a.phase_started_ms = now - 7_000;
        assert_eq!(worker_status_text(&a, now), "Waiting for approval · 7s");
    }

    #[test]
    fn worker_meta_and_action_text() {
        let mut a = act(WorkerWait::Model);
        a.phase_started_ms = 1_090_000;
        a.steps = 3;
        a.model_ms = 20_000;
        a.tool_ms = 70_000;
        let live = worker_meta_text(&a, Some("1.2k tok".into()), true, 0, 1_100_000);
        assert_eq!(live, "1m 40s · 3 steps · 1.2k tok · model 30s · commands & tools 1m 10s");
        let done = worker_meta_text(&a, None, false, 95_000, 1_100_000);
        assert_eq!(done, "1m 35s · 3 steps · model 20s · commands & tools 1m 10s");
        let act1 = WorkerAction { tool: "bash".into(), arg: "cargo test".into(), ok: false, ms: 92_000 };
        assert_eq!(worker_action_text(&act1), "bash: cargo test · 1m 32s · failed");
    }

    #[test]
    fn tool_status_label_variants() {
        assert_eq!(tool_status_label(true, "bash", "cargo build"), "Running command: cargo build");
        assert_eq!(tool_status_label(true, "bash", ""), "Running command");
        assert_eq!(tool_status_label(false, "grep", "foo"), "Running grep: foo");
        assert_eq!(tool_status_label(false, "", ""), "Running tool");
    }

    #[test]
    fn restore_targets_map_dedupe_and_skip_unknown() {
        assert_eq!(
            restore_targets(&["MCP server list", "config.toml", "MCP servers and skills", "paired remote devices"]),
            vec![RestoreTarget::McpAndSkills, RestoreTarget::Config]
        );
        assert_eq!(
            restore_targets(&["templates", "automations"]),
            vec![RestoreTarget::Templates, RestoreTarget::Automations]
        );
        assert!(restore_targets(&[]).is_empty());
    }

    #[test]
    fn tamper_notice_wording() {
        assert_eq!(tamper_notice(&[], &[], &[], &[]), "");
        // `kept` alone (nothing restored or failed) says nothing.
        assert_eq!(tamper_notice(&[], &[], &[], &["a.tampered-1".into()]), "");
        assert_eq!(
            tamper_notice(&["config.toml"], &[], &[], &[]),
            "mu's settings file config.toml was changed outside mu during this run and has been restored."
        );
        assert_eq!(
            tamper_notice(&["templates", "automations"], &[], &[], &[]),
            "mu's settings files templates, automations were changed outside mu during this run and have been restored."
        );
        assert!(tamper_notice(&["x"], &["templates"], &[], &[]).contains("could not be restored"));
    }

    #[test]
    fn tamper_notice_names_the_kept_copy_and_unverifiable_files() {
        let one = tamper_notice(&["config.toml"], &[], &[], &["config.toml.tampered-1700000000".into()]);
        assert_eq!(
            one,
            "mu's settings file config.toml was changed outside mu during this run and has been restored. \
             The changed copy was kept as config.toml.tampered-1700000000. \
             If you edited it yourself, redo the edit after the run."
        );
        let many = tamper_notice(
            &["templates", "automations"],
            &[],
            &[],
            &["templates.toml.tampered-1".into(), "automations.toml.tampered-1".into()],
        );
        assert!(many.contains("The changed copies were kept as templates.toml.tampered-1, automations.toml.tampered-1."));
        assert!(many.ends_with("If you edited them yourself, redo the edit after the run."));

        // Unreadable at the final check: "could not be verified", not "was changed".
        let un = tamper_notice(&[], &[], &["config.toml"], &[]);
        assert!(un.contains("could not be verified"), "{un}");
        assert!(!un.contains("was changed"), "{un}");
        // Everything at once stays ONE entry, with every category present.
        let all = tamper_notice(&["templates"], &["automations"], &["config.toml"], &["templates.toml.tampered-9".into()]);
        for needle in ["has been restored", "could not be verified", "could not be restored", "tampered-9"] {
            assert!(all.contains(needle), "{needle} missing from {all}");
        }
        assert!(!all.contains('\n'));
    }

    fn sess(id: &str, title: &str) -> Session {
        let mut s = Session::new_blank(String::new(), String::new(), AgentNode::default_chain(), 1);
        s.id = id.into();
        s.title = title.into();
        s
    }

    fn prompt(text: &str, badge: Option<&str>) -> FlightEntry {
        FlightEntry::Prompt {
            id: "p".into(),
            text: text.into(),
            timestamp: chrono::Local::now(),
            checkpoint: None,
            badge: badge.map(Into::into),
        }
    }

    fn turn(body: &str) -> FlightEntry {
        FlightEntry::AgentTurn {
            id: "t".into(),
            role: "Lead".into(),
            kind: AgentRoleKind::Lead,
            model: ModelSpec::opus_5_5(),
            effort: EffortLevel::High,
            ultracode: false,
            worker_badge: None,
            body: body.into(),
            duration_label: String::new(),
            tokens: Default::default(),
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
        }
    }

    fn note(text: &str) -> FlightEntry {
        FlightEntry::SystemNote {
            text: text.into(),
            is_error: false,
        }
    }

    // ---- find_ci ----

    #[test]
    fn find_ci_ascii_case_insensitive() {
        assert_eq!(find_ci("Hello World", "WORLD"), Some(6..11));
        assert_eq!(find_ci("Hello World", "hello"), Some(0..5));
        assert_eq!(find_ci("Hello World", "xyz"), None);
    }

    #[test]
    fn find_ci_unicode_case_insensitive() {
        let hay = "ünï ÜNÏ cödé";
        let r = find_ci(hay, "ÜNÏ").unwrap();
        assert_eq!(&hay[r], "ünï");
        let r = find_ci("xx ÜNÏ", "ünï").unwrap();
        assert_eq!(&"xx ÜNÏ"[r], "ÜNÏ");
    }

    #[test]
    fn find_ci_range_valid_after_multibyte_prefix() {
        let hay = "日本語😀 café Needle end";
        let r = find_ci(hay, "needle").unwrap();
        assert_eq!(&hay[r.clone()], "Needle");
        assert!(hay.is_char_boundary(r.start) && hay.is_char_boundary(r.end));
        let hay2 = "日本語 ÉCOLE";
        let r = find_ci(hay2, "école").unwrap();
        assert_eq!(&hay2[r], "ÉCOLE");
    }

    #[test]
    fn find_ci_start_end_and_exact() {
        assert_eq!(find_ci("abc", "abc"), Some(0..3));
        assert_eq!(find_ci("xxab", "AB"), Some(2..4));
        assert_eq!(find_ci("abxx", "AB"), Some(0..2));
        assert_eq!(find_ci("Ünï", "ünï"), Some(0.."Ünï".len()));
    }

    #[test]
    fn find_ci_needle_longer_or_empty() {
        assert_eq!(find_ci("ab", "abc"), None);
        assert_eq!(find_ci("", "a"), None);
        assert_eq!(find_ci("é", "éé"), None);
        assert_eq!(find_ci("abc", ""), None);
    }

    #[test]
    fn find_ci_dotted_capital_i_maps_to_original_offsets() {
        // `İ` (2 bytes) lowercases to `i` + U+0307 (3 bytes): lowercasing the haystack
        // would shift offsets. The returned range must still index the original.
        let hay = "İİ abc";
        let r = find_ci(hay, "abc").unwrap();
        assert_eq!(&hay[r], "abc");
        let r = find_ci(hay, "i\u{307}").unwrap();
        assert_eq!(&hay[r], "İ");
        // Needle ending mid-expansion must not match.
        assert_eq!(find_ci("İ", "i"), None);
        assert_eq!(find_ci("İ", "İ"), Some(0..2));
    }

    #[test]
    fn find_ci_emoji_and_combining_marks_never_panic() {
        let hay = "e\u{301} 😀😀 a\u{300}\u{301}b";
        assert_eq!(find_ci(hay, "😀"), Some(4..8));
        let r = find_ci(hay, "e\u{301}").unwrap();
        assert_eq!(&hay[r], "e\u{301}");
        // ASCII needle on a base char followed by a combining mark: bytes match, range is
        // still on char boundaries.
        let r = find_ci(hay, "E").unwrap();
        assert!(hay.is_char_boundary(r.start) && hay.is_char_boundary(r.end));
        let _ = find_ci(hay, "À");
        let _ = find_ci(hay, "ß");
        let _ = find_ci("STRASSE ß", "ß");
    }

    // ---- make_snippet ----

    #[test]
    fn snippet_cuts_and_marks_ends() {
        let text = "aaaaaaaaaa NEEDLE bbbbbbbbbb";
        let m = find_ci(text, "needle").unwrap();
        assert_eq!(make_snippet(text, m.clone(), 3), "…aa NEEDLE bb…");
        assert_eq!(make_snippet(text, m, 100), text);
    }

    #[test]
    fn snippet_collapses_whitespace() {
        let text = "one\n\n  two\t\tNEEDLE   three\r\nfour";
        let m = find_ci(text, "needle").unwrap();
        assert_eq!(make_snippet(text, m, 100), "one two NEEDLE three four");
    }

    #[test]
    fn snippet_never_panics_on_multibyte() {
        let text = "😀😀😀 İİİ needle 😀 e\u{301}e\u{301} İ";
        let m = find_ci(text, "needle").unwrap();
        for r in 0..12 {
            let s = make_snippet(text, m.clone(), r);
            assert!(s.contains("needle"));
        }
        // Radius 0 keeps just the match.
        assert_eq!(make_snippet(text, m, 0), "…needle…");
        // Mid-char / out-of-range ranges are clamped, not panics.
        let t = "a😀b";
        let _ = make_snippet(t, 2..3, 2);
        let _ = make_snippet(t, 0..99, 2);
        let _ = make_snippet(t, 99..120, 2);
        let _ = make_snippet("", 0..0, 5);
        #[allow(clippy::reversed_empty_ranges)]
        let _ = make_snippet(t, 3..1, 2);
    }

    #[test]
    fn snippet_no_markers_when_whole_text() {
        assert_eq!(make_snippet("abc", 0..3, 10), "abc");
        assert_eq!(make_snippet("abc", 1..2, 1), "abc");
    }

    // ---- search_sessions ----

    #[test]
    fn search_short_query_is_empty() {
        let s = vec![sess("a", "alpha")];
        assert!(search_sessions(&s, "a", 10).is_empty());
        assert!(search_sessions(&s, "  a  ", 10).is_empty());
        assert!(search_sessions(&s, "", 10).is_empty());
        assert!(search_sessions(&s, "al", 0).is_empty());
        assert_eq!(search_sessions(&s, "  al  ", 10).len(), 1);
    }

    #[test]
    fn search_title_project_and_branch() {
        let mut a = sess("a", "Refactor parser");
        let mut b = sess("b", "other");
        b.branch = "feature/Parser-fix".into();
        let mut c = sess("c", "third");
        c.working_dir = "C:\\work\\ParserLab".into();
        a.entries.push(prompt("nothing here", None));
        let hits = search_sessions(&[a, b, c], "parser", 10);
        let ids: Vec<_> = hits.iter().map(|h| h.session_id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(hits.iter().all(|h| h.title_match && h.entry_idx.is_none()));
    }

    #[test]
    fn search_body_prompt_and_turn_skipping_notes() {
        let mut a = sess("a", "alpha");
        a.entries.push(note("needle in a note"));
        a.entries.push(prompt("hello", None));
        a.entries.push(turn("the Needle is here"));
        let hits = search_sessions(&[a], "needle", 10);
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].title_match);
        assert_eq!(hits[0].entry_idx, Some(2));
        assert!(hits[0].snippet.as_deref().unwrap().contains("Needle"));
    }

    #[test]
    fn search_earliest_entry_chosen() {
        let mut a = sess("a", "alpha");
        a.entries.push(prompt("zero", None));
        a.entries.push(prompt("first needle", None));
        a.entries.push(turn("second needle"));
        let hits = search_sessions(&[a], "needle", 10);
        assert_eq!(hits[0].entry_idx, Some(1));
    }

    #[test]
    fn search_title_hit_outranks_earlier_body_hit() {
        let mut body_only = sess("body", "alpha");
        body_only.entries.push(prompt("deploy notes", None));
        let title = sess("title", "Deploy plan");
        let hits = search_sessions(&[body_only, title], "deploy", 10);
        assert_eq!(hits[0].session_id, "title");
        assert!(hits[0].title_match);
        assert_eq!(hits[1].session_id, "body");
        assert!(!hits[1].title_match);
    }

    #[test]
    fn search_title_and_body_is_single_hit_with_both() {
        let mut a = sess("a", "Deploy plan");
        a.entries.push(prompt("please deploy now", None));
        let hits = search_sessions(&[a], "deploy", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].title_match);
        assert_eq!(hits[0].entry_idx, Some(0));
        assert!(hits[0].snippet.is_some());
    }

    #[test]
    fn search_limit_honoured_and_input_order_within_group() {
        let sessions: Vec<Session> = (0..6)
            .map(|i| sess(&format!("s{i}"), &format!("match {i}")))
            .collect();
        let hits = search_sessions(&sessions, "match", 3);
        let ids: Vec<_> = hits.iter().map(|h| h.session_id.as_str()).collect();
        assert_eq!(ids, ["s0", "s1", "s2"]);

        // Limit spans both groups: title hits first, then body-only.
        let mut body = sess("b", "x1");
        body.entries.push(prompt("match me", None));
        let t1 = sess("t1", "match one");
        let t2 = sess("t2", "match two");
        let hits = search_sessions(&[body, t1, t2], "match", 2);
        let ids: Vec<_> = hits.iter().map(|h| h.session_id.as_str()).collect();
        assert_eq!(ids, ["t1", "t2"]);
    }

    #[test]
    fn search_unicode_does_not_panic() {
        let mut a = sess("a", "İstanbul 😀");
        a.entries.push(prompt("e\u{301}cole 😀😀 ÜNÏ", None));
        let hits = search_sessions(&[a.clone()], "ünï", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entry_idx, Some(0));
        assert!(!hits[0].title_match);
        let _ = search_sessions(&[a.clone()], "😀😀", 5);
        let _ = search_sessions(&[a], "i\u{307}s", 5);
    }

    // ---- rows_from_hits / reveal ----

    #[test]
    fn rows_from_hits_maps_and_drops_missing() {
        let hits = vec![
            SessionHit {
                session_id: "b".into(),
                entry_idx: Some(3),
                snippet: Some("sn".into()),
                title_match: false,
            },
            SessionHit {
                session_id: "gone".into(),
                entry_idx: None,
                snippet: None,
                title_match: true,
            },
            SessionHit {
                session_id: "a".into(),
                entry_idx: None,
                snippet: None,
                title_match: true,
            },
        ];
        let rows = rows_from_hits(&hits, &|id| match id {
            "a" => Some(0),
            "b" => Some(1),
            _ => None,
        });
        assert_eq!(
            rows,
            vec![
                RailRow {
                    idx: 1,
                    entry_idx: Some(3),
                    snippet: Some("sn".into())
                },
                RailRow {
                    idx: 0,
                    entry_idx: None,
                    snippet: None
                },
            ]
        );
    }

    #[test]
    fn reveal_window_start_clamps() {
        assert_eq!(reveal_window_start(50, 10, 100), 9);
        assert_eq!(reveal_window_start(5, 10, 100), 5);
        assert_eq!(reveal_window_start(50, 0, 100), 0);
        assert_eq!(reveal_window_start(50, 1, 100), 0);
        assert_eq!(reveal_window_start(50, 99, 10), 9);
        assert_eq!(reveal_window_start(3, 7, 0), 0);
        assert_eq!(reveal_window_start(0, 0, 0), 0);
    }

    // ---- rail_order ----

    fn meta(pinned: bool, archived: bool, keep: bool) -> RailMeta {
        RailMeta {
            pinned,
            archived,
            keep_visible: keep,
        }
    }

    #[test]
    fn rail_order_pinned_first_stable() {
        let items = [
            meta(false, false, false),
            meta(true, false, false),
            meta(false, false, false),
            meta(true, false, false),
        ];
        assert_eq!(rail_order(&items, false), vec![1, 3, 0, 2]);
        assert_eq!(rail_order(&[], false), Vec::<usize>::new());
    }

    #[test]
    fn rail_order_archived_visibility() {
        let items = [
            meta(false, true, false),  // hidden
            meta(false, true, true),   // kept visible (active / live)
            meta(true, true, false),   // pinned + archived, hidden
            meta(false, false, false), // normal
        ];
        assert_eq!(rail_order(&items, false), vec![1, 3]);
        assert_eq!(rail_order(&items, true), vec![2, 0, 1, 3]);
    }

    #[test]
    fn next_after_archive_picks_neighbour() {
        let order = [4, 2, 7];
        assert_eq!(next_after_archive(&order, 4), Some(2));
        assert_eq!(next_after_archive(&order, 2), Some(7));
        assert_eq!(next_after_archive(&order, 7), Some(2)); // last: previous
        assert_eq!(next_after_archive(&[5], 5), None);
        assert_eq!(next_after_archive(&[], 5), None);
        assert_eq!(next_after_archive(&[1, 2], 9), Some(1));
        assert_eq!(next_after_archive(&[9], 9), None);
    }

    // ---- sanitize_title / title_needs_auto ----

    #[test]
    fn sanitize_title_cases() {
        assert_eq!(sanitize_title("  hi   there\n\nyou \t", 50).as_deref(), Some("hi there you"));
        assert_eq!(sanitize_title("   \n\t ", 50), None);
        assert_eq!(sanitize_title("", 50), None);
        assert_eq!(sanitize_title("abc", 0), None);
        assert_eq!(sanitize_title("abcdef", 3).as_deref(), Some("abc"));
        // Truncation leaving a trailing space is trimmed.
        assert_eq!(sanitize_title("ab cd", 3).as_deref(), Some("ab"));
    }

    #[test]
    fn sanitize_title_truncates_on_char_boundary() {
        assert_eq!(sanitize_title("😀😀😀😀", 2).as_deref(), Some("😀😀"));
        assert_eq!(sanitize_title("İİİ", 2).as_deref(), Some("İİ"));
        let combining = "e\u{301}e\u{301}e\u{301}";
        let out = sanitize_title(combining, 3).unwrap();
        assert_eq!(out.chars().count(), 3);
        assert_eq!(out, "e\u{301}e");
    }

    #[test]
    fn title_needs_auto_cases() {
        assert!(title_needs_auto("Workspace Session", false));
        assert!(title_needs_auto("New Session", false));
        assert!(title_needs_auto("Session 12", false));
        assert!(!title_needs_auto("Session", false));
        assert!(!title_needs_auto("Naming…", false));
        assert!(!title_needs_auto("Fix the parser", false));
        assert!(!title_needs_auto("Workspace Session", true));
        assert!(!title_needs_auto("Session 3", true));
    }

    // ---- PromptHistory ----

    fn hist(items: &[&str]) -> PromptHistory {
        PromptHistory::new(items.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn history_new_dedupes_and_caps() {
        let h = hist(&["a", "b", "a", "", "c"]);
        assert_eq!(h.entries, vec!["a", "b", "c"]);
        let many: Vec<String> = (0..300).map(|i| format!("p{i}")).collect();
        assert_eq!(PromptHistory::new(many).entries.len(), 200);
    }

    #[test]
    fn history_prev_hijacks_only_empty_or_unmodified() {
        let mut h = hist(&["new", "old"]);
        assert!(!h.is_browsing());
        assert_eq!(h.prev("typed text"), None);
        assert!(!h.is_browsing());
        assert_eq!(h.prev("").as_deref(), Some("new"));
        assert!(h.is_browsing());
        assert_eq!(h.prev("new").as_deref(), Some("old"));
        // Oldest: stays put.
        assert_eq!(h.prev("old").as_deref(), Some("old"));
        assert!(h.is_browsing());
    }

    #[test]
    fn history_edit_while_browsing_resets() {
        let mut h = hist(&["new", "old"]);
        h.prev("");
        assert_eq!(h.prev("new edited"), None);
        assert!(!h.is_browsing());
        let mut h = hist(&["new", "old"]);
        h.prev("");
        assert_eq!(h.next("new edited"), None);
        assert!(!h.is_browsing());
    }

    #[test]
    fn history_next_walks_back_and_restores_draft() {
        let mut h = hist(&["c", "b", "a"]);
        assert_eq!(h.next("anything"), None); // not browsing
        assert_eq!(h.prev("").as_deref(), Some("c"));
        assert_eq!(h.prev("c").as_deref(), Some("b"));
        assert_eq!(h.next("b").as_deref(), Some("c"));
        assert_eq!(h.next("c").as_deref(), Some("")); // draft (empty)
        assert!(!h.is_browsing());
        assert_eq!(h.next(""), None);
    }

    #[test]
    fn history_empty_never_hijacks() {
        let mut h = hist(&[]);
        assert_eq!(h.prev(""), None);
        assert_eq!(h.next(""), None);
        assert!(!h.is_browsing());
    }

    #[test]
    fn history_is_showing_tracks_unedited_recall() {
        let mut h = hist(&["new", "old"]);
        assert!(!h.is_showing(""));
        assert!(!h.is_showing("new"));
        h.prev("");
        assert!(h.is_showing("new"));
        assert!(!h.is_showing("new edited"));
        h.next("new");
        assert!(!h.is_showing(""));
    }

    #[test]
    fn history_reset_clears_browsing() {
        let mut h = hist(&["a"]);
        h.prev("");
        assert!(h.is_browsing());
        h.reset();
        assert!(!h.is_browsing());
        assert_eq!(h.next("a"), None);
    }

    // ---- collect_prompt_history / strip_attachment_suffix ----

    #[test]
    fn collect_history_order_dedupe_and_skips() {
        let mut a = sess("a", "A");
        a.entries.push(prompt("shared", None));
        a.entries.push(note("note"));
        a.entries.push(prompt("a-old", None));
        a.entries.push(turn("reply"));
        a.entries.push(prompt("auto run", Some("Auto")));
        a.entries.push(prompt("   ", None));
        a.entries.push(prompt("a-new", Some("Plan")));
        let mut b = sess("b", "B");
        b.entries.push(prompt("b-old", None));
        b.entries.push(prompt("shared", None));
        b.entries.push(prompt("b-new", None));
        // Active is not first in the slice: it must still come first.
        let out = collect_prompt_history(&[b, a], "a", 50);
        assert_eq!(out, vec!["a-new", "a-old", "shared", "b-new", "b-old"]);
    }

    #[test]
    fn collect_history_cap_and_attachment_strip() {
        let mut a = sess("a", "A");
        for i in 0..10 {
            a.entries.push(prompt(&format!("p{i}"), None));
        }
        let out = collect_prompt_history(&[a.clone()], "a", 3);
        assert_eq!(out, vec!["p9", "p8", "p7"]);
        assert!(collect_prompt_history(&[a], "a", 0).is_empty());

        let mut b = sess("b", "B");
        b.entries.push(prompt("only attachments", None));
        b.entries.push(prompt("[Attached: x.png]", None));
        b.entries.push(prompt("look at this\n[Attached: x.png, y.rs]", None));
        let out = collect_prompt_history(&[b], "b", 10);
        assert_eq!(out, vec!["look at this", "only attachments"]);
    }

    #[test]
    fn strip_attachment_suffix_cases() {
        assert_eq!(strip_attachment_suffix("hi\n[Attached: a.png, b.rs]"), "hi");
        assert_eq!(strip_attachment_suffix("[Attached: a.png]"), "");
        assert_eq!(strip_attachment_suffix("line1\nline2\n[Attached: a]"), "line1\nline2");
        assert_eq!(strip_attachment_suffix("plain"), "plain");
        assert_eq!(strip_attachment_suffix("hi [Attached: a]"), "hi [Attached: a]");
        assert_eq!(strip_attachment_suffix("[Attached: a]\nmore text"), "[Attached: a]\nmore text");
        assert_eq!(strip_attachment_suffix("héllo 😀\n[Attached: 日本.png]"), "héllo 😀");
        assert_eq!(strip_attachment_suffix(""), "");
    }

    #[test]
    fn history_may_step_cases() {
        assert!(history_may_step(true, false));
        assert!(history_may_step(false, true));
        assert!(!history_may_step(false, false));
    }

    #[test]
    fn strip_attachment_suffix_paperclip_chips() {
        assert_eq!(strip_attachment_suffix("hi there\n📎 a.png  📎 b.rs"), "hi there");
        assert_eq!(strip_attachment_suffix("📎 a.png  📎 b.rs"), "");
        assert_eq!(strip_attachment_suffix("see 📎 a.png in the middle"), "see 📎 a.png in the middle");
        assert_eq!(strip_attachment_suffix("a\n📎 x\nmore"), "a\n📎 x\nmore");
    }

    // ---- palette selection ----

    #[test]
    fn step_selection_wraps() {
        assert_eq!(step_selection(0, 3, 1), 1);
        assert_eq!(step_selection(2, 3, 1), 0);
        assert_eq!(step_selection(0, 3, -1), 2);
        assert_eq!(step_selection(1, 3, -1), 0);
        assert_eq!(step_selection(0, 0, 1), 0);
        assert_eq!(step_selection(5, 0, -1), 0);
        assert_eq!(step_selection(0, 1, 1), 0);
        assert_eq!(step_selection(0, 5, -12), 3);
        assert_eq!(step_selection(9, 3, 1), 0); // stale cur clamped to last first
    }

    #[test]
    fn clamp_selection_cases() {
        assert_eq!(clamp_selection(5, 3), 2);
        assert_eq!(clamp_selection(1, 3), 1);
        assert_eq!(clamp_selection(4, 0), 0);
        assert_eq!(clamp_selection(0, 1), 0);
    }

    #[test]
    fn plan_release_held_only_launches_first_and_keeps_rest() {
        let (launch, keep) = plan_release(false, vec![], vec![], vec!["A", "B", "C"], |h| h);
        assert_eq!(launch, vec!["A"]);
        assert_eq!(keep, vec!["B", "C"]);
        let (launch, keep) = plan_release(false, vec![], vec![], vec!["A"], |h| h);
        assert_eq!(launch, vec!["A"]);
        assert!(keep.is_empty());
        let (launch, keep) = plan_release::<&str, &str>(false, vec![], vec![], vec![], |h| h);
        assert!(launch.is_empty() && keep.is_empty());
    }

    #[test]
    fn plan_release_launches_unconsumed_and_deferred_and_keeps_all_held() {
        let (launch, keep) = plan_release(false, vec!["u1", "u2"], vec!["d1"], vec!["A", "B"], |h| h);
        assert_eq!(launch, vec!["u1", "u2", "d1"]);
        assert_eq!(keep, vec!["A", "B"]);
        let (launch, keep) = plan_release(false, vec![], vec!["d1"], vec!["A"], |h| h);
        assert_eq!(launch, vec!["d1"]);
        assert_eq!(keep, vec!["A"]);
    }

    #[test]
    fn plan_release_cancelled_launches_deferred_only_and_keeps_all_held() {
        let (launch, keep) = plan_release(true, vec!["u1"], vec!["d1", "d2"], vec!["A", "B"], |h| h);
        // Unconsumed channel items are discarded as before, deferred still launches,
        // held is handed back untouched (in order) for the caller to keep.
        assert_eq!(launch, vec!["d1", "d2"]);
        assert_eq!(keep, vec!["A", "B"]);
        let (launch, keep) = plan_release(true, Vec::<&str>::new(), vec![], vec!["A"], |h| h);
        assert!(launch.is_empty());
        assert_eq!(keep, vec!["A"]);
    }

    #[test]
    fn plan_release_converts_the_released_held_item() {
        let (launch, keep) = plan_release(false, vec![1], vec![], vec!["x"], |_| 99);
        assert_eq!((launch, keep), (vec![1], vec!["x"]));
        let (launch, keep) = plan_release(false, vec![], vec![], vec!["x", "y"], |s: &str| s.len());
        assert_eq!((launch, keep), (vec![1], vec!["y"]));
    }

    #[test]
    fn queue_preview_bounds_work_on_very_long_input() {
        let long = "word ".repeat(1_000_000);
        let out = queue_preview(&long, 80);
        assert_eq!(out.chars().count(), 80);
        assert!(out.ends_with('…'));
        let blob = "x".repeat(5_000_000);
        let out = queue_preview(&blob, 10);
        assert_eq!(out, format!("{}…", "x".repeat(9)));
    }

    #[test]
    fn queue_preview_collapses_whitespace_and_truncates() {
        assert_eq!(queue_preview("hello", 10), "hello");
        assert_eq!(queue_preview("  a\n\nb \t c  ", 20), "a b c");
        assert_eq!(queue_preview("line one\nline two", 10), "line one…");
        assert_eq!(queue_preview("abcdefghij", 10), "abcdefghij");
        assert_eq!(queue_preview("abcdefghijk", 10), "abcdefghi…");
        assert_eq!(queue_preview("", 5), "");
        assert_eq!(queue_preview("abc", 0), "");
        assert_eq!(queue_preview("abc", 1), "…");
    }

    #[test]
    fn queue_preview_is_unicode_safe() {
        // Multibyte chars and emoji (incl. a ZWJ sequence's scalars) never panic on a boundary.
        let s = "héllo wörld 日本語のテキスト 🚀🚀🚀🚀";
        for n in 0..=s.chars().count() + 2 {
            let out = queue_preview(s, n);
            assert!(out.chars().count() <= n.max(0), "n={n} out={out:?}");
        }
        assert_eq!(queue_preview("日本語のテキスト", 4), "日本語…");
        assert_eq!(queue_preview("🚀🚀🚀🚀🚀", 3), "🚀🚀…");
        assert_eq!(queue_preview("👨‍👩‍👧 family", 50), "👨‍👩‍👧 family");
    }

    #[test]
    fn composer_blank_for_restore_cases() {
        assert!(composer_blank_for_restore("", 0, 0));
        assert!(composer_blank_for_restore("  \n", 0, 0));
        assert!(!composer_blank_for_restore("x", 0, 0));
        assert!(!composer_blank_for_restore("", 1, 0));
        assert!(!composer_blank_for_restore("", 0, 2));
    }

    #[test]
    fn review_insert_index_cases() {
        assert_eq!(review_insert_index(&[]), 0);
        let p = |b| prompt("x", b);
        assert_eq!(review_insert_index(&[p(None), turn("a")]), 2);
        assert_eq!(review_insert_index(&[p(None), turn("a"), p(Some("Queued")), p(Some("Queued"))]), 2);
        assert_eq!(review_insert_index(&[p(Some("Queued")), p(Some("Queued"))]), 0);
        // older queued prompt before a later normal prompt is ignored
        assert_eq!(review_insert_index(&[p(Some("Queued")), p(None), turn("a")]), 3);
        assert_eq!(review_insert_index(&[p(Some("Queued · Mobile")), p(None), turn("a"), p(Some("Queued"))]), 3);
        // steer prompts count as queued
        assert_eq!(review_insert_index(&[p(None), turn("a"), p(Some("Steer"))]), 2);
        assert_eq!(review_insert_index(&[p(None), turn("a"), p(Some("Steer · Mobile")), turn("b")]), 2);
        assert_eq!(review_insert_index(&[p(Some("Steer")), p(None), turn("a")]), 3);
        assert_eq!(review_insert_index(&[p(None), turn("a"), p(Some("Queued")), p(Some("Steer"))]), 2);
    }

    fn req(id: &str) -> crate::model::ApprovalRequest {
        crate::model::ApprovalRequest {
            id: id.into(),
            title: String::new(),
            command: String::new(),
            dangerous: false, origin: String::new(),
        }
    }

    fn ids(pending: &Option<crate::model::ApprovalRequest>, b: &std::collections::VecDeque<crate::model::ApprovalRequest>) -> (Option<String>, Vec<String>) {
        (pending.as_ref().map(|p| p.id.clone()), b.iter().map(|r| r.id.clone()).collect())
    }

    #[test]
    fn strip_run_approvals_cases() {
        use crate::backend::review::tag_review_request_id as tag;
        let (r1, r2) = (tag(1, "a"), tag(1, "b"));
        // mixed: only tagged kept, in order; pending run request replaced by first tagged
        let mut pending = Some(req("run1"));
        let mut backlog: std::collections::VecDeque<_> =
            vec![req("run2"), req(&r1), req("run3"), req(&r2)].into();
        strip_run_approvals(&mut pending, &mut backlog);
        assert_eq!(ids(&pending, &backlog), (Some(r1.clone()), vec![r2.clone()]));
        // nothing tagged
        let mut pending = Some(req("run1"));
        let mut backlog: std::collections::VecDeque<_> = vec![req("run2")].into();
        strip_run_approvals(&mut pending, &mut backlog);
        assert_eq!(ids(&pending, &backlog), (None, vec![]));
        // pending tagged stays
        let mut pending = Some(req(&r1));
        let mut backlog: std::collections::VecDeque<_> = vec![req("run2"), req(&r2)].into();
        strip_run_approvals(&mut pending, &mut backlog);
        assert_eq!(ids(&pending, &backlog), (Some(r1.clone()), vec![r2.clone()]));
        // worker-tagged cards survive alongside review-tagged cards
        let w1 = crate::backend::workers::tag_worker_request_id(5, "shell-1");
        let w2 = crate::backend::workers::tag_worker_request_id(5, "write-2");
        let mut pending = Some(req("run-lead"));
        let mut backlog: std::collections::VecDeque<_> =
            vec![req(&w1), req("run-2"), req(&r1), req(&w2)].into();
        strip_run_approvals(&mut pending, &mut backlog);
        assert_eq!(ids(&pending, &backlog), (Some(w1), vec![r1, w2]));
    }

    #[test]
    fn context_tokens_and_chip_label() {
        let mut nodes = AgentNode::default_chain();
        nodes[0].id = "a1".into();
        nodes[0].kind = AgentRoleKind::Worker; // the first stage counts whatever its kind
        assert!(is_first_stage_turn(&nodes, "a1") && is_first_stage_turn(&nodes, "a1-t2"));
        for other in ["a10", "a1-tx", "rv7~a1", "b2", ""] {
            assert!(!is_first_stage_turn(&nodes, other), "{other}");
        }
        assert_eq!(reviewing_chip_label(42), "Reviewing diff\u{2026} 42s");
        assert_eq!(reviewing_chip_label(60), "Reviewing diff\u{2026} 1m 00s");
        assert_eq!(reviewing_chip_label(65), "Reviewing diff\u{2026} 1m 05s");
    }

    // ---- settings search ----

    fn sm(q: &str, title: &str, desc: &str, kw: &str) -> Option<SettingMatch> {
        setting_match(q, title, desc, kw)
    }

    #[test]
    fn setting_match_empty_query_matches_everything() {
        let m = sm("", "Anything", "desc", "kw").unwrap();
        assert!(m.title_ranges.is_empty() && m.desc_ranges.is_empty() && m.via_keyword.is_none());
        assert!(sm("   ", "Anything", "", "").is_some());
    }

    #[test]
    fn setting_match_is_word_prefix_not_substring() {
        let kw = "typing snappy";
        assert!(sm("pi", "Animation feel", "Controls rail slides", kw).is_none());
        // ...a 2-char word needs an exact word outside the title; 3 chars match a prefix.
        assert!(sm("pi", "Animation feel", "Controls rail slides", "typing pink").is_none());
        assert!(sm("pi", "Animation feel", "Controls rail slides", "typing pi").is_some());
        assert!(sm("pin", "Animation feel", "Controls rail slides", "typing pink").is_some());
        assert!(sm("re", "Animation feel", "Controls rail slides", kw).is_none());
        assert!(sm("font", "Font size", "", "").is_some());
        assert!(sm("comp", "Text scale", "", "compact comfortable").is_some());
        assert!(sm("ont", "Font size", "", "").is_none());
        assert!(sm("SIZE", "Font size", "", "").is_some());
    }

    #[test]
    fn setting_match_all_words_must_match() {
        assert!(sm("font size", "Text scale", "Adjust font size", "").is_some());
        assert!(sm("size font", "Text scale", "Adjust font size", "").is_some());
        assert!(sm("font colour", "Text scale", "Adjust font size", "").is_none());
        // Words may be spread across title, description and keywords.
        assert!(sm("scale compact", "Text scale", "Adjust font size", "compact").is_some());
    }

    #[test]
    fn setting_match_phrase_inside_title() {
        // "ont siz" is not a word-prefix match for either word but is a title substring.
        let m = sm("ont siz", "Font size", "", "").unwrap();
        assert_eq!(m.title_ranges, vec![0..8]);
        assert!(sm("ont siz", "Font and size", "", "").is_none());
        // Separators collapse in the title.
        assert!(sm("auto prune", "Auto-prune finished worktrees", "", "").is_some());
    }

    #[test]
    fn setting_match_reports_keyword_only_matches() {
        let m = sm("snappy", "Animation feel", "Controls rail slides", "crisp snappy instant").unwrap();
        assert_eq!(m.via_keyword.as_deref(), Some("snappy"));
        assert!(m.title_ranges.is_empty() && m.desc_ranges.is_empty());
        // A word that matches something visible is not attributed to a keyword.
        let m = sm("anim", "Animation feel", "", "animated").unwrap();
        assert_eq!(m.via_keyword, None);
        // Mixed: visible word + hidden word -> reports the hidden one.
        let m = sm("animation instant", "Animation feel", "", "crisp instant").unwrap();
        assert_eq!(m.via_keyword.as_deref(), Some("instant"));
        assert_eq!(m.title_ranges, vec![0..9]);
    }

    #[test]
    fn setting_match_punctuation_and_hyphens() {
        let kw = "default sandbox worktree read-only main";
        let m = sm("read-only", "Default worker sandbox", "", kw).unwrap();
        assert_eq!(m.via_keyword.as_deref(), Some("read"));
        assert!(sm("only", "Default worker sandbox", "", kw).is_some());
        assert!(sm("read only", "Default worker sandbox", "", kw).is_some());
        assert!(sm("agents.md", "Skip AGENTS.md discovery", "", "").is_some());
        assert!(sm("--no-context", "x", "Passes --no-context-files", "").is_some());
        // Pure punctuation queries have no words, so everything matches.
        assert!(sm("-- ", "x", "", "").is_some());
    }

    #[test]
    fn setting_match_description_and_ranges() {
        let m = sm("workers", "Max workers", "Hard cap on workers", "").unwrap();
        assert_eq!(m.title_ranges, vec![4..11]);
        assert_eq!(m.desc_ranges, vec![12..19]);
    }

    #[test]
    fn highlight_ranges_basics() {
        assert_eq!(highlight_ranges("Font size and fonts", "font"), vec![0..4, 14..18]);
        assert_eq!(highlight_ranges("Font size", ""), Vec::<Range<usize>>::new());
        assert_eq!(highlight_ranges("", "font"), Vec::<Range<usize>>::new());
        // Adjacent words that both match merge with the phrase hit into one range.
        assert_eq!(highlight_ranges("Font size", "FONT SIZ"), vec![0..8]);
        assert_eq!(highlight_ranges("Font and size", "font siz"), vec![0..4, 9..12]);
        // Overlapping word hits merge.
        assert_eq!(highlight_ranges("compact comp", "comp compa"), vec![0..5, 8..12]);
        assert_eq!(highlight_ranges("Pi typing", "pi"), vec![0..2]);
    }

    #[test]
    fn highlight_ranges_sorted_nonoverlapping_on_char_boundaries() {
        let text = "Écran İstanbul straße ÉCRAN naïve";
        for q in ["é", "écr", "i", "st", "stra", "na", "écran ecr", "ï", "ß"] {
            let r = highlight_ranges(text, q);
            let mut prev_end = 0;
            for x in &r {
                assert!(x.start >= prev_end && x.start < x.end, "{q}: {r:?}");
                assert!(text.is_char_boundary(x.start) && text.is_char_boundary(x.end), "{q}: {r:?}");
                prev_end = x.end;
            }
        }
    }

    #[test]
    fn highlight_ranges_unicode_and_length_changing_lowercase() {
        // Non-ASCII, case-insensitive.
        let text = "Écran noir";
        assert_eq!(highlight_ranges(text, "éc"), vec![0..3]);
        assert_eq!(highlight_ranges(text, "ÉCRAN"), vec![0..6]);
        // U+0130 (2 bytes) lowercases to "i" + U+0307 (3 bytes): the range still covers whole chars.
        let text = "İstanbul";
        assert_eq!(highlight_ranges(text, "i"), vec![0..2]);
        assert!(text.is_char_boundary(2));
        // Sharp s: "ß" lowercases to itself, prefix of "straße" must not split it.
        assert_eq!(highlight_ranges("straße", "stra"), vec![0..4]);
        assert_eq!(highlight_ranges("straße", "straß"), vec![0..6]);
        // Match inside a CJK string.
        assert_eq!(highlight_ranges("設定 theme", "theme"), vec![7..12]);
    }

    #[test]
    fn highlight_ranges_phrase_covers_whole_words() {
        // "ont siz" is a phrase hit in "Font size": highlighted from the start of the first word.
        assert_eq!(highlight_ranges("Font size", "ont siz"), vec![0..8]);
    }

    #[test]
    fn setting_match_length_tiers() {
        // 2 chars: title prefix, or exact whole word in description / keywords.
        assert!(sm("pi", "Pi typing", "", "").is_some());
        assert!(sm("pi", "Engine", "", "token pi cli").is_some());
        assert!(sm("pi", "Engine", "Use pi here", "").is_some());
        assert!(sm("pi", "Engine", "", "token pink cli").is_none());
        assert!(sm("pi", "Engine", "Pick one", "").is_none());
        // 3 chars: prefix anywhere.
        assert!(sm("pin", "Engine", "", "token pink cli").is_some());
        assert!(sm("pic", "Engine", "Pick one", "").is_some());
        assert!(sm("pit", "Engine", "Pick one", "").is_none());
        // 1 char: title word prefixes only.
        assert!(sm("c", "Corner radius", "", "").is_some());
        assert!(sm("r", "Corner radius", "", "").is_some());
        assert!(sm("c", "Engine", "color", "crimson c").is_none());
        // Characters, not bytes: "é" is one char (title only), "éc" is two.
        assert!(sm("é", "Engine", "été", "été").is_none());
        assert!(sm("éc", "Engine", "", "éc").is_some());
        assert!(sm("éc", "Engine", "", "écran").is_none());
    }

    #[test]
    fn highlight_desc_follows_tiers() {
        let q = |s: &str| SettingsQuery::new(s);
        assert!(q("c").highlight_desc("color cap").is_empty());
        assert!(q("pi").highlight_desc("Pick pink").is_empty());
        assert_eq!(q("pi").highlight_desc("use Pi here"), vec![4..6]);
        assert_eq!(q("pin").highlight_desc("Pick pink"), vec![5..8]);
        // Titles keep prefix highlighting for every length.
        assert_eq!(q("c").highlight("Corner cap"), vec![0..1, 7..8]);
    }

    #[test]
    fn matches_all_is_and_across_words() {
        let q = SettingsQuery::new("toggle term");
        assert!(q.matches_all(&["Toggle Terminal", "Ctrl J"]));
        assert!(!q.matches_all(&["Toggle Sessions rail", "Ctrl B"]));
        assert!(SettingsQuery::new("ctrl j").matches_all(&["Toggle Terminal", "Ctrl J"]));
        assert!(!SettingsQuery::new("ctrl x").matches_all(&["Toggle Terminal", "Ctrl J"]));
    }

    #[test]
    fn phrase_failing_window_does_not_abort_scan() {
        // First window "ab cd" fails the middle-word test, a later window matches.
        let r = highlight_ranges("xab zz cd ab cd", "b cd");
        assert!(r.contains(&(10..15)) || r.iter().any(|x| x.end == 15), "{r:?}");
        assert!(sm("b cd", "xab zz cd ab cd", "", "").is_some());
        let spans = alnum_spans("one ab two ab three");
        let q = vec!["b".to_string(), "t".to_string()];
        assert_eq!(phrase_in("one ab two ab three", &spans, &q), Some(4..8));
    }

    #[test]
    fn truncate_chars_cuts_on_char_boundary() {
        assert_eq!(truncate_chars("short", 40), "short");
        assert_eq!(truncate_chars("ééééé", 3), "ééé\u{2026}");
        assert_eq!(truncate_chars(&"x".repeat(100), 40).chars().count(), 41);
    }

    #[test]
    fn setting_match_unicode_title() {
        let m = sm("écr", "Écran", "", "").unwrap();
        assert_eq!(m.title_ranges, vec![0..4]);
        assert!(sm("ecr", "Écran", "", "").is_none());
    }
}
