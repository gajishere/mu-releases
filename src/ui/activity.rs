use std::collections::HashMap;
use std::time::Instant;

use crate::model::Provider;

/// Logical-pixel endpoint snap tolerance so clicking the first or last few interior pixels
/// of a timeline track reliably reaches `0` or `total_ms`.
pub const TRACK_ENDPOINT_TOLERANCE_PX: f32 = 4.0;
/// Maximum fraction of a narrow track width consumed by each endpoint snap zone.
const TRACK_ENDPOINT_MAX_FRACTION: f32 = 0.05;

pub const MAX_TRACKS: usize = 32;
pub const MAX_SEGS_PER_TRACK: usize = 256;
pub const MAX_TOOLS: usize = 500;
const MAX_TOOL_VERB_CHARS: usize = 40;
const MAX_TOOL_TARGET_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineTrackBounds {
    pub left_px: f32,
    pub width_px: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackRole {
    Lead,
    Worker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalStatus {
    Pending,
    Active,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackSegment {
    pub start_ms: u32,
    pub end_ms: u32,
    pub label: &'static str,
}

#[allow(dead_code)] // Used by the upcoming activity timeline view and the playground.
impl TrackSegment {
    pub fn status_at(self, elapsed_ms: u32) -> IntervalStatus {
        if elapsed_ms < self.start_ms {
            IntervalStatus::Pending
        } else if elapsed_ms < self.end_ms {
            IntervalStatus::Active
        } else {
            IntervalStatus::Completed
        }
    }

    /// Fraction of the total timeline occupied by the filled portion of this segment at `elapsed_ms`.
    pub fn filled_end_ms(self, elapsed_ms: u32) -> u32 {
        if elapsed_ms <= self.start_ms {
            self.start_ms
        } else {
            elapsed_ms.min(self.end_ms)
        }
    }
}

#[allow(dead_code)] // Used by the upcoming activity timeline view and the playground.
pub fn format_seconds(ms: u32) -> String {
    let tenths = ms / 100;
    let secs = tenths / 10;
    let frac = tenths % 10;
    format!("{secs}.{frac}s")
}

/// Formats durations under 60 s as `s.ts` and durations 60 s and over as `m:ss`.
pub fn format_duration(ms: u32) -> String {
    if ms < 60_000 {
        format_seconds(ms)
    } else {
        let total_secs = ms / 1_000;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{mins}:{secs:02}")
    }
}

/// Maps a horizontal pointer coordinate `x_px` against a laid-out timeline track
/// `[left_px, left_px + width_px]` to a clamped `0..=total_ms` timestamp.
pub fn ms_from_track_x(x_px: f32, bounds: TimelineTrackBounds, total_ms: u32) -> u32 {
    if !x_px.is_finite() || !bounds.left_px.is_finite() || !bounds.width_px.is_finite() {
        return 0;
    }
    if bounds.width_px <= 0.0 {
        if x_px <= bounds.left_px {
            0
        } else {
            total_ms
        }
    } else {
        let rel_x = x_px - bounds.left_px;
        let edge_px = TRACK_ENDPOINT_TOLERANCE_PX.min(bounds.width_px * TRACK_ENDPOINT_MAX_FRACTION);
        if rel_x <= edge_px {
            0
        } else if rel_x >= bounds.width_px - edge_px {
            total_ms
        } else {
            let t = (rel_x / bounds.width_px).clamp(0.0, 1.0);
            (t * total_ms as f32).round().clamp(0.0, total_ms as f32) as u32
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegKind {
    Queued,
    Thinking,
    Working,
    Tool,
    Approval,
}

impl SegKind {
    pub fn label(self) -> &'static str {
        match self {
            SegKind::Queued => "Queued",
            SegKind::Thinking => "Thinking",
            SegKind::Working => "Working",
            SegKind::Tool => "Tool",
            SegKind::Approval => "Approval",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackOutcome {
    Running,
    Done,
    Failed,
    Stopped,
    /// Failed for a reason that passes; mu tries again by itself.
    Retrying,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerPhase {
    Queued,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seg {
    pub start: Instant,
    pub end: Option<Instant>,
    pub kind: SegKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub role: TrackRole,
    pub name: String,
    pub model_name: String,
    pub provider: Provider,
    pub segs: Vec<Seg>,
    pub outcome: TrackOutcome,
    /// Exact running time split; independent of the `MAX_SEGS_PER_TRACK` cap on `segs`.
    pub split: Split,
}

/// What a stretch of a track's time is spent on (approval and queued time belong to none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Model,
    Tool,
    Workers,
}

/// Running accumulators of a track's time per [`Bucket`], plus the bucket currently open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Split {
    model_ms: u64,
    tool_ms: u64,
    workers_ms: u64,
    open: Option<(Bucket, Instant)>,
}

impl Split {
    fn opening(bucket: Bucket, at: Instant) -> Self {
        Self {
            open: Some((bucket, at)),
            ..Self::default()
        }
    }

    fn add(&mut self, bucket: Bucket, ms: u64) {
        match bucket {
            Bucket::Model => self.model_ms += ms,
            Bucket::Tool => self.tool_ms += ms,
            Bucket::Workers => self.workers_ms += ms,
        }
    }

    /// Moves to `bucket` (None = a bucketless stretch such as approval); a no-op when unchanged.
    fn switch(&mut self, bucket: Option<Bucket>, at: Instant) {
        if self.open.map(|o| o.0) == bucket {
            return;
        }
        if let Some((b, since)) = self.open.take() {
            self.add(b, at.saturating_duration_since(since).as_millis() as u64);
        }
        self.open = bucket.map(|b| (b, at));
    }

    /// (model, tool, workers) ms with the open bucket running up to `stop`.
    pub fn totals(&self, stop: Instant) -> (u64, u64, u64) {
        let mut s = *self;
        s.switch(None, stop);
        (s.model_ms, s.tool_ms, s.workers_ms)
    }
}

/// Informational rows are not tool runs: `Retry 1/3`, `bash (blocked)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Normal,
    /// The lead's `spawn_workers` call: the lead waits for its workers.
    Workers,
    Info,
}

pub fn tool_kind(verb: &str) -> ToolKind {
    if verb == "Workers" {
        ToolKind::Workers
    } else if verb.starts_with("Retry ") || verb.ends_with("(blocked)") {
        ToolKind::Info
    } else {
        ToolKind::Normal
    }
}

/// What the lead is waiting on right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeadWait<'a> {
    Tool(&'a ToolRec),
    Workers(Instant),
    Model(Instant),
}

impl LeadWait<'_> {
    /// When this wait began.
    pub fn since(&self) -> Instant {
        match self {
            Self::Tool(t) => t.start,
            Self::Workers(since) | Self::Model(since) => *since,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolGlyph {
    Read,
    Edit,
    Shell,
    Search,
    Browser,
    Other,
}

impl ToolGlyph {
    pub fn icon_path(self) -> &'static str {
        match self {
            ToolGlyph::Read => "icons/files.svg",
            ToolGlyph::Edit => "icons/compose.svg",
            ToolGlyph::Shell => "icons/terminal.svg",
            ToolGlyph::Search => "icons/search.svg",
            ToolGlyph::Browser => "icons/browser.svg",
            ToolGlyph::Other => "icons/tools.svg",
        }
    }
}

pub fn classify_tool(verb: &str) -> ToolGlyph {
    if contains_any_ascii_ci(verb, &["browser", "fetch", "http", "navigate", "url", "web"]) {
        ToolGlyph::Browser
    } else if contains_any_ascii_ci(
        verb,
        &[
            "edit", "write", "patch", "replace", "create", "delete", "apply",
        ],
    ) {
        ToolGlyph::Edit
    } else if contains_any_ascii_ci(
        verb,
        &[
            "shell", "bash", "exec", "run", "test", "cargo", "cmd", "command", "terminal",
        ],
    ) {
        ToolGlyph::Shell
    } else if contains_any_ascii_ci(verb, &["search", "grep", "glob", "find", "rg"]) {
        ToolGlyph::Search
    } else if contains_any_ascii_ci(verb, &["read", "view", "cat", "list", "ls", "open", "inspect"])
    {
        ToolGlyph::Read
    } else {
        ToolGlyph::Other
    }
}

fn contains_any_ascii_ci(haystack: &str, needles: &[&str]) -> bool {
    let hb = haystack.as_bytes();
    needles.iter().any(|needle| {
        let nb = needle.as_bytes();
        if nb.is_empty() || nb.len() > hb.len() {
            return false;
        }
        hb.windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb))
    })
}

fn truncated_slice(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => &s[..byte_idx],
        None => s,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRec {
    pub glyph: ToolGlyph,
    pub verb: String,
    pub target: String,
    pub start: Instant,
    pub end: Option<Instant>,
    pub track: usize,
    pub kind: ToolKind,
    /// `end` was set implicitly by the next tool starting; the real `ToolEnded` has not arrived.
    pending_end: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    Completed,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct ActivityLog {
    pub started_at: Instant,
    pub last_event_at: Instant,
    pub finished: Option<(Instant, RunEnd)>,
    /// The lead's run is over but background workers still are not: how the log ends once they are.
    lead_over: Option<RunEnd>,
    /// When the current lead run began: later than `started_at` for one that starts beside live workers.
    pub run_started_at: Instant,
    /// Bitmask of the tracks whose workers outlive the lead's run.
    background: u32,
    pub tracks: Vec<Track>,
    node_track: HashMap<String, usize>,
    pub tools: Vec<ToolRec>,
    tool_idx: HashMap<String, usize>,
    pub dropped_tools: u32,
    last_active_track: Option<usize>,
    pub seek_ms: Option<u32>,
    /// Since when the lead's tools have all ended and nothing else has happened (model wait).
    lead_wait_since: Option<Instant>,
    /// A `ToolEnded` was seen, so implicitly closed tools still count as running until their end.
    saw_tool_end: bool,
    /// Bitmask of tracks (`track_idx < MAX_TRACKS == 32`) that currently have an open or
    /// `pending_end` tool record in `self.tools`, avoiding full scans of `self.tools` on
    /// high-frequency thinking/text deltas.
    track_has_open_tools: u32,
}

impl ActivityLog {
    pub fn new(at: Instant) -> Self {
        Self {
            started_at: at,
            last_event_at: at,
            finished: None,
            lead_over: None,
            run_started_at: at,
            background: 0,
            tracks: Vec::new(),
            node_track: HashMap::new(),
            tools: Vec::new(),
            tool_idx: HashMap::new(),
            dropped_tools: 0,
            last_active_track: None,
            seek_ms: None,
            lead_wait_since: None,
            saw_tool_end: false,
            track_has_open_tools: 0,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.finished.is_some()
    }

    pub fn stage_started(
        &mut self,
        stage_index: usize,
        node_id: &str,
        name: &str,
        model_name: &str,
        provider: Provider,
        at: Instant,
    ) {
        if self.finished.is_some() {
            return;
        }
        let at = self.bump_time(at);

        if stage_index == 0 && self.lead_over.take().is_some() {
            self.run_started_at = at;
        }
        let track_idx = if stage_index == 0 {
            if let Some(idx) = self.tracks.iter().position(|t| t.role == TrackRole::Lead) {
                if !self.node_track.contains_key(node_id) {
                    self.node_track.insert(node_id.to_string(), idx);
                }
                let track = &mut self.tracks[idx];
                if track.name != name {
                    track.name.clear();
                    track.name.push_str(name);
                }
                if track.model_name != model_name {
                    track.model_name.clear();
                    track.model_name.push_str(model_name);
                }
                track.provider = provider;
                track.outcome = TrackOutcome::Running;
                push_seg(track, SegKind::Thinking, at);
                idx
            } else {
                if self.tracks.len() >= MAX_TRACKS {
                    return;
                }
                let idx = self.tracks.len();
                self.tracks.push(Track {
                    role: TrackRole::Lead,
                    name: name.to_string(),
                    model_name: model_name.to_string(),
                    provider,
                    segs: vec![Seg {
                        start: at,
                        end: None,
                        kind: SegKind::Thinking,
                    }],
                    outcome: TrackOutcome::Running,
                    split: Split::opening(Bucket::Model, at),
                });
                self.node_track.insert(node_id.to_string(), idx);
                idx
            }
        } else if let Some(&idx) = self.node_track.get(node_id) {
            let track = &mut self.tracks[idx];
            track.outcome = TrackOutcome::Running;
            push_seg(track, SegKind::Thinking, at);
            idx
        } else {
            if self.tracks.len() >= MAX_TRACKS {
                return;
            }
            let idx = self.tracks.len();
            self.tracks.push(Track {
                role: TrackRole::Worker,
                name: name.to_string(),
                model_name: model_name.to_string(),
                provider,
                segs: vec![Seg {
                    start: at,
                    end: None,
                    kind: SegKind::Thinking,
                }],
                outcome: TrackOutcome::Running,
                split: Split::opening(Bucket::Model, at),
            });
            self.node_track.insert(node_id.to_string(), idx);
            idx
        };

        self.last_active_track = Some(track_idx);
        if self.tracks[track_idx].role == TrackRole::Lead {
            self.lead_wait_since = None;
        }
    }

    pub fn thinking(&mut self, node_id: &str, active: bool, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        let Some(&track_idx) = self.node_track.get(node_id) else {
            return;
        };
        let at = self.bump_time(at);
        self.last_active_track = Some(track_idx);

        if active {
            if self.tracks[track_idx].role == TrackRole::Lead {
                self.lead_wait_since = None;
            }
            let has_open_tools = track_idx < MAX_TRACKS
                && (self.track_has_open_tools & (1u32 << track_idx)) != 0;
            if !has_open_tools {
                let track = &self.tracks[track_idx];
                if let Some(last) = track.segs.last() {
                    if last.end.is_none()
                        && last.kind == SegKind::Thinking
                        && track.split.open.map(|o| o.0) == Some(Bucket::Model)
                    {
                        return;
                    }
                }
            }
            self.model_activity(track_idx, at);
            push_seg(&mut self.tracks[track_idx], SegKind::Thinking, at);
        } else {
            let track = &mut self.tracks[track_idx];
            if let Some(last) = track.segs.last_mut() {
                if last.end.is_none() && last.kind == SegKind::Thinking {
                    last.end = Some(at.max(last.start));
                    track.split.switch(None, at);
                }
            }
        }
    }

    pub fn text(&mut self, node_id: &str, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        let Some(&track_idx) = self.node_track.get(node_id) else {
            return;
        };
        let at = self.bump_time(at);
        self.last_active_track = Some(track_idx);

        let track = &self.tracks[track_idx];
        if let Some(last) = track.segs.last() {
            // (Past the segment cap the last segment can be stale: also require the model bucket.)
            if last.end.is_none()
                && last.kind == SegKind::Working
                && track.split.open.map(|o| o.0) == Some(Bucket::Model)
            {
                return;
            }
        }
        self.model_activity(track_idx, at);
        push_seg(&mut self.tracks[track_idx], SegKind::Working, at);
    }

    pub fn tool(
        &mut self,
        node_id: &str,
        tool_id: Option<&str>,
        verb: &str,
        target: &str,
        at: Instant,
    ) {
        if self.finished.is_some() {
            return;
        }
        let Some(&track_idx) = self.node_track.get(node_id) else {
            return;
        };
        let at = self.bump_time(at);
        self.last_active_track = Some(track_idx);

        let verb_s = truncated_slice(verb, MAX_TOOL_VERB_CHARS);
        let target_s = truncated_slice(target, MAX_TOOL_TARGET_CHARS);

        let kind = tool_kind(verb_s);

        if let Some(tid) = tool_id {
            if let Some(&idx) = self.tool_idx.get(tid) {
                let rec = &mut self.tools[idx];
                if rec.verb != verb_s {
                    rec.verb.clear();
                    rec.verb.push_str(verb_s);
                    rec.glyph = classify_tool(verb_s);
                    rec.kind = kind;
                }
                if rec.target != target_s {
                    rec.target.clear();
                    rec.target.push_str(target_s);
                }
                // A running row re-upserted as informational (e.g. "bash (blocked)") is over.
                if kind == ToolKind::Info && (rec.end.is_none() || rec.pending_end) {
                    rec.end = Some(at.max(rec.start));
                    rec.pending_end = false;
                    self.settle_after_tool(track_idx, at);
                }
                return;
            }
        }

        if kind == ToolKind::Info {
            // Not a tool run: no segment, no effect on other tools; closed on arrival.
            if self.tools.len() >= MAX_TOOLS {
                self.dropped_tools = self.dropped_tools.saturating_add(1);
                return;
            }
            let idx = self.tools.len();
            self.tools.push(ToolRec {
                glyph: classify_tool(verb_s),
                verb: verb_s.to_string(),
                target: target_s.to_string(),
                start: at,
                end: Some(at),
                track: track_idx,
                kind,
                pending_end: false,
            });
            if let Some(tid) = tool_id {
                self.tool_idx.insert(tid.to_string(), idx);
            }
            return;
        }

        if self.tracks[track_idx].role == TrackRole::Lead {
            self.lead_wait_since = None;
        }
        // The next tool implicitly ends the previous one (backends without `ToolEnded`); the real
        // end is still awaited so overlapping calls are not mistaken for a finished batch.
        self.close_open_tool_for_track(track_idx, at, true);
        let bucket = if kind == ToolKind::Workers {
            Bucket::Workers
        } else {
            Bucket::Tool
        };
        push_seg_in(&mut self.tracks[track_idx], SegKind::Tool, Some(bucket), at);

        if self.tools.len() >= MAX_TOOLS {
            self.dropped_tools = self.dropped_tools.saturating_add(1);
            return;
        }

        let idx = self.tools.len();
        self.tools.push(ToolRec {
            glyph: classify_tool(verb_s),
            verb: verb_s.to_string(),
            target: target_s.to_string(),
            start: at,
            end: None,
            track: track_idx,
            kind,
            pending_end: false,
        });
        if track_idx < MAX_TRACKS {
            self.track_has_open_tools |= 1u32 << track_idx;
        }
        if let Some(tid) = tool_id {
            self.tool_idx.insert(tid.to_string(), idx);
        }
    }

    pub fn approval_start(&mut self, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        // ApprovalNeeded carries no node/worker owner, so attributing to the most recently active
        // track is approximate when multiple tracks are running concurrently.
        let Some(track_idx) = self.last_active_track else {
            return;
        };
        if track_idx >= self.tracks.len() {
            return;
        }
        let at = self.bump_time(at);
        if self.tracks[track_idx].role == TrackRole::Lead {
            self.lead_wait_since = None;
        }
        self.close_open_tool_for_track(track_idx, at, false);
        push_seg(&mut self.tracks[track_idx], SegKind::Approval, at);
    }

    pub fn approval_end(&mut self, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        let at = self.bump_time(at);
        for track in &mut self.tracks {
            if let Some(last) = track.segs.last_mut() {
                if last.end.is_none() && last.kind == SegKind::Approval {
                    last.end = Some(at.max(last.start));
                }
            }
        }
    }

    pub fn worker_status(
        &mut self,
        worker_id: &str,
        name: &str,
        model_name: &str,
        provider: Provider,
        status: WorkerPhase,
        at: Instant,
    ) {
        if self.finished.is_some() {
            return;
        }
        let at = self.bump_time(at);

        if let Some(&track_idx) = self.node_track.get(worker_id) {
            match status {
                WorkerPhase::Queued => {
                    let track = &mut self.tracks[track_idx];
                    if track.outcome == TrackOutcome::Running && track.segs.is_empty() {
                        push_seg(track, SegKind::Queued, at);
                    }
                }
                WorkerPhase::Running => {
                    self.last_active_track = Some(track_idx);
                    let track = &mut self.tracks[track_idx];
                    track.outcome = TrackOutcome::Running;
                    let already_active = track
                        .segs
                        .last()
                        .is_some_and(|s| s.end.is_none() && s.kind != SegKind::Queued);
                    if !already_active {
                        push_seg(track, SegKind::Working, at);
                    }
                }
                WorkerPhase::Done => {
                    if self.tracks[track_idx].outcome == TrackOutcome::Running {
                        self.close_open_tool_for_track(track_idx, at, false);
                        close_open_seg(&mut self.tracks[track_idx], at);
                        self.tracks[track_idx].outcome = TrackOutcome::Done;
                    }
                }
                WorkerPhase::Failed => {
                    if self.tracks[track_idx].outcome != TrackOutcome::Failed {
                        self.close_open_tool_for_track(track_idx, at, false);
                        close_open_seg(&mut self.tracks[track_idx], at);
                        self.tracks[track_idx].outcome = TrackOutcome::Failed;
                    }
                }
            }
            return;
        }

        if self.tracks.len() >= MAX_TRACKS {
            return;
        }
        let (segs, outcome) = match status {
            WorkerPhase::Queued => (
                vec![Seg {
                    start: at,
                    end: None,
                    kind: SegKind::Queued,
                }],
                TrackOutcome::Running,
            ),
            WorkerPhase::Running => (
                vec![Seg {
                    start: at,
                    end: None,
                    kind: SegKind::Working,
                }],
                TrackOutcome::Running,
            ),
            WorkerPhase::Done => (Vec::new(), TrackOutcome::Done),
            WorkerPhase::Failed => (Vec::new(), TrackOutcome::Failed),
        };
        let idx = self.tracks.len();
        self.tracks.push(Track {
            role: TrackRole::Worker,
            name: name.to_string(),
            model_name: model_name.to_string(),
            provider,
            segs,
            outcome,
            split: match status {
                WorkerPhase::Running => Split::opening(Bucket::Model, at),
                _ => Split::default(),
            },
        });
        self.node_track.insert(worker_id.to_string(), idx);
        if matches!(status, WorkerPhase::Queued | WorkerPhase::Running) {
            self.last_active_track = Some(idx);
        }
    }

    pub fn stage_error(&mut self, node_id: &str, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        let Some(&track_idx) = self.node_track.get(node_id) else {
            return;
        };
        let at = self.bump_time(at);
        self.lead_wait_since = None;
        self.close_open_tool_for_track(track_idx, at, false);
        close_open_seg(&mut self.tracks[track_idx], at);
        self.tracks[track_idx].outcome = TrackOutcome::Failed;
    }

    /// Shows failed steps as waiting while mu tries again, or as stopped once the wait is over.
    pub fn retrying(&mut self, waiting: bool) {
        let (from, to) = if waiting { (TrackOutcome::Failed, TrackOutcome::Retrying) } else { (TrackOutcome::Retrying, TrackOutcome::Stopped) };
        for t in self.tracks.iter_mut().filter(|t| t.outcome == from) {
            t.outcome = to;
        }
    }

    pub fn stage_finished(&mut self, node_id: &str, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        let Some(&track_idx) = self.node_track.get(node_id) else {
            return;
        };
        let at = self.bump_time(at);
        self.lead_wait_since = None;
        self.close_open_tool_for_track(track_idx, at, false);
        close_open_seg(&mut self.tracks[track_idx], at);
        if self.tracks[track_idx].outcome == TrackOutcome::Running {
            self.tracks[track_idx].outcome = TrackOutcome::Done;
        }
    }

    pub fn finish(&mut self, end: RunEnd, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        let at = self.bump_time(at);
        let terminal_outcome = match end {
            RunEnd::Completed => TrackOutcome::Done,
            RunEnd::Stopped => TrackOutcome::Stopped,
        };
        let mut live = 0u32;
        for (idx, track) in self.tracks.iter_mut().enumerate() {
            if self.background & (1 << idx) != 0 && track.outcome == TrackOutcome::Running {
                live |= 1 << idx;
                continue;
            }
            close_open_seg(track, at);
            if track.outcome == TrackOutcome::Running {
                track.outcome = terminal_outcome;
            }
        }
        for tool in &mut self.tools {
            if tool.end.is_none() && live & (1 << tool.track) == 0 {
                tool.end = Some(at.max(tool.start));
            }
        }
        self.track_has_open_tools &= live;
        self.lead_wait_since = None;
        if live == 0 {
            self.finished = Some((at, end));
        } else {
            self.lead_over = Some(end);
        }
    }

    /// Marks a worker of a background wave, which runs on when the lead's run ends.
    pub fn in_background(&mut self, worker_id: &str) {
        if let Some(&idx) = self.node_track.get(worker_id) {
            self.background |= 1 << idx;
        }
    }

    /// A wave is over: nothing of it is live any more, and a log that only waited for it ends.
    pub fn wave_finished<'a>(&mut self, worker_ids: impl Iterator<Item = &'a str>, at: Instant) {
        for id in worker_ids {
            if let Some(&idx) = self.node_track.get(id) {
                self.background &= !(1 << idx);
            }
        }
        if let Some(end) = self.lead_over {
            self.finish(end, at);
        }
    }

    /// The lead has nothing running, whether or not its workers still do.
    pub fn is_lead_over(&self) -> bool {
        self.finished.is_some() || self.lead_over.is_some()
    }

    pub fn total_ms(&self) -> u32 {
        let end = self.finished.map(|(t, _)| t).unwrap_or(self.last_event_at);
        duration_ms(self.started_at, end)
    }

    /// The lead's tool call that is still running: started and neither ended (`ToolEnded`, Pi) nor
    /// followed by another lead event. Informational rows are never running tools.
    pub fn lead_open_tool(&self) -> Option<&ToolRec> {
        if self.finished.is_some() {
            return None;
        }
        let lead = self.tracks.iter().position(|t| t.role == TrackRole::Lead)?;
        self.tools.iter().rev().find(|t| {
            t.track == lead
                && t.kind != ToolKind::Info
                && (t.end.is_none() || (t.pending_end && self.saw_tool_end))
        })
    }

    /// What the lead is waiting on: a command/tool, its workers, or (after its tools ended) the model.
    pub fn lead_wait(&self) -> Option<LeadWait<'_>> {
        if let Some(t) = self.lead_open_tool() {
            return Some(if t.kind == ToolKind::Workers {
                LeadWait::Workers(t.start)
            } else {
                LeadWait::Tool(t)
            });
        }
        if self.finished.is_some() {
            return None;
        }
        self.lead_wait_since.map(LeadWait::Model)
    }

    /// (model_ms, tool_ms, workers_ms) of the lead track, exact for any run length. Open time
    /// runs to `now` (or the finish time of a finished run); approval time is in none of them.
    pub fn lead_time_split_ms(&self, now: Instant) -> Option<(u64, u64, u64)> {
        let track = self.tracks.iter().find(|t| t.role == TrackRole::Lead)?;
        let stop = self.finished.map(|(t, _)| t).unwrap_or(now);
        Some(track.split.totals(stop))
    }

    pub fn rel_ms_of(&self, t: Instant) -> u32 {
        self.rel_ms(t)
    }

    pub fn track_elapsed_ms_at(&self, track_idx: usize, ms: u32) -> u32 {
        let Some(track) = self.tracks.get(track_idx) else {
            return 0;
        };
        let total = self.total_ms();
        let mut sum: u32 = 0;
        // Waiting for a turn, or for another task, is not running time.
        for seg in track.segs.iter().filter(|s| s.kind != SegKind::Queued) {
            let start = self.rel_ms(seg.start);
            let end = seg.end.map(|e| self.rel_ms(e)).unwrap_or(total);
            if ms > start {
                sum = sum.saturating_add(ms.min(end).saturating_sub(start));
            }
        }
        sum
    }

    pub fn visible_tool_count_at(&self, ms: u32) -> usize {
        self.tools
            .iter()
            .filter(|t| self.rel_ms(t.start) <= ms)
            .count()
    }

    pub fn tool_duration_ms(&self, tool: &ToolRec) -> u32 {
        let end = tool
            .end
            .or_else(|| self.finished.map(|(t, _)| t))
            .unwrap_or(self.last_event_at);
        duration_ms(tool.start, end)
    }

    pub fn track_status_at(&self, track_idx: usize, ms: u32) -> IntervalStatus {
        let Some(track) = self.tracks.get(track_idx) else {
            return IntervalStatus::Pending;
        };
        if track.segs.is_empty() {
            return match track.outcome {
                TrackOutcome::Running => IntervalStatus::Pending,
                TrackOutcome::Done | TrackOutcome::Failed | TrackOutcome::Stopped | TrackOutcome::Retrying => {
                    IntervalStatus::Completed
                }
            };
        }
        let mut all_completed = true;
        for seg in &track.segs {
            let start = self.rel_ms(seg.start);
            match seg.end {
                None => {
                    if ms >= start {
                        return IntervalStatus::Active;
                    }
                    all_completed = false;
                }
                Some(end_t) => {
                    let end = self.rel_ms(end_t);
                    if ms < start {
                        all_completed = false;
                    } else if ms < end {
                        return IntervalStatus::Active;
                    }
                }
            }
        }
        if all_completed {
            IntervalStatus::Completed
        } else {
            IntervalStatus::Pending
        }
    }

    pub fn label_at(&self, track_idx: usize, ms: u32) -> &'static str {
        let Some(track) = self.tracks.get(track_idx) else {
            return "Queued";
        };
        let mut any_completed = false;
        let mut all_completed = !track.segs.is_empty();
        for seg in &track.segs {
            let start = self.rel_ms(seg.start);
            match seg.end {
                None => {
                    if ms >= start {
                        return seg.kind.label();
                    }
                    all_completed = false;
                }
                Some(end_t) => {
                    let end = self.rel_ms(end_t);
                    if ms < start {
                        all_completed = false;
                    } else if ms < end {
                        return seg.kind.label();
                    } else {
                        any_completed = true;
                    }
                }
            }
        }
        if all_completed
            || (track.segs.is_empty() && track.outcome != TrackOutcome::Running)
        {
            match track.outcome {
                TrackOutcome::Failed => "Failed",
                TrackOutcome::Stopped => "Stopped",
                TrackOutcome::Retrying => "Waiting",
                TrackOutcome::Done | TrackOutcome::Running => "Done",
            }
        } else if any_completed {
            "Waiting"
        } else {
            "Queued"
        }
    }

    pub fn visible_tools_at(&self, ms: u32, max: usize) -> Vec<&ToolRec> {
        if max == 0 {
            return Vec::new();
        }
        let mut visible: Vec<&ToolRec> = self
            .tools
            .iter()
            .filter(|t| self.rel_ms(t.start) <= ms)
            .collect();
        if visible.len() > max {
            let drop_n = visible.len() - max;
            visible.drain(0..drop_n);
        }
        visible
    }

    pub fn visible_segments(&self, track_idx: usize, min_ms: u32) -> Vec<TrackSegment> {
        let Some(track) = self.tracks.get(track_idx) else {
            return Vec::new();
        };
        let total = self.total_ms();
        let mut out: Vec<TrackSegment> = Vec::with_capacity(track.segs.len());
        for seg in &track.segs {
            let cur = TrackSegment {
                start_ms: self.rel_ms(seg.start),
                end_ms: seg.end.map(|e| self.rel_ms(e)).unwrap_or(total),
                label: seg.kind.label(),
            };
            if let Some(prev) = out.last_mut() {
                let contiguous = cur.start_ms <= prev.end_ms;
                let cur_dur = cur.end_ms.saturating_sub(cur.start_ms);
                let prev_dur = prev.end_ms.saturating_sub(prev.start_ms);
                if contiguous && cur.label == prev.label {
                    prev.end_ms = prev.end_ms.max(cur.end_ms);
                    continue;
                }
                if min_ms > 0 && contiguous {
                    if cur_dur < min_ms {
                        prev.end_ms = prev.end_ms.max(cur.end_ms);
                        continue;
                    }
                    if prev_dur < min_ms {
                        prev.end_ms = prev.end_ms.max(cur.end_ms);
                        prev.label = cur.label;
                        continue;
                    }
                }
            }
            out.push(cur);
        }
        out
    }

    fn bump_time(&mut self, at: Instant) -> Instant {
        let monotonic = at.max(self.last_event_at);
        self.last_event_at = monotonic;
        monotonic
    }

    fn rel_ms(&self, t: Instant) -> u32 {
        duration_ms(self.started_at, t)
    }

    /// Closes the track's open tool. `await_end`: the close is implicit (a newer tool started), so
    /// the tool may still be running and a real `tool_end` is awaited.
    fn close_open_tool_for_track(&mut self, track_idx: usize, at: Instant, await_end: bool) {
        for tool in self.tools.iter_mut().rev() {
            if tool.track == track_idx && tool.end.is_none() {
                tool.end = Some(at.max(tool.start));
                tool.pending_end = await_end;
                break;
            }
        }
    }

    /// The model produced text/thinking: every tool of the track is over.
    fn model_activity(&mut self, track_idx: usize, at: Instant) {
        if self.tracks[track_idx].role == TrackRole::Lead {
            self.lead_wait_since = None;
        }
        let bit = if track_idx < MAX_TRACKS {
            1u32 << track_idx
        } else {
            0
        };
        if bit != 0 && (self.track_has_open_tools & bit) == 0 {
            return;
        }
        self.close_open_tool_for_track(track_idx, at, false);
        for tool in &mut self.tools {
            if tool.track == track_idx {
                tool.pending_end = false;
            }
        }
        self.track_has_open_tools &= !bit;
    }

    /// A tool call finished (`ToolEnded`, sent by Pi only). Once no tool of the track is left
    /// running, the wait is on the model: the Tool segment ends and a model-wait one starts.
    pub fn tool_end(&mut self, node_id: &str, tool_id: &str, at: Instant) {
        if self.finished.is_some() {
            return;
        }
        let Some(&track_idx) = self.node_track.get(node_id) else {
            return;
        };
        let at = self.bump_time(at);
        self.saw_tool_end = true;
        if let Some(&idx) = self.tool_idx.get(tool_id) {
            let rec = &mut self.tools[idx];
            if rec.end.is_none() || rec.pending_end {
                rec.end = Some(at.max(rec.start));
            }
            rec.pending_end = false;
        }
        self.settle_after_tool(track_idx, at);
    }

    fn settle_after_tool(&mut self, track_idx: usize, at: Instant) {
        let running = self
            .tools
            .iter()
            .any(|t| t.track == track_idx && (t.end.is_none() || t.pending_end));
        if running {
            return;
        }
        if track_idx < MAX_TRACKS {
            self.track_has_open_tools &= !(1u32 << track_idx);
        }
        let track = &mut self.tracks[track_idx];
        if !matches!(track.split.open, Some((Bucket::Tool | Bucket::Workers, _))) {
            return;
        }
        push_seg(track, SegKind::Thinking, at);
        if track.role == TrackRole::Lead {
            self.lead_wait_since = Some(at);
        }
    }
}

fn duration_ms(start: Instant, end: Instant) -> u32 {
    end.saturating_duration_since(start)
        .as_millis()
        .min(u32::MAX as u128) as u32
}

fn close_last_seg(track: &mut Track, at: Instant) {
    if let Some(last) = track.segs.last_mut() {
        if last.end.is_none() {
            last.end = Some(at.max(last.start));
        }
    }
}

fn close_open_seg(track: &mut Track, at: Instant) {
    track.split.switch(None, at);
    close_last_seg(track, at);
}

fn push_seg(track: &mut Track, kind: SegKind, at: Instant) {
    let bucket = match kind {
        SegKind::Thinking | SegKind::Working => Some(Bucket::Model),
        SegKind::Tool => Some(Bucket::Tool),
        SegKind::Queued | SegKind::Approval => None,
    };
    push_seg_in(track, kind, bucket, at);
}

fn push_seg_in(track: &mut Track, kind: SegKind, bucket: Option<Bucket>, at: Instant) {
    // The accumulators are exact even when the segment list below is capped.
    track.split.switch(bucket, at);
    if let Some(last) = track.segs.last_mut() {
        if last.end.is_none() && last.kind == kind {
            return;
        }
    }
    // At the cap, stop recording new segments; reopening the last one would mislabel it.
    if track.segs.len() >= MAX_SEGS_PER_TRACK {
        return;
    }
    close_last_seg(track, at);
    track.segs.push(Seg {
        start: at,
        end: None,
        kind,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn t(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn lead_open_tool_and_time_split() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead", "Lead", "M", Provider::Anthropic, base);
        assert!(log.lead_open_tool().is_none());
        log.tool("lead", Some("t1"), "bash", "cargo test", t(base, 1_000));
        assert_eq!(log.lead_open_tool().map(|r| r.target.as_str()), Some("cargo test"));
        // Open tool runs to `now`.
        assert_eq!(log.lead_time_split_ms(t(base, 5_000)), Some((1_000, 4_000, 0)));
        log.thinking("lead", true, t(base, 6_000));
        assert!(log.lead_open_tool().is_none());
        log.finish(RunEnd::Completed, t(base, 8_000));
        assert_eq!(log.lead_time_split_ms(t(base, 99_000)), Some((3_000, 5_000, 0)));
    }

    fn lead_log(base: Instant) -> ActivityLog {
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead", "Lead", "M", Provider::Anthropic, base);
        log
    }

    #[test]
    fn tool_end_switches_lead_to_model_wait_and_books_model_time() {
        let base = Instant::now();
        let mut log = lead_log(base);
        log.tool("lead", Some("a"), "bash", "cargo test", t(base, 1_000));
        assert!(matches!(log.lead_wait(), Some(LeadWait::Tool(r)) if r.target == "cargo test"));
        log.tool_end("lead", "a", t(base, 11_000));
        assert!(log.lead_open_tool().is_none());
        assert!(matches!(log.lead_wait(), Some(LeadWait::Model(s)) if s == t(base, 11_000)));
        // 1s model, 10s command, then 4s of model wait.
        assert_eq!(log.lead_time_split_ms(t(base, 15_000)), Some((5_000, 10_000, 0)));
        log.text("lead", t(base, 16_000));
        assert!(log.lead_wait().is_none());
        // Without ToolEnded (other backends) the next event still closes the tool.
        log.tool("lead", Some("b"), "bash", "ls", t(base, 17_000));
        log.thinking("lead", true, t(base, 18_000));
        assert!(log.lead_wait().is_none());
    }

    #[test]
    fn overlapping_tools_keep_waiting_on_tool_until_all_end() {
        let base = Instant::now();
        let mut log = lead_log(base);
        log.tool("lead", Some("a"), "bash", "slow", t(base, 1_000));
        log.tool("lead", Some("b"), "read", "x", t(base, 1_100));
        log.tool_end("lead", "b", t(base, 1_200));
        // `a` was closed implicitly by `b`'s start but is still running.
        assert!(matches!(log.lead_wait(), Some(LeadWait::Tool(r)) if r.verb == "bash"));
        assert_eq!(log.lead_time_split_ms(t(base, 5_000)), Some((1_000, 4_000, 0)));
        log.tool_end("lead", "a", t(base, 6_000));
        assert!(matches!(log.lead_wait(), Some(LeadWait::Model(_))));
        assert_eq!(log.tools[0].end, Some(t(base, 6_000)));
    }

    #[test]
    fn blocked_and_retry_rows_are_not_running_tools() {
        let base = Instant::now();
        let mut log = lead_log(base);
        log.tool("lead", None, "Retry 1/3", "pi", t(base, 500));
        assert!(log.lead_open_tool().is_none());
        assert!(!log.tracks[0].segs.iter().any(|s| s.kind == SegKind::Tool));
        log.tool("lead", Some("c"), "bash", "rm x", t(base, 1_000));
        log.tool("lead", Some("c"), "bash (blocked)", "denied by policy", t(base, 1_050));
        assert!(log.lead_open_tool().is_none());
        log.tool_end("lead", "c", t(base, 1_060));
        assert!(matches!(log.lead_wait(), Some(LeadWait::Model(_))));
        assert_eq!(tool_kind("bash (blocked)"), ToolKind::Info);
        assert_eq!(tool_kind("Retry 2/3"), ToolKind::Info);
        assert_eq!(tool_kind("bash"), ToolKind::Normal);
    }

    #[test]
    fn spawn_workers_waits_in_its_own_bucket() {
        let base = Instant::now();
        let mut log = lead_log(base);
        log.tool("lead", Some("w"), "Workers", "0/2 finished", t(base, 1_000));
        assert!(matches!(log.lead_wait(), Some(LeadWait::Workers(s)) if s == t(base, 1_000)));
        log.tool_end("lead", "w", t(base, 7_000));
        assert_eq!(log.lead_time_split_ms(t(base, 8_000)), Some((2_000, 0, 6_000)));
    }

    #[test]
    fn time_split_is_exact_past_the_segment_cap() {
        let base = Instant::now();
        let mut log = lead_log(base);
        let mut now = 0u64;
        // 400 cycles (> 256 segments): 10ms of model then 30ms of tool each.
        for i in 0..400 {
            log.text("lead", t(base, now));
            now += 10;
            log.tool("lead", Some(&format!("t{i}")), "bash", "x", t(base, now));
            now += 30;
            log.tool_end("lead", &format!("t{i}"), t(base, now));
        }
        assert_eq!(log.tracks[0].segs.len(), MAX_SEGS_PER_TRACK);
        let (m, tl, w) = log.lead_time_split_ms(t(base, now)).unwrap();
        assert_eq!((m, tl, w), (4_000, 12_000, 0));
    }

    #[test]
    fn ms_from_track_x_handles_endpoints_interior_and_degenerate_bounds() {
        let bounds = TimelineTrackBounds {
            left_px: 100.0,
            width_px: 400.0,
        };
        assert_eq!(ms_from_track_x(50.0, bounds, 10_000), 0);
        assert_eq!(ms_from_track_x(100.0, bounds, 10_000), 0);
        assert_eq!(ms_from_track_x(102.0, bounds, 10_000), 0);
        assert_eq!(ms_from_track_x(200.0, bounds, 10_000), 2_500);
        assert_eq!(ms_from_track_x(300.0, bounds, 10_000), 5_000);
        assert_eq!(ms_from_track_x(498.0, bounds, 10_000), 10_000);
        assert_eq!(ms_from_track_x(500.0, bounds, 10_000), 10_000);
        assert_eq!(ms_from_track_x(900.0, bounds, 10_000), 10_000);

        let zero = TimelineTrackBounds {
            left_px: 50.0,
            width_px: 0.0,
        };
        assert_eq!(ms_from_track_x(49.0, zero, 10_000), 0);
        assert_eq!(ms_from_track_x(51.0, zero, 10_000), 10_000);
        assert_eq!(ms_from_track_x(f32::NAN, bounds, 10_000), 0);
        assert_eq!(ms_from_track_x(f32::INFINITY, bounds, 10_000), 0);
        assert_eq!(
            ms_from_track_x(
                200.0,
                TimelineTrackBounds {
                    left_px: f32::NAN,
                    width_px: 100.0
                },
                10_000
            ),
            0
        );
    }

    #[test]
    fn lead_turns_merge_into_single_track() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead-t1", "Orchestrator", "Opus 5.5", Provider::Anthropic, base);
        log.text("lead-t1", t(base, 500));
        log.stage_finished("lead-t1", t(base, 1_000));

        log.stage_started(0, "lead-t2", "Orchestrator", "Opus 5.5", Provider::Anthropic, t(base, 2_000));
        log.text("lead-t2", t(base, 2_500));
        log.stage_finished("lead-t2", t(base, 3_000));

        assert_eq!(log.tracks.len(), 1);
        assert_eq!(log.tracks[0].role, TrackRole::Lead);
        assert_eq!(log.tracks[0].segs.len(), 4);
        assert_eq!(log.tracks[0].outcome, TrackOutcome::Done);
    }

    #[test]
    fn thinking_working_tool_transitions_and_repeated_text_noop() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead-t1", "Lead", "Opus", Provider::Anthropic, base);
        log.thinking("lead-t1", true, t(base, 100));
        assert_eq!(log.tracks[0].segs.len(), 1);
        assert_eq!(log.tracks[0].segs[0].kind, SegKind::Thinking);

        log.text("lead-t1", t(base, 400));
        assert_eq!(log.tracks[0].segs.len(), 2);
        assert_eq!(log.tracks[0].segs[0].end, Some(t(base, 400)));
        assert_eq!(log.tracks[0].segs[1].kind, SegKind::Working);

        // Repeated text is a no-op
        log.text("lead-t1", t(base, 500));
        log.text("lead-t1", t(base, 600));
        assert_eq!(log.tracks[0].segs.len(), 2);
        assert_eq!(log.tracks[0].segs[1].start, t(base, 400));
        assert_eq!(log.tracks[0].segs[1].end, None);

        log.tool("lead-t1", Some("call-1"), "Read", "src/main.rs", t(base, 800));
        assert_eq!(log.tracks[0].segs.len(), 3);
        assert_eq!(log.tracks[0].segs[1].end, Some(t(base, 800)));
        assert_eq!(log.tracks[0].segs[2].kind, SegKind::Tool);
    }

    #[test]
    fn tool_same_id_upsert_updates_and_new_tool_closes_previous() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead-t1", "Lead", "Opus", Provider::Anthropic, base);

        log.tool("lead-t1", Some("t1"), "Read", "a.rs", t(base, 100));
        log.tool("lead-t1", Some("t1"), "Read", "a.rs (lines 1-50)", t(base, 250));
        assert_eq!(log.tools.len(), 1);
        assert_eq!(log.tools[0].target, "a.rs (lines 1-50)");
        assert_eq!(log.tools[0].end, None);

        log.tool("lead-t1", Some("t2"), "Edit", "a.rs", t(base, 400));
        assert_eq!(log.tools.len(), 2);
        assert_eq!(log.tools[0].end, Some(t(base, 400)));
        assert_eq!(log.tools[1].end, None);

        log.text("lead-t1", t(base, 600));
        assert_eq!(log.tools[1].end, Some(t(base, 600)));
    }

    #[test]
    fn approval_start_and_end_attribute_to_last_active_track() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead-t1", "Lead", "Opus", Provider::Anthropic, base);
        log.tool("lead-t1", Some("cmd-1"), "Shell", "cargo test", t(base, 200));

        log.approval_start(t(base, 300));
        assert_eq!(log.tools[0].end, Some(t(base, 300)));
        assert_eq!(log.tracks[0].segs.last().unwrap().kind, SegKind::Approval);
        assert_eq!(log.tracks[0].segs.last().unwrap().end, None);

        log.approval_end(t(base, 900));
        assert_eq!(log.tracks[0].segs.last().unwrap().end, Some(t(base, 900)));
    }

    #[test]
    fn worker_lifecycle_queued_running_done_and_failed() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.worker_status("w1", "Coder", "Sonnet", Provider::Anthropic, WorkerPhase::Queued, base);
        log.worker_status("w2", "Tester", "Neon", Provider::Google, WorkerPhase::Queued, t(base, 50));

        log.worker_status("w1", "Coder", "Sonnet", Provider::Anthropic, WorkerPhase::Running, t(base, 200));
        log.worker_status("w1", "Coder", "Sonnet", Provider::Anthropic, WorkerPhase::Running, t(base, 300));
        log.worker_status("w1", "Coder", "Sonnet", Provider::Anthropic, WorkerPhase::Done, t(base, 800));

        log.worker_status("w2", "Tester", "Neon", Provider::Google, WorkerPhase::Running, t(base, 250));
        log.worker_status("w2", "Tester", "Neon", Provider::Google, WorkerPhase::Failed, t(base, 900));

        assert_eq!(log.tracks.len(), 2);
        assert_eq!(log.tracks[0].segs.len(), 2);
        assert_eq!(log.tracks[0].segs[0].kind, SegKind::Queued);
        assert_eq!(log.tracks[0].segs[1].kind, SegKind::Working);
        assert_eq!(log.tracks[0].segs[1].end, Some(t(base, 800)));
        assert_eq!(log.tracks[0].outcome, TrackOutcome::Done);

        assert_eq!(log.tracks[1].outcome, TrackOutcome::Failed);
        assert_eq!(log.tracks[1].segs[1].end, Some(t(base, 900)));
    }

    #[test]
    fn finish_stopped_closes_all_open_segments_and_blocks_mutations() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead-t1", "Lead", "Opus", Provider::Anthropic, base);
        log.tool("lead-t1", Some("t1"), "Shell", "cargo build", t(base, 100));
        log.worker_status("w1", "Worker", "Sonnet", Provider::Anthropic, WorkerPhase::Running, t(base, 150));

        log.finish(RunEnd::Stopped, t(base, 500));
        assert_eq!(log.finished, Some((t(base, 500), RunEnd::Stopped)));
        assert_eq!(log.tracks[0].outcome, TrackOutcome::Stopped);
        assert_eq!(log.tracks[1].outcome, TrackOutcome::Stopped);
        assert!(log.tracks.iter().all(|tr| tr.segs.iter().all(|s| s.end.is_some())));
        assert_eq!(log.tools[0].end, Some(t(base, 500)));

        // Further mutations are no-ops
        log.text("lead-t1", t(base, 900));
        log.tool("lead-t1", Some("t2"), "Read", "x.rs", t(base, 950));
        log.worker_status("w2", "Extra", "Sonnet", Provider::Anthropic, WorkerPhase::Running, t(base, 960));
        assert_eq!(log.tracks.len(), 2);
        assert_eq!(log.tools.len(), 1);
        assert_eq!(log.total_ms(), 500);
    }

    #[test]
    fn enforces_track_segment_tool_and_string_caps() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);

        // 32 tracks cap
        for i in 0..40 {
            log.stage_started(
                i + 1,
                &format!("n-{i}"),
                "Worker",
                "Sonnet",
                Provider::Anthropic,
                t(base, i as u64),
            );
        }
        assert_eq!(log.tracks.len(), MAX_TRACKS);

        // 256 segments per track cap (past cap extends last segment)
        let mut seg_log = ActivityLog::new(base);
        seg_log.stage_started(0, "lead", "Lead", "Opus", Provider::Anthropic, base);
        for i in 1..=300u64 {
            if i % 2 == 0 {
                seg_log.thinking("lead", true, t(base, i * 10));
            } else {
                seg_log.text("lead", t(base, i * 10));
            }
        }
        assert_eq!(seg_log.tracks[0].segs.len(), MAX_SEGS_PER_TRACK);
        assert_eq!(seg_log.tracks[0].segs.last().unwrap().end, None);

        // 500 tools cap + verb/target truncation
        let mut tool_log = ActivityLog::new(base);
        tool_log.stage_started(0, "lead", "Lead", "Opus", Provider::Anthropic, base);
        let long_verb = "v".repeat(60);
        let long_target = "x".repeat(200);
        for i in 0..505u64 {
            tool_log.tool("lead", None, &long_verb, &long_target, t(base, i));
        }
        assert_eq!(tool_log.tools.len(), MAX_TOOLS);
        assert_eq!(tool_log.dropped_tools, 5);
        assert_eq!(tool_log.tools[0].verb.chars().count(), MAX_TOOL_VERB_CHARS);
        assert_eq!(tool_log.tools[0].target.chars().count(), MAX_TOOL_TARGET_CHARS);
    }

    #[test]
    fn track_status_at_and_label_at_reflect_timeline() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead-t1", "Lead", "Opus", Provider::Anthropic, base);
        log.text("lead-t1", t(base, 1_000));
        log.stage_finished("lead-t1", t(base, 2_000));
        log.stage_started(0, "lead-t2", "Lead", "Opus", Provider::Anthropic, t(base, 4_000));
        log.stage_finished("lead-t2", t(base, 5_000));
        log.finish(RunEnd::Completed, t(base, 5_000));

        assert_eq!(log.track_status_at(0, 500), IntervalStatus::Active);
        assert_eq!(log.label_at(0, 500), "Thinking");
        assert_eq!(log.track_status_at(0, 1_500), IntervalStatus::Active);
        assert_eq!(log.label_at(0, 1_500), "Working");
        assert_eq!(log.track_status_at(0, 3_000), IntervalStatus::Pending);
        assert_eq!(log.label_at(0, 3_000), "Waiting");
        assert_eq!(log.track_status_at(0, 4_500), IntervalStatus::Active);
        assert_eq!(log.label_at(0, 4_500), "Thinking");
        assert_eq!(log.track_status_at(0, 5_000), IntervalStatus::Completed);
        assert_eq!(log.label_at(0, 5_000), "Done");
    }

    #[test]
    fn visible_segments_merges_short_segments_and_preserves_gaps() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead-t1", "Lead", "Opus", Provider::Anthropic, base);
        log.text("lead-t1", t(base, 1_000));
        log.tool("lead-t1", None, "Read", "a.rs", t(base, 1_020)); // 20ms Working -> absorbed
        log.stage_finished("lead-t1", t(base, 2_000));

        // Gap 2000..4000, then short 30ms Thinking followed by 1000ms Working
        log.stage_started(0, "lead-t2", "Lead", "Opus", Provider::Anthropic, t(base, 4_000));
        log.text("lead-t2", t(base, 4_030));
        log.stage_finished("lead-t2", t(base, 5_030));

        let segs = log.visible_segments(0, 100);
        assert_eq!(
            segs,
            vec![
                TrackSegment {
                    start_ms: 0,
                    end_ms: 1_020,
                    label: "Thinking",
                },
                TrackSegment {
                    start_ms: 1_020,
                    end_ms: 2_000,
                    label: "Tool",
                },
                TrackSegment {
                    start_ms: 4_000,
                    end_ms: 5_030,
                    label: "Working",
                },
            ]
        );
    }

    #[test]
    fn visible_tools_at_filters_by_time_and_caps_to_latest() {
        let base = Instant::now();
        let mut log = ActivityLog::new(base);
        log.stage_started(0, "lead", "Lead", "Opus", Provider::Anthropic, base);
        log.tool("lead", None, "Read", "1.rs", t(base, 100));
        log.tool("lead", None, "Edit", "2.rs", t(base, 200));
        log.tool("lead", None, "Shell", "cargo test", t(base, 300));
        log.tool("lead", None, "Grep", "foo", t(base, 400));

        let at_250 = log.visible_tools_at(250, 10);
        assert_eq!(at_250.len(), 2);
        assert_eq!(at_250[0].target, "1.rs");
        assert_eq!(at_250[1].target, "2.rs");

        let capped = log.visible_tools_at(500, 2);
        assert_eq!(capped.len(), 2);
        assert_eq!(capped[0].target, "cargo test");
        assert_eq!(capped[1].target, "foo");
    }

    #[test]
    fn classify_tool_maps_known_verbs_and_falls_back_to_other() {
        assert_eq!(classify_tool("Read"), ToolGlyph::Read);
        assert_eq!(classify_tool("view_file"), ToolGlyph::Read);
        assert_eq!(classify_tool("Edited"), ToolGlyph::Edit);
        assert_eq!(classify_tool("write_file"), ToolGlyph::Edit);
        assert_eq!(classify_tool("Shell"), ToolGlyph::Shell);
        assert_eq!(classify_tool("execute"), ToolGlyph::Shell);
        assert_eq!(classify_tool("Grep"), ToolGlyph::Search);
        assert_eq!(classify_tool("find_by_name"), ToolGlyph::Search);
        assert_eq!(classify_tool("WebFetch"), ToolGlyph::Browser);
        assert_eq!(classify_tool("Workers"), ToolGlyph::Other);
        assert_eq!(classify_tool("Guard"), ToolGlyph::Other);
    }

    #[test]
    fn time_formatters_cover_sub_minute_and_minute_plus() {
        assert_eq!(format_seconds(0), "0.0s");
        assert_eq!(format_seconds(1_250), "1.2s");
        assert_eq!(format_seconds(65_400), "65.4s");

        assert_eq!(format_duration(0), "0.0s");
        assert_eq!(format_duration(59_900), "59.9s");
        assert_eq!(format_duration(60_000), "1:00");
        assert_eq!(format_duration(65_400), "1:05");
        assert_eq!(format_duration(754_000), "12:34");
    }

    #[test]
    fn repeated_thinking_deltas_close_open_tools_and_clear_lead_wait() {
        let base = Instant::now();
        let mut log = lead_log(base);
        log.tool("lead", Some("t1"), "bash", "cargo test", t(base, 1_000));
        assert!(log.lead_open_tool().is_some());
        log.tool_end("lead", "t1", t(base, 2_000));
        assert!(matches!(log.lead_wait(), Some(LeadWait::Model(_))));

        // First thinking delta after tool_end clears lead_wait; subsequent deltas hit O(1) fast path.
        log.thinking("lead", true, t(base, 2_100));
        assert!(log.lead_wait().is_none());
        for i in 1..200 {
            log.thinking("lead", true, t(base, 2_100 + i));
        }
        assert_eq!(log.lead_open_tool(), None);

        // Starting another tool re-arms tool tracking, and thinking closes it properly.
        log.tool("lead", Some("t2"), "read", "src/main.rs", t(base, 3_000));
        assert!(log.lead_open_tool().is_some());
        log.thinking("lead", true, t(base, 3_500));
        assert!(log.lead_open_tool().is_none());
        assert_eq!(log.tools[1].end, Some(t(base, 3_500)));
    }
}
