use std::collections::BTreeSet;

use crate::model::{ChecklistStatus, ModelSpec, Provider};
pub use crate::ui::activity::{
    IntervalStatus, TimelineTrackBounds, TrackRole, TrackSegment, format_seconds,
};
use crate::ui::activity::ms_from_track_x;

pub const TOTAL_DURATION_MS: u32 = 12_000;
pub const STANDARD_TICK_MS: u32 = 50;
pub const REDUCED_TICK_MS: u32 = 850;
pub const INSTANT_TICK_MS: u32 = 650;

/// Ordered discrete milestones used for Prev/Next stepping and Reduced/Instant playback.
pub const EVENT_MILESTONES_MS: [u32; 10] = [
    0,      // Lead starts Thinking
    1_800,  // Lead hands off; Implementation worker starts
    2_400,  // Tests worker starts in parallel
    3_400,  // Implementation begins Edit; Tests finishes Read
    4_200,  // Tests starts Test run while Implementation edits (peak parallel)
    6_800,  // Implementation Edit finishes
    7_800,  // Both workers done; Lead begins Synthesizing
    9_200,  // Lead begins Streaming reply
    10_400, // Mid-stream reply chunks
    12_000, // Complete resting state
];

pub const SCENARIO_PROMPT: &str =
    "Add a retry cap to the webhook worker and return a clear timeout message when attempts run out.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Idle,
    Playing,
    Paused,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickOutcome {
    Ignored,
    Advanced,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityTrack {
    pub id: &'static str,
    pub name: &'static str,
    pub role: TrackRole,
    pub model_name: String,
    pub provider: Provider,
    pub segments: Vec<TrackSegment>,
}

impl ActivityTrack {
    pub fn status_at(&self, elapsed_ms: u32) -> IntervalStatus {
        if self
            .segments
            .iter()
            .any(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Active)
        {
            return IntervalStatus::Active;
        }
        if self
            .segments
            .iter()
            .all(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Completed)
        {
            return IntervalStatus::Completed;
        }
        if self
            .segments
            .iter()
            .any(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Completed)
        {
            // Between segments (e.g. Lead waiting while parallel workers run).
            return IntervalStatus::Pending;
        }
        IntervalStatus::Pending
    }

    #[allow(dead_code)]
    pub fn active_label_at(&self, elapsed_ms: u32) -> &'static str {
        if let Some(seg) = self
            .segments
            .iter()
            .find(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Active)
        {
            return seg.label;
        }
        if self
            .segments
            .iter()
            .all(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Completed)
        {
            return "Done";
        }
        if self
            .segments
            .iter()
            .any(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Completed)
        {
            return "Waiting on workers";
        }
        "Queued"
    }

    #[allow(dead_code)]
    pub fn active_elapsed_ms(&self, elapsed_ms: u32) -> u32 {
        self.segments
            .iter()
            .map(|seg| seg.filled_end_ms(elapsed_ms).saturating_sub(seg.start_ms))
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistStep {
    pub id: &'static str,
    pub title: &'static str,
    pub owner_name: &'static str,
    pub role: TrackRole,
    pub model_name: String,
    pub provider: Provider,
    pub segments: Vec<TrackSegment>,
}

impl ChecklistStep {
    pub fn status_at(&self, elapsed_ms: u32) -> ChecklistStatus {
        if self
            .segments
            .iter()
            .any(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Active)
        {
            ChecklistStatus::InProgress
        } else if !self.segments.is_empty()
            && self
                .segments
                .iter()
                .all(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Completed)
        {
            ChecklistStatus::Done
        } else {
            ChecklistStatus::Pending
        }
    }

    #[allow(dead_code)]
    pub fn active_label_at(&self, elapsed_ms: u32) -> &'static str {
        if let Some(seg) = self
            .segments
            .iter()
            .find(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Active)
        {
            return seg.label;
        }
        if !self.segments.is_empty()
            && self
                .segments
                .iter()
                .all(|seg| seg.status_at(elapsed_ms) == IntervalStatus::Completed)
        {
            return "Done";
        }
        "Queued"
    }

    #[allow(dead_code)]
    pub fn active_elapsed_ms(&self, elapsed_ms: u32) -> u32 {
        self.segments
            .iter()
            .map(|seg| seg.filled_end_ms(elapsed_ms).saturating_sub(seg.start_ms))
            .sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Edit,
    Test,
}

impl ToolKind {
    pub fn label(self) -> &'static str {
        match self {
            ToolKind::Read => "Read",
            ToolKind::Edit => "Edit",
            ToolKind::Test => "Test",
        }
    }

    pub fn icon_path(self) -> &'static str {
        match self {
            ToolKind::Read => "icons/files.svg",
            ToolKind::Edit => "icons/compose.svg",
            ToolKind::Test => "icons/terminal.svg",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedToolCall {
    pub id: &'static str,
    pub kind: ToolKind,
    pub worker_name: &'static str,
    pub target: &'static str,
    pub start_ms: u32,
    pub end_ms: u32,
    pub running_summary: &'static str,
    pub result_summary: &'static str,
    pub mock_output: &'static str,
}

impl SimulatedToolCall {
    pub fn status_at(&self, elapsed_ms: u32) -> IntervalStatus {
        if elapsed_ms < self.start_ms {
            IntervalStatus::Pending
        } else if elapsed_ms < self.end_ms {
            IntervalStatus::Active
        } else {
            IntervalStatus::Completed
        }
    }

    pub fn elapsed_ms_at(&self, elapsed_ms: u32) -> u32 {
        if elapsed_ms <= self.start_ms {
            0
        } else {
            elapsed_ms.min(self.end_ms).saturating_sub(self.start_ms)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplyChunk {
    pub reveal_ms: u32,
    pub text: &'static str,
}

pub const REPLY_CHUNKS: [ReplyChunk; 5] = [
    ReplyChunk {
        reveal_ms: 9_200,
        text: "Capped webhook retries at MAX_ATTEMPTS = 3 total attempts (2 backoff waits: 200ms, 600ms) in src/webhook/retry.rs.",
    },
    ReplyChunk {
        reveal_ms: 9_800,
        text: " When 429 or 5xx responses exhaust all 3 attempts, send_with_retry now returns RetryError::Exhausted with the attempt count, last HTTP status, and accumulated backoff (800ms).",
    },
    ReplyChunk {
        reveal_ms: 10_400,
        text: " Other 4xx responses (excluding 429) short-circuit immediately with RetryError::Rejected so invalid payloads fail fast without waiting on retries.",
    },
    ReplyChunk {
        reveal_ms: 11_100,
        text: " Verified with 4 simulated tests in tests/webhook_retry.rs covering the 3-attempt cap, 429/503 retries, RetryError::Exhausted metadata, and 400 short-circuiting.",
    },
    ReplyChunk {
        reveal_ms: 11_700,
        text: " Local simulation complete — no files were modified and no commands were executed.",
    },
];

#[derive(Debug, Clone)]
pub struct ActivityState {
    pub playback: PlaybackState,
    pub elapsed_ms: u32,
    pub playback_gen: u64,
    pub has_auto_started: bool,
    pub lead_model: ModelSpec,
    pub impl_model: ModelSpec,
    pub tests_model: ModelSpec,
    pub expanded_tools: BTreeSet<String>,
    pub checklist_collapsed: bool,
}

impl ActivityState {
    pub fn new(selected_model: &ModelSpec, catalog: &[ModelSpec]) -> Self {
        let (impl_model, tests_model) = pick_worker_models(selected_model, catalog);
        Self {
            playback: PlaybackState::Idle,
            elapsed_ms: 0,
            playback_gen: 1,
            has_auto_started: false,
            lead_model: selected_model.clone(),
            impl_model,
            tests_model,
            expanded_tools: BTreeSet::new(),
            checklist_collapsed: false,
        }
    }

    pub fn bump_gen(&mut self) -> u64 {
        self.playback_gen = self.playback_gen.wrapping_add(1).max(1);
        self.playback_gen
    }

    /// Updates lead/worker models only before the first run has started.
    pub fn sync_idle_model(&mut self, selected_model: &ModelSpec, catalog: &[ModelSpec]) {
        if !self.has_auto_started {
            let (impl_model, tests_model) = pick_worker_models(selected_model, catalog);
            self.lead_model = selected_model.clone();
            self.impl_model = impl_model;
            self.tests_model = tests_model;
        }
    }

    /// Called when the user switches to the Activity tab.
    /// Starts once automatically on first entry; subsequent visits preserve position.
    pub fn on_enter_tab(
        &mut self,
        selected_model: &ModelSpec,
        catalog: &[ModelSpec],
    ) -> Option<u64> {
        if !self.has_auto_started {
            Some(self.restart(selected_model, catalog))
        } else {
            None
        }
    }

    /// Called when leaving the Activity tab so playback pauses cleanly and no background ticks run while hidden.
    pub fn on_leave_tab(&mut self) -> bool {
        if self.playback == PlaybackState::Playing {
            self.playback = PlaybackState::Paused;
            self.bump_gen();
            true
        } else {
            false
        }
    }

    /// Explicit Pause / Resume (or Replay when completed).
    /// Returns `Some(gen)` if a new bounded tick loop should be started.
    pub fn toggle_play_pause(
        &mut self,
        selected_model: &ModelSpec,
        catalog: &[ModelSpec],
    ) -> Option<u64> {
        match self.playback {
            PlaybackState::Playing => {
                self.playback = PlaybackState::Paused;
                self.bump_gen();
                None
            }
            PlaybackState::Paused => {
                self.playback = PlaybackState::Playing;
                self.has_auto_started = true;
                Some(self.bump_gen())
            }
            PlaybackState::Idle | PlaybackState::Completed => {
                Some(self.restart(selected_model, catalog))
            }
        }
    }

    /// Restarts the deterministic scenario from 0ms, capturing the currently selected mock model as Lead.
    pub fn restart(&mut self, selected_model: &ModelSpec, catalog: &[ModelSpec]) -> u64 {
        let (impl_model, tests_model) = pick_worker_models(selected_model, catalog);
        self.lead_model = selected_model.clone();
        self.impl_model = impl_model;
        self.tests_model = tests_model;
        self.elapsed_ms = 0;
        self.expanded_tools.clear();
        self.has_auto_started = true;
        self.playback = PlaybackState::Playing;
        self.bump_gen()
    }

    /// Advances playback on a timer tick. Rejects stale generations and non-playing states.
    /// Under `discrete_only` (Reduced or Instant motion), snaps cleanly between event milestones
    /// instead of interpolating continuous spatial travel.
    pub fn tick(&mut self, play_gen: u64, delta_ms: u32, discrete_only: bool) -> TickOutcome {
        if play_gen != self.playback_gen || self.playback != PlaybackState::Playing {
            return TickOutcome::Ignored;
        }

        let next_ms = if discrete_only {
            next_milestone_after(self.elapsed_ms)
        } else {
            self.elapsed_ms.saturating_add(delta_ms).min(TOTAL_DURATION_MS)
        };

        self.elapsed_ms = next_ms;
        if self.elapsed_ms >= TOTAL_DURATION_MS {
            self.elapsed_ms = TOTAL_DURATION_MS;
            self.playback = PlaybackState::Completed;
            self.bump_gen();
            TickOutcome::Completed
        } else {
            TickOutcome::Advanced
        }
    }

    /// Steps forward to the next meaningful event milestone and holds (pauses) for inspection.
    pub fn step_next(&mut self) -> bool {
        self.has_auto_started = true;
        let next = next_milestone_after(self.elapsed_ms);
        let changed = next != self.elapsed_ms || self.playback == PlaybackState::Playing;
        self.elapsed_ms = next;
        self.playback = if self.elapsed_ms >= TOTAL_DURATION_MS {
            PlaybackState::Completed
        } else {
            PlaybackState::Paused
        };
        self.bump_gen();
        changed
    }

    /// Steps backward to the previous meaningful event milestone and holds (pauses) for inspection.
    pub fn step_prev(&mut self) -> bool {
        self.has_auto_started = true;
        let prev = prev_milestone_before(self.elapsed_ms);
        let changed = prev != self.elapsed_ms || self.playback == PlaybackState::Playing;
        self.elapsed_ms = prev;
        self.playback = PlaybackState::Paused;
        self.bump_gen();
        self.prune_hidden_tool_disclosures();
        changed
    }

    /// Seeks directly to `target_ms` (clamped to `0..=TOTAL_DURATION_MS`), snapping to the nearest
    /// event milestone when `discrete_only` is true. Pauses active playback, invalidates stale
    /// playback ticks, enters `Completed` at the `TOTAL_DURATION_MS` endpoint, and prunes any
    /// expanded tool disclosures that are no longer visible at the new timestamp.
    pub fn seek_to_ms(&mut self, target_ms: u32, discrete_only: bool) -> bool {
        let clamped = target_ms.min(TOTAL_DURATION_MS);
        let resolved = if discrete_only {
            nearest_milestone(clamped)
        } else {
            clamped
        };
        let next_playback = if resolved >= TOTAL_DURATION_MS {
            PlaybackState::Completed
        } else {
            PlaybackState::Paused
        };
        let prev_expanded_len = self.expanded_tools.len();
        let changed = resolved != self.elapsed_ms
            || self.playback != next_playback
            || !self.has_auto_started;

        self.has_auto_started = true;
        self.elapsed_ms = resolved;
        self.playback = next_playback;
        self.bump_gen();
        self.prune_hidden_tool_disclosures();

        changed || self.expanded_tools.len() != prev_expanded_len
    }

    /// Maps a pointer x-coordinate against laid-out timeline track bounds and seeks there.
    pub fn seek_from_track_x(
        &mut self,
        x_px: f32,
        track: TimelineTrackBounds,
        discrete_only: bool,
    ) -> bool {
        let target_ms = timeline_ms_from_track_x(x_px, track, discrete_only);
        self.seek_to_ms(target_ms, discrete_only)
    }

    fn prune_hidden_tool_disclosures(&mut self) {
        if self.expanded_tools.is_empty() {
            return;
        }
        let visible_ids: BTreeSet<&'static str> = self
            .all_tool_calls()
            .into_iter()
            .filter(|call| self.elapsed_ms >= call.start_ms)
            .map(|call| call.id)
            .collect();
        self.expanded_tools
            .retain(|id| visible_ids.contains(id.as_str()));
    }

    pub fn can_step_prev(&self) -> bool {
        self.elapsed_ms > 0
    }

    pub fn can_step_next(&self) -> bool {
        self.elapsed_ms < TOTAL_DURATION_MS
    }

    pub fn toggle_tool_expanded(&mut self, tool_id: &str) -> bool {
        if self.expanded_tools.contains(tool_id) {
            self.expanded_tools.remove(tool_id);
            false
        } else {
            self.expanded_tools.insert(tool_id.to_string());
            true
        }
    }

    pub fn is_tool_expanded(&self, tool_id: &str) -> bool {
        self.expanded_tools.contains(tool_id)
    }

    pub fn toggle_checklist_collapsed(&mut self) -> bool {
        self.checklist_collapsed = !self.checklist_collapsed;
        self.checklist_collapsed
    }

    /// Derives the 4 synchronized checklist steps directly from `self.tracks()`,
    /// splitting Lead's initial thinking segment and final synthesis/streaming segments
    /// without duplicating timing boundaries.
    pub fn checklist_steps(&self) -> Vec<ChecklistStep> {
        let tracks = self.tracks();
        let lead = &tracks[0];
        let implementation = &tracks[1];
        let tests = &tracks[2];

        let plan_segments = lead.segments.get(0..1).unwrap_or(&[]).to_vec();
        let summarize_segments = lead.segments.get(1..).unwrap_or(&[]).to_vec();

        vec![
            ChecklistStep {
                id: "step-plan",
                title: "Plan retry policy",
                owner_name: lead.name,
                role: lead.role,
                model_name: lead.model_name.clone(),
                provider: lead.provider,
                segments: plan_segments,
            },
            ChecklistStep {
                id: "step-impl",
                title: "Cap retries",
                owner_name: implementation.name,
                role: implementation.role,
                model_name: implementation.model_name.clone(),
                provider: implementation.provider,
                segments: implementation.segments.clone(),
            },
            ChecklistStep {
                id: "step-tests",
                title: "Test timeouts",
                owner_name: tests.name,
                role: tests.role,
                model_name: tests.model_name.clone(),
                provider: tests.provider,
                segments: tests.segments.clone(),
            },
            ChecklistStep {
                id: "step-summarize",
                title: "Summarize results",
                owner_name: lead.name,
                role: lead.role,
                model_name: lead.model_name.clone(),
                provider: lead.provider,
                segments: summarize_segments,
            },
        ]
    }

    pub fn checklist_progress(&self) -> (usize, usize) {
        let steps = self.checklist_steps();
        let done = steps
            .iter()
            .filter(|s| s.status_at(self.elapsed_ms) == ChecklistStatus::Done)
            .count();
        (done, steps.len())
    }

    pub fn active_checklist_titles(&self) -> Vec<&'static str> {
        self.checklist_steps()
            .into_iter()
            .filter(|s| s.status_at(self.elapsed_ms) == ChecklistStatus::InProgress)
            .map(|s| s.title)
            .collect()
    }

    pub fn checklist_collapsed_summary(&self) -> String {
        let (done, total) = self.checklist_progress();
        if done == total && total > 0 {
            return "All steps complete".into();
        }
        let active = self.active_checklist_titles();
        match active.as_slice() {
            [only] => (*only).into(),
            [first, second] => format!("{first} & {second}"),
            [] => self.current_phase_label().into(),
            many => many.join(", "),
        }
    }

    pub fn tracks(&self) -> Vec<ActivityTrack> {
        vec![
            ActivityTrack {
                id: "track-lead",
                name: "Lead",
                role: TrackRole::Lead,
                model_name: self.lead_model.display_name.clone(),
                provider: self.lead_model.provider,
                segments: vec![
                    TrackSegment {
                        start_ms: 0,
                        end_ms: 1_800,
                        label: "Thinking",
                    },
                    TrackSegment {
                        start_ms: 7_800,
                        end_ms: 9_200,
                        label: "Synthesizing",
                    },
                    TrackSegment {
                        start_ms: 9_200,
                        end_ms: TOTAL_DURATION_MS,
                        label: "Streaming",
                    },
                ],
            },
            ActivityTrack {
                id: "track-implementation",
                name: "Implementation",
                role: TrackRole::Worker,
                model_name: self.impl_model.display_name.clone(),
                provider: self.impl_model.provider,
                segments: vec![TrackSegment {
                    start_ms: 1_800,
                    end_ms: 7_400,
                    label: "Editing retry loop",
                }],
            },
            ActivityTrack {
                id: "track-tests",
                name: "Tests",
                role: TrackRole::Worker,
                model_name: self.tests_model.display_name.clone(),
                provider: self.tests_model.provider,
                segments: vec![TrackSegment {
                    start_ms: 2_400,
                    end_ms: 7_800,
                    label: "Running timeout suite",
                }],
            },
        ]
    }

    pub fn all_tool_calls(&self) -> Vec<SimulatedToolCall> {
        vec![
            SimulatedToolCall {
                id: "tool-read-worker",
                kind: ToolKind::Read,
                worker_name: "Implementation",
                target: "src/webhook/retry.rs",
                start_ms: 1_900,
                end_ms: 3_100,
                running_summary: "Inspecting retry loop and error path",
                result_summary: "Located unbounded retry policy in src/webhook/retry.rs (max_attempts: Option<u8>).",
                mock_output: "src/webhook/retry.rs\n- WebhookRetryPolicy.max_attempts defaults to None (unbounded retries on 5xx)\n- Exhausted deliveries return RetryError::Timeout without last_status or accumulated backoff",
            },
            SimulatedToolCall {
                id: "tool-read-tests",
                kind: ToolKind::Read,
                worker_name: "Tests",
                target: "tests/webhook_retry.rs",
                start_ms: 2_500,
                end_ms: 3_600,
                running_summary: "Reviewing webhook test fixtures",
                result_summary: "2 existing cases cover 200 OK and 400 short-circuit.",
                mock_output: "tests/webhook_retry.rs:1-46\n- test_delivery_succeeds_first_attempt (ok)\n- test_invalid_payload_does_not_retry (ok)\n- Missing: 3-attempt cap, 429/5xx retries, and RetryError::Exhausted metadata",
            },
            SimulatedToolCall {
                id: "tool-edit-worker",
                kind: ToolKind::Edit,
                worker_name: "Implementation",
                target: "src/webhook/retry.rs",
                start_ms: 3_400,
                end_ms: 6_800,
                running_summary: "Applying 3-attempt cap and RetryError::Exhausted",
                result_summary: "Added MAX_ATTEMPTS = 3 (200ms, 600ms waits) and RetryError::Exhausted.",
                mock_output: "+ pub const MAX_ATTEMPTS: u8 = 3; // 1 initial try + 2 backoffs\n+ const BACKOFF_SCHEDULE_MS: [u64; 2] = [200, 600];\n+ Err(RetryError::Exhausted { attempts: self.max_attempts, last_status, elapsed_ms })\n1 file changed, 6 insertions(+), 2 deletions(-)",
            },
            SimulatedToolCall {
                id: "tool-test-suite",
                kind: ToolKind::Test,
                worker_name: "Tests",
                target: "cargo test webhook_retry",
                start_ms: 4_200,
                end_ms: 7_600,
                running_summary: "Running simulated retry and exhaustion checks",
                result_summary: "4 passed, 0 failed (simulated)",
                mock_output: "running 4 tests\ntest webhook_retry::caps_at_three_total_attempts_with_two_backoffs ... ok\ntest webhook_retry::stops_immediately_on_400_bad_payload ... ok\ntest webhook_retry::retries_429_and_503_then_succeeds_on_attempt_3 ... ok\ntest webhook_retry::exhausted_error_includes_last_status_and_elapsed_ms ... ok\ntest result: ok. 4 passed; 0 failed",
            },
        ]
    }

    pub fn visible_tool_calls(&self) -> Vec<SimulatedToolCall> {
        self.all_tool_calls()
            .into_iter()
            .filter(|call| self.elapsed_ms >= call.start_ms)
            .collect()
    }

    /// Returns the number of parallel workers actively running at `elapsed_ms`.
    pub fn active_parallel_workers(&self) -> usize {
        self.tracks()
            .into_iter()
            .filter(|t| t.role == TrackRole::Worker && t.status_at(self.elapsed_ms) == IntervalStatus::Active)
            .count()
    }

    pub fn current_phase_label(&self) -> &'static str {
        if self.elapsed_ms >= TOTAL_DURATION_MS {
            "Complete"
        } else if self.elapsed_ms >= 9_200 {
            "Streaming reply"
        } else if self.elapsed_ms >= 7_800 {
            "Synthesizing"
        } else if self.active_parallel_workers() >= 2 {
            "2 workers in parallel"
        } else if self.elapsed_ms >= 1_800 {
            "Worker running"
        } else {
            "Lead thinking"
        }
    }

    pub fn current_milestone_index(&self) -> usize {
        EVENT_MILESTONES_MS
            .iter()
            .rposition(|&m| m <= self.elapsed_ms)
            .unwrap_or(0)
    }

    pub fn streamed_reply_text(&self) -> String {
        let mut out = String::new();
        for chunk in REPLY_CHUNKS {
            if self.elapsed_ms >= chunk.reveal_ms {
                out.push_str(chunk.text);
            }
        }
        out
    }

    #[cfg(test)]
    pub fn revealed_chunk_count(&self) -> usize {
        REPLY_CHUNKS
            .iter()
            .filter(|chunk| self.elapsed_ms >= chunk.reveal_ms)
            .count()
    }

    pub fn progress_fraction(&self) -> f32 {
        (self.elapsed_ms as f32 / TOTAL_DURATION_MS as f32).clamp(0.0, 1.0)
    }
}

/// Returns the nearest event milestone in `EVENT_MILESTONES_MS` for `elapsed_ms`.
pub fn nearest_milestone(elapsed_ms: u32) -> u32 {
    let clamped = elapsed_ms.min(TOTAL_DURATION_MS);
    EVENT_MILESTONES_MS
        .iter()
        .copied()
        .min_by_key(|&m| m.abs_diff(clamped))
        .unwrap_or(0)
}

/// Maps a horizontal pointer coordinate `x_px` against a laid-out timeline track
/// `[left_px, left_px + width_px]` to a clamped `0..=TOTAL_DURATION_MS` timestamp.
/// Clicking within the first or last few logical pixels of the track (bounded for narrow tracks)
/// snaps cleanly to `0` or `TOTAL_DURATION_MS` while preserving linear interior mapping.
/// Under `discrete_only` (Reduced motion or Instant feel), snaps to the nearest milestone.
pub fn timeline_ms_from_track_x(
    x_px: f32,
    track: TimelineTrackBounds,
    discrete_only: bool,
) -> u32 {
    let raw_ms = ms_from_track_x(x_px, track, TOTAL_DURATION_MS);
    if discrete_only {
        nearest_milestone(raw_ms)
    } else {
        raw_ms
    }
}

fn next_milestone_after(elapsed_ms: u32) -> u32 {
    EVENT_MILESTONES_MS
        .iter()
        .copied()
        .find(|&m| m > elapsed_ms)
        .unwrap_or(TOTAL_DURATION_MS)
}

fn prev_milestone_before(elapsed_ms: u32) -> u32 {
    EVENT_MILESTONES_MS
        .iter()
        .rev()
        .copied()
        .find(|&m| m < elapsed_ms)
        .unwrap_or(0)
}

fn pick_worker_models(lead: &ModelSpec, catalog: &[ModelSpec]) -> (ModelSpec, ModelSpec) {
    let preferred_impl = ["gemini-4-neon", "claude-sonnet-5-5", "gpt-6.2-sol"];
    let preferred_tests = ["claude-sonnet-5-5", "gpt-6.2-sol", "gemini-4-carbon"];

    let impl_model = find_distinct_model(catalog, &preferred_impl, &[&lead.display_name])
        .unwrap_or_else(ModelSpec::neon);
    let tests_model = find_distinct_model(
        catalog,
        &preferred_tests,
        &[&lead.display_name, &impl_model.display_name],
    )
    .unwrap_or_else(ModelSpec::sonnet);

    (impl_model, tests_model)
}

fn find_distinct_model(
    catalog: &[ModelSpec],
    preferred_ids: &[&str],
    exclude_names: &[&str],
) -> Option<ModelSpec> {
    for id in preferred_ids {
        if let Some(found) = catalog.iter().find(|m| {
            (m.cli_model_id.eq_ignore_ascii_case(id) || m.pi_model_id.eq_ignore_ascii_case(id))
                && !exclude_names
                    .iter()
                    .any(|ex| m.display_name.eq_ignore_ascii_case(ex))
        }) {
            return Some(found.clone());
        }
    }
    catalog
        .iter()
        .find(|m| {
            !exclude_names
                .iter()
                .any(|ex| m.display_name.eq_ignore_ascii_case(ex))
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{PlaygroundState, PlaygroundTab};

    #[test]
    fn timeline_transitions_and_parallel_overlap_intervals() {
        let state = PlaygroundState::new(false);
        let mut activity = ActivityState::new(state.selected_model(), &state.models);

        // At 0ms: Lead thinking, workers queued, no tools visible yet
        let tracks_0 = activity.tracks();
        assert_eq!(tracks_0.len(), 3);
        assert_eq!(tracks_0[0].status_at(0), IntervalStatus::Active);
        assert_eq!(tracks_0[0].active_label_at(0), "Thinking");
        assert_eq!(tracks_0[1].status_at(0), IntervalStatus::Pending);
        assert_eq!(tracks_0[2].status_at(0), IntervalStatus::Pending);
        assert_eq!(activity.active_parallel_workers(), 0);
        assert!(activity.visible_tool_calls().is_empty());

        // Mid-parallel at 4.5s: both Implementation (1.8s..7.4s) and Tests (2.4s..7.8s) overlap
        activity.elapsed_ms = 4_500;
        let tracks_mid = activity.tracks();
        assert_eq!(tracks_mid[1].status_at(4_500), IntervalStatus::Active);
        assert_eq!(tracks_mid[2].status_at(4_500), IntervalStatus::Active);
        assert_eq!(activity.active_parallel_workers(), 2);
        assert_eq!(activity.current_phase_label(), "2 workers in parallel");
        assert_eq!(activity.visible_tool_calls().len(), 4);

        // Workers have distinct models from lead and from each other
        assert_ne!(tracks_mid[0].model_name, tracks_mid[1].model_name);
        assert_ne!(tracks_mid[0].model_name, tracks_mid[2].model_name);
        assert_ne!(tracks_mid[1].model_name, tracks_mid[2].model_name);

        // Synthesizing at 8.2s: both workers completed, lead active again
        activity.elapsed_ms = 8_200;
        assert_eq!(tracks_mid[0].status_at(8_200), IntervalStatus::Active);
        assert_eq!(tracks_mid[0].active_label_at(8_200), "Synthesizing");
        assert_eq!(tracks_mid[1].status_at(8_200), IntervalStatus::Completed);
        assert_eq!(tracks_mid[2].status_at(8_200), IntervalStatus::Completed);

        // Streaming at 10.5s: partial chunks revealed
        activity.elapsed_ms = 10_500;
        assert_eq!(tracks_mid[0].active_label_at(10_500), "Streaming");
        assert_eq!(activity.revealed_chunk_count(), 3);
        assert!(activity.streamed_reply_text().contains("3 attempts"));

        // Completed at 12.0s: all tracks done and all chunks visible
        activity.elapsed_ms = TOTAL_DURATION_MS;
        assert_eq!(tracks_mid[0].status_at(TOTAL_DURATION_MS), IntervalStatus::Completed);
        assert_eq!(tracks_mid[1].status_at(TOTAL_DURATION_MS), IntervalStatus::Completed);
        assert_eq!(tracks_mid[2].status_at(TOTAL_DURATION_MS), IntervalStatus::Completed);
        assert_eq!(activity.revealed_chunk_count(), REPLY_CHUNKS.len());
    }

    #[test]
    fn manual_stepping_forward_and_backward_pauses_and_holds() {
        let state = PlaygroundState::new(false);
        let mut activity = ActivityState::new(state.selected_model(), &state.models);
        let play_gen = activity.on_enter_tab(state.selected_model(), &state.models).unwrap();
        assert_eq!(activity.playback, PlaybackState::Playing);

        assert!(activity.step_next());
        assert_eq!(activity.elapsed_ms, EVENT_MILESTONES_MS[1]);
        assert_eq!(activity.playback, PlaybackState::Paused);
        // Old playing generation is invalidated by stepping
        assert_eq!(activity.tick(play_gen, STANDARD_TICK_MS, false), TickOutcome::Ignored);

        assert!(activity.step_next());
        assert_eq!(activity.elapsed_ms, EVENT_MILESTONES_MS[2]);
        assert!(activity.step_prev());
        assert_eq!(activity.elapsed_ms, EVENT_MILESTONES_MS[1]);
        assert!(activity.step_prev());
        assert_eq!(activity.elapsed_ms, 0);
        assert!(!activity.can_step_prev());

        // Step all the way to completion
        while activity.can_step_next() {
            activity.step_next();
        }
        assert_eq!(activity.elapsed_ms, TOTAL_DURATION_MS);
        assert_eq!(activity.playback, PlaybackState::Completed);
        assert!(!activity.can_step_next());
    }

    #[test]
    fn pause_exit_tab_preserves_position_and_rejects_stale_callbacks() {
        let mut state = PlaygroundState::new(false);
        assert_eq!(state.tab, PlaygroundTab::Composer);

        // First entry auto-starts once
        let gen1 = state.switch_tab(PlaygroundTab::Activity).expect("auto-starts on first entry");
        assert_eq!(state.activity.playback, PlaybackState::Playing);
        assert_eq!(state.activity.tick(gen1, 2_600, false), TickOutcome::Advanced);
        assert_eq!(state.activity.elapsed_ms, 2_600);

        // Leaving tab pauses playback and preserves position
        assert!(state.switch_tab(PlaygroundTab::Composer).is_none());
        assert_eq!(state.activity.playback, PlaybackState::Paused);
        assert_eq!(state.activity.elapsed_ms, 2_600);
        assert_eq!(state.activity.tick(gen1, STANDARD_TICK_MS, false), TickOutcome::Ignored);

        // Returning to Activity preserves paused position (does not auto-restart)
        assert!(state.switch_tab(PlaygroundTab::Activity).is_none());
        assert_eq!(state.activity.playback, PlaybackState::Paused);
        assert_eq!(state.activity.elapsed_ms, 2_600);
    }

    #[test]
    fn restart_captures_selected_model_including_gpt_6_3_astra_and_rejects_stale_gen() {
        let mut state = PlaygroundState::new(false);
        let astra_idx = state
            .models
            .iter()
            .position(|m| m.display_name == "GPT-6.3 Astra")
            .expect("GPT-6.3 Astra present");
        state.select_model(astra_idx);

        let gen1 = state.switch_tab(PlaygroundTab::Activity).expect("starts with GPT-6.3 Astra");
        assert_eq!(state.activity.lead_model.display_name, "GPT-6.3 Astra");
        assert_ne!(state.activity.impl_model.display_name, "GPT-6.3 Astra");
        assert_ne!(state.activity.tests_model.display_name, "GPT-6.3 Astra");

        assert_eq!(state.activity.tick(gen1, 5_000, false), TickOutcome::Advanced);
        let gen2 = state.restart_activity();
        assert_ne!(gen1, gen2);
        assert_eq!(state.activity.elapsed_ms, 0);
        assert_eq!(state.activity.playback, PlaybackState::Playing);

        // Stale gen1 rejected after restart
        assert_eq!(state.activity.tick(gen1, 500, false), TickOutcome::Ignored);
        assert_eq!(state.activity.elapsed_ms, 0);
    }

    #[test]
    fn reset_invalidates_active_playback_and_restores_idle_defaults() {
        let mut state = PlaygroundState::new(false);
        let gen1 = state.switch_tab(PlaygroundTab::Activity).unwrap();
        assert_eq!(state.activity.tick(gen1, 4_500, false), TickOutcome::Advanced);
        state.activity.toggle_tool_expanded("tool-read-worker");
        assert!(state.activity.is_tool_expanded("tool-read-worker"));

        state.reset();
        assert_eq!(state.tab, PlaygroundTab::Composer);
        assert_eq!(state.activity.playback, PlaybackState::Idle);
        assert_eq!(state.activity.elapsed_ms, 0);
        assert!(!state.activity.has_auto_started);
        assert!(!state.activity.is_tool_expanded("tool-read-worker"));

        // Stale callback from before reset must be ignored
        assert_eq!(state.activity.tick(gen1, 500, false), TickOutcome::Ignored);
        assert_eq!(state.activity.elapsed_ms, 0);
    }

    #[test]
    fn discrete_motion_mode_advances_by_milestones_without_interpolation() {
        let state = PlaygroundState::new(true);
        assert!(state.motion_spec().is_reduced());

        let mut activity = ActivityState::new(state.selected_model(), &state.models);
        let play_gen = activity.on_enter_tab(state.selected_model(), &state.models).unwrap();

        for expected in EVENT_MILESTONES_MS.iter().skip(1) {
            let outcome = activity.tick(play_gen, REDUCED_TICK_MS, true);
            assert_eq!(activity.elapsed_ms, *expected);
            if *expected == TOTAL_DURATION_MS {
                assert_eq!(outcome, TickOutcome::Completed);
                assert_eq!(activity.playback, PlaybackState::Completed);
            } else {
                assert_eq!(outcome, TickOutcome::Advanced);
            }
        }
    }

    #[test]
    fn expandable_tool_disclosure_toggles_cleanly() {
        let state = PlaygroundState::new(false);
        let mut activity = ActivityState::new(state.selected_model(), &state.models);
        assert!(!activity.is_tool_expanded("tool-edit-worker"));
        assert!(activity.toggle_tool_expanded("tool-edit-worker"));
        assert!(activity.is_tool_expanded("tool-edit-worker"));
        assert!(!activity.toggle_tool_expanded("tool-edit-worker"));
        assert!(!activity.is_tool_expanded("tool-edit-worker"));
    }

    #[test]
    fn completion_stops_without_looping_and_instant_feel_is_discrete() {
        let mut state = PlaygroundState::new(false);
        state.set_animation_feel(crate::config::AnimationFeel::Instant);
        assert!(state.motion_spec().is_reduced());

        let play_gen = state.switch_tab(PlaygroundTab::Activity).unwrap();
        let mut steps = 0;
        loop {
            steps += 1;
            let outcome = state.activity.tick(play_gen, INSTANT_TICK_MS, true);
            if outcome == TickOutcome::Completed {
                break;
            }
            assert_eq!(outcome, TickOutcome::Advanced);
            assert!(steps < 20);
        }
        assert_eq!(steps, EVENT_MILESTONES_MS.len() - 1);
        assert_eq!(state.activity.playback, PlaybackState::Completed);
        assert_eq!(state.activity.elapsed_ms, TOTAL_DURATION_MS);

        // Further ticks with the old generation are ignored (no autoplay loop)
        assert_eq!(
            state.activity.tick(play_gen, INSTANT_TICK_MS, true),
            TickOutcome::Ignored
        );
        assert_eq!(state.activity.elapsed_ms, TOTAL_DURATION_MS);
    }

    #[test]
    fn checklist_steps_derive_from_tracks_and_report_exact_boundaries() {
        let state = PlaygroundState::new(false);
        let mut activity = ActivityState::new(state.selected_model(), &state.models);
        let tracks = activity.tracks();
        let steps = activity.checklist_steps();

        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].segments, vec![tracks[0].segments[0]]);
        assert_eq!(steps[1].segments, tracks[1].segments);
        assert_eq!(steps[2].segments, tracks[2].segments);
        assert_eq!(steps[3].segments, tracks[0].segments[1..].to_vec());
        assert_eq!(steps[0].model_name, tracks[0].model_name);
        assert_eq!(steps[1].model_name, tracks[1].model_name);
        assert_eq!(steps[2].model_name, tracks[2].model_name);
        assert_eq!(steps[3].model_name, tracks[0].model_name);

        let statuses_at = |ms: u32| -> [ChecklistStatus; 4] {
            [
                steps[0].status_at(ms),
                steps[1].status_at(ms),
                steps[2].status_at(ms),
                steps[3].status_at(ms),
            ]
        };

        // Start (0ms): 0/4, Lead planning active
        activity.elapsed_ms = 0;
        assert_eq!(activity.checklist_progress(), (0, 4));
        assert_eq!(
            statuses_at(0),
            [
                ChecklistStatus::InProgress,
                ChecklistStatus::Pending,
                ChecklistStatus::Pending,
                ChecklistStatus::Pending,
            ]
        );
        assert_eq!(activity.checklist_collapsed_summary(), "Plan retry policy");

        // Implementation starts (1.8s): 1/4
        activity.elapsed_ms = 1_800;
        assert_eq!(activity.checklist_progress(), (1, 4));
        assert_eq!(
            statuses_at(1_800),
            [
                ChecklistStatus::Done,
                ChecklistStatus::InProgress,
                ChecklistStatus::Pending,
                ChecklistStatus::Pending,
            ]
        );

        // Parallel overlap (4.2s): 1/4 with BOTH workers marked InProgress
        activity.elapsed_ms = 4_200;
        assert_eq!(activity.checklist_progress(), (1, 4));
        assert_eq!(
            statuses_at(4_200),
            [
                ChecklistStatus::Done,
                ChecklistStatus::InProgress,
                ChecklistStatus::InProgress,
                ChecklistStatus::Pending,
            ]
        );
        assert_eq!(
            activity.active_checklist_titles(),
            vec!["Cap retries", "Test timeouts"]
        );
        assert_eq!(
            activity.checklist_collapsed_summary(),
            "Cap retries & Test timeouts"
        );

        // Implementation completes while Tests finish (7.4s): 2/4
        activity.elapsed_ms = 7_400;
        assert_eq!(activity.checklist_progress(), (2, 4));
        assert_eq!(
            statuses_at(7_400),
            [
                ChecklistStatus::Done,
                ChecklistStatus::Done,
                ChecklistStatus::InProgress,
                ChecklistStatus::Pending,
            ]
        );
        assert_eq!(activity.checklist_collapsed_summary(), "Test timeouts");

        // Lead synthesizes and streams reply (7.8s, 9.2s, 10.4s): 3/4
        for reply_ms in [7_800, 9_200, 10_400] {
            activity.elapsed_ms = reply_ms;
            assert_eq!(activity.checklist_progress(), (3, 4));
            assert_eq!(
                statuses_at(reply_ms),
                [
                    ChecklistStatus::Done,
                    ChecklistStatus::Done,
                    ChecklistStatus::Done,
                    ChecklistStatus::InProgress,
                ]
            );
            assert_eq!(activity.checklist_collapsed_summary(), "Summarize results");
        }
        assert_eq!(steps[3].active_label_at(8_200), "Synthesizing");
        assert_eq!(steps[3].active_label_at(10_400), "Streaming");

        // End (12.0s): 4/4
        activity.elapsed_ms = TOTAL_DURATION_MS;
        assert_eq!(activity.checklist_progress(), (4, 4));
        assert_eq!(
            statuses_at(TOTAL_DURATION_MS),
            [
                ChecklistStatus::Done,
                ChecklistStatus::Done,
                ChecklistStatus::Done,
                ChecklistStatus::Done,
            ]
        );
        assert!(activity.active_checklist_titles().is_empty());
        assert_eq!(activity.checklist_collapsed_summary(), "All steps complete");
    }

    #[test]
    fn checklist_rewind_pause_replay_collapse_and_global_reset_behave_deterministically() {
        let mut state = PlaygroundState::new(false);
        assert!(!state.activity.checklist_collapsed);

        let gen1 = state.switch_tab(PlaygroundTab::Activity).unwrap();
        assert_eq!(state.activity.tick(gen1, 9_400, false), TickOutcome::Advanced);
        assert_eq!(state.activity.checklist_progress(), (3, 4));

        // Pause holds current checklist progress
        assert!(state.toggle_activity_playback().is_none());
        assert_eq!(state.activity.playback, PlaybackState::Paused);
        assert_eq!(state.activity.checklist_progress(), (3, 4));

        // Step backward restores earlier statuses (9_200 -> 7_800 -> 6_800 -> parallel 1/4)
        assert!(state.activity.step_prev()); // 9_200
        assert_eq!(state.activity.checklist_progress(), (3, 4));
        assert!(state.activity.step_prev()); // 7_800
        assert_eq!(state.activity.checklist_progress(), (3, 4));
        assert!(state.activity.step_prev()); // 6_800 (both workers active)
        assert_eq!(state.activity.checklist_progress(), (1, 4));
        assert_eq!(
            state.activity.active_checklist_titles(),
            vec!["Cap retries", "Test timeouts"]
        );

        // Collapse toggles cleanly and survives Replay while progress resets to 0/4
        assert!(state.activity.toggle_checklist_collapsed());
        assert!(state.activity.checklist_collapsed);
        let _gen2 = state.restart_activity();
        assert_eq!(state.activity.elapsed_ms, 0);
        assert_eq!(state.activity.checklist_progress(), (0, 4));
        assert!(state.activity.checklist_collapsed);

        // Global Reset restores expanded checklist default
        state.reset();
        assert!(!state.activity.checklist_collapsed);
        assert_eq!(state.activity.checklist_progress(), (0, 4));
    }

    #[test]
    fn webhook_story_and_simulated_test_output_stay_consistent() {
        let state = PlaygroundState::new(false);
        let mut activity = ActivityState::new(state.selected_model(), &state.models);
        activity.elapsed_ms = TOTAL_DURATION_MS;

        let reply = activity.streamed_reply_text();
        assert!(reply.contains("src/webhook/retry.rs"));
        assert!(reply.contains("MAX_ATTEMPTS = 3"));
        assert!(reply.contains("200ms, 600ms"));
        assert!(reply.contains("429 or 5xx"));
        assert!(reply.contains("RetryError::Exhausted"));
        assert!(reply.contains("800ms"));
        assert!(!reply.contains("worker.rs"));
        assert!(!reply.contains("WebhookError::Timeout"));

        let tools = activity.all_tool_calls();
        let read_tool = tools.iter().find(|t| t.id == "tool-read-worker").unwrap();
        assert_eq!(read_tool.target, "src/webhook/retry.rs");
        let edit_tool = tools.iter().find(|t| t.id == "tool-edit-worker").unwrap();
        assert_eq!(edit_tool.target, "src/webhook/retry.rs");
        assert!(edit_tool.mock_output.contains("MAX_ATTEMPTS: u8 = 3"));
        assert!(edit_tool.mock_output.contains("RetryError::Exhausted"));

        let test_tool = tools.iter().find(|t| t.id == "tool-test-suite").unwrap();
        let test_lines = test_tool
            .mock_output
            .lines()
            .filter(|line| line.starts_with("test webhook_retry::"))
            .count();
        assert_eq!(test_lines, 4);
        assert!(test_tool.mock_output.contains("running 4 tests"));
        assert!(test_tool.mock_output.contains("4 passed; 0 failed"));
    }

    #[test]
    fn timeline_track_x_mapping_clamps_handles_degenerate_bounds_and_snaps_when_discrete() {
        let track = TimelineTrackBounds {
            left_px: 200.0,
            width_px: 400.0,
        };

        // Standard continuous mapping & endpoint clamping
        assert_eq!(timeline_ms_from_track_x(120.0, track, false), 0);
        assert_eq!(timeline_ms_from_track_x(200.0, track, false), 0);
        assert_eq!(timeline_ms_from_track_x(300.0, track, false), 3_000);
        assert_eq!(timeline_ms_from_track_x(400.0, track, false), 6_000);
        assert_eq!(timeline_ms_from_track_x(500.0, track, false), 9_000);
        assert_eq!(timeline_ms_from_track_x(600.0, track, false), TOTAL_DURATION_MS);
        assert_eq!(timeline_ms_from_track_x(780.0, track, false), TOTAL_DURATION_MS);

        // Compact narrow lane (100px) maps finely across non-milestone positions
        let compact = TimelineTrackBounds {
            left_px: 40.0,
            width_px: 100.0,
        };
        assert_eq!(timeline_ms_from_track_x(40.0 + 37.5, compact, false), 4_500);

        // Discrete mode snaps to nearest event milestone across full 0..=12s range
        assert_eq!(timeline_ms_from_track_x(120.0, track, true), 0);
        assert_eq!(timeline_ms_from_track_x(200.0, track, true), 0);
        assert_eq!(timeline_ms_from_track_x(300.0, track, true), 3_400);
        assert_eq!(timeline_ms_from_track_x(400.0, track, true), 6_800);
        assert_eq!(timeline_ms_from_track_x(500.0, track, true), 9_200);
        assert_eq!(timeline_ms_from_track_x(600.0, track, true), TOTAL_DURATION_MS);
        assert_eq!(timeline_ms_from_track_x(780.0, track, true), TOTAL_DURATION_MS);
        for &m in &EVENT_MILESTONES_MS {
            let x = track.left_px + (m as f32 / TOTAL_DURATION_MS as f32) * track.width_px;
            assert_eq!(timeline_ms_from_track_x(x, track, true), m);
        }

        // Degenerate and non-finite inputs are safe
        let zero = TimelineTrackBounds {
            left_px: 50.0,
            width_px: 0.0,
        };
        assert_eq!(timeline_ms_from_track_x(49.0, zero, false), 0);
        assert_eq!(timeline_ms_from_track_x(51.0, zero, false), TOTAL_DURATION_MS);
        assert_eq!(timeline_ms_from_track_x(f32::NAN, track, false), 0);
        assert_eq!(timeline_ms_from_track_x(f32::INFINITY, track, true), 0);
    }

    #[test]
    fn seeking_while_playing_pauses_invalidates_stale_ticks_preserves_models_and_resumes() {
        let mut state = PlaygroundState::new(false);
        let astra_idx = state
            .models
            .iter()
            .position(|m| m.display_name == "GPT-6.3 Astra")
            .expect("GPT-6.3 Astra present");
        state.select_model(astra_idx);

        let gen1 = state.switch_tab(PlaygroundTab::Activity).unwrap();
        let lead_before = state.activity.lead_model.clone();
        let impl_before = state.activity.impl_model.clone();
        let tests_before = state.activity.tests_model.clone();

        assert_eq!(state.activity.tick(gen1, 1_200, false), TickOutcome::Advanced);
        assert_eq!(state.activity.playback, PlaybackState::Playing);

        // Seek into peak parallel region (4.5s) while playing
        let track = TimelineTrackBounds {
            left_px: 100.0,
            width_px: 400.0,
        };
        let x_4500 = track.left_px + (4_500.0 / TOTAL_DURATION_MS as f32) * track.width_px;
        assert!(state.activity.seek_from_track_x(x_4500, track, false));
        assert_eq!(state.activity.elapsed_ms, 4_500);
        assert_eq!(state.activity.playback, PlaybackState::Paused);
        assert_eq!(state.activity.lead_model, lead_before);
        assert_eq!(state.activity.impl_model, impl_before);
        assert_eq!(state.activity.tests_model, tests_before);
        assert_eq!(state.activity.checklist_progress(), (1, 4));
        assert_eq!(state.activity.active_parallel_workers(), 2);
        assert_eq!(state.activity.visible_tool_calls().len(), 4);
        assert!(state.activity.streamed_reply_text().is_empty());

        // Stale tick from gen1 is strictly ignored
        assert_eq!(
            state.activity.tick(gen1, STANDARD_TICK_MS, false),
            TickOutcome::Ignored
        );
        assert_eq!(state.activity.elapsed_ms, 4_500);

        // Resuming continues cleanly from the seeked position at standard speed
        let gen2 = state
            .toggle_activity_playback()
            .expect("resumes from paused seek");
        assert_ne!(gen1, gen2);
        assert_eq!(state.activity.playback, PlaybackState::Playing);
        assert_eq!(
            state.activity.tick(gen2, STANDARD_TICK_MS, false),
            TickOutcome::Advanced
        );
        assert_eq!(state.activity.elapsed_ms, 4_550);

        // Prev/Next continue to work from arbitrary seeked timestamps
        assert!(state.activity.step_next());
        assert_eq!(state.activity.elapsed_ms, 6_800);
        assert!(state.activity.step_prev());
        assert_eq!(state.activity.elapsed_ms, 4_200);
    }

    #[test]
    fn seeking_backward_clears_hidden_tool_disclosures_and_synchronizes_all_views() {
        let state = PlaygroundState::new(false);
        let mut activity = ActivityState::new(state.selected_model(), &state.models);

        // Seek forward into streaming reply (10.5s): all 4 tools visible, 3 reply chunks revealed
        assert!(activity.seek_to_ms(10_500, false));
        assert_eq!(activity.checklist_progress(), (3, 4));
        assert_eq!(activity.visible_tool_calls().len(), 4);
        assert_eq!(activity.revealed_chunk_count(), 3);

        // Expand one early tool (1.9s) and one later tool (4.2s)
        assert!(activity.toggle_tool_expanded("tool-read-worker"));
        assert!(activity.toggle_tool_expanded("tool-test-suite"));
        assert!(activity.is_tool_expanded("tool-read-worker"));
        assert!(activity.is_tool_expanded("tool-test-suite"));

        // Seek backward to 3.0s: tool-read-worker stays visible & expanded; tool-test-suite is hidden & cleared
        assert!(activity.seek_to_ms(3_000, false));
        assert_eq!(activity.checklist_progress(), (1, 4));
        assert_eq!(activity.visible_tool_calls().len(), 2);
        assert_eq!(activity.revealed_chunk_count(), 0);
        assert!(activity.streamed_reply_text().is_empty());
        assert!(activity.is_tool_expanded("tool-read-worker"));
        assert!(!activity.is_tool_expanded("tool-test-suite"));

        // Seeking forward again to 5.0s does not resurrect stale hidden disclosure
        assert!(activity.seek_to_ms(5_000, false));
        assert_eq!(activity.visible_tool_calls().len(), 4);
        assert!(activity.is_tool_expanded("tool-read-worker"));
        assert!(!activity.is_tool_expanded("tool-test-suite"));

        // Seeking back to 0ms clears all disclosures
        assert!(activity.seek_to_ms(0, false));
        assert!(activity.visible_tool_calls().is_empty());
        assert!(activity.expanded_tools.is_empty());
    }

    #[test]
    fn seeking_boundaries_handle_completed_endpoint_and_start_cleanly() {
        let mut state = PlaygroundState::new(false);
        let track = TimelineTrackBounds {
            left_px: 50.0,
            width_px: 240.0,
        };

        // Seek past right edge clamps to 12.0s Completed
        assert!(state.activity.seek_from_track_x(400.0, track, false));
        assert_eq!(state.activity.elapsed_ms, TOTAL_DURATION_MS);
        assert_eq!(state.activity.playback, PlaybackState::Completed);
        assert_eq!(state.activity.checklist_progress(), (4, 4));
        assert_eq!(state.activity.revealed_chunk_count(), REPLY_CHUNKS.len());
        assert!(!state.activity.can_step_next());
        assert!(state.activity.can_step_prev());

        // Seeking backward from Completed returns to Paused and allows Resume
        assert!(state.activity.seek_to_ms(8_000, false));
        assert_eq!(state.activity.elapsed_ms, 8_000);
        assert_eq!(state.activity.playback, PlaybackState::Paused);
        assert_eq!(state.activity.checklist_progress(), (3, 4));
        assert!(state.activity.can_step_next());

        // Seek before left edge clamps to 0.0s Paused
        assert!(state.activity.seek_from_track_x(-20.0, track, false));
        assert_eq!(state.activity.elapsed_ms, 0);
        assert_eq!(state.activity.playback, PlaybackState::Paused);
        assert_eq!(state.activity.checklist_progress(), (0, 4));
        assert!(!state.activity.can_step_prev());
        assert!(state.activity.can_step_next());
    }

    #[test]
    fn reduced_motion_and_instant_feel_seek_discretely_to_event_milestones() {
        let track = TimelineTrackBounds {
            left_px: 80.0,
            width_px: 300.0,
        };

        // OS Reduced Motion
        let mut reduced = PlaygroundState::new(true);
        assert!(reduced.motion_spec().is_reduced());
        let discrete = reduced.motion_spec().is_reduced();

        // Click at 50% (6.0s) snaps to 6.8s milestone and pauses
        assert!(reduced.activity.seek_from_track_x(230.0, track, discrete));
        assert_eq!(reduced.activity.elapsed_ms, 6_800);
        assert!(EVENT_MILESTONES_MS.contains(&reduced.activity.elapsed_ms));
        assert_eq!(reduced.activity.playback, PlaybackState::Paused);

        // Resuming advances discretely to next milestone (7.8s)
        let play_gen = reduced.toggle_activity_playback().unwrap();
        assert_eq!(
            reduced.activity.tick(play_gen, REDUCED_TICK_MS, discrete),
            TickOutcome::Advanced
        );
        assert_eq!(reduced.activity.elapsed_ms, 7_800);

        // Instant animation feel (even without OS reduced motion) also seeks discretely
        let mut instant = PlaygroundState::new(false);
        instant.set_animation_feel(crate::config::AnimationFeel::Instant);
        let instant_discrete = instant.motion_spec().is_reduced();
        assert!(instant_discrete);

        // Click near 100% snaps to 12.0s Completed
        assert!(instant.activity.seek_from_track_x(380.0, track, instant_discrete));
        assert_eq!(instant.activity.elapsed_ms, TOTAL_DURATION_MS);
        assert_eq!(instant.activity.playback, PlaybackState::Completed);

        // Click near 17% (~2.04s) snaps to 1.8s milestone
        assert!(instant.activity.seek_from_track_x(131.0, track, instant_discrete));
        assert_eq!(instant.activity.elapsed_ms, 1_800);
        assert_eq!(instant.activity.playback, PlaybackState::Paused);
    }

    #[test]
    fn seeking_interior_endpoint_pixels_reaches_start_and_completed_while_preserving_interior() {
        let mut state = PlaygroundState::new(false);
        let realistic_tracks = [
            TimelineTrackBounds {
                left_px: 224.0,
                width_px: 400.0,
            },
            TimelineTrackBounds {
                left_px: 224.0,
                width_px: 100.0,
            },
        ];

        for track in realistic_tracks {
            // Last interior pixel and last few logical pixels reach 12.0s Completed
            let last_px = track.left_px + track.width_px - 1.0;
            let near_end_px = track.left_px + track.width_px - 3.0;
            assert_eq!(
                timeline_ms_from_track_x(last_px, track, false),
                TOTAL_DURATION_MS
            );
            assert_eq!(
                timeline_ms_from_track_x(near_end_px, track, false),
                TOTAL_DURATION_MS
            );

            assert!(state.activity.seek_from_track_x(last_px, track, false));
            assert_eq!(state.activity.elapsed_ms, TOTAL_DURATION_MS);
            assert_eq!(state.activity.playback, PlaybackState::Completed);
            assert_eq!(state.activity.checklist_progress(), (4, 4));
            assert_eq!(state.activity.revealed_chunk_count(), REPLY_CHUNKS.len());

            // Just inside the right interior (past endpoint tolerance) stays Paused, not Completed
            let interior_before_end = track.left_px + track.width_px - 6.0;
            assert!(
                state
                    .activity
                    .seek_from_track_x(interior_before_end, track, false)
            );
            assert!(state.activity.elapsed_ms < TOTAL_DURATION_MS);
            assert_eq!(state.activity.playback, PlaybackState::Paused);

            // Midpoint remains exact 6.0s Paused
            let midpoint_px = track.left_px + track.width_px * 0.5;
            assert!(state.activity.seek_from_track_x(midpoint_px, track, false));
            assert_eq!(state.activity.elapsed_ms, TOTAL_DURATION_MS / 2);
            assert_eq!(state.activity.playback, PlaybackState::Paused);

            // First interior pixel and first few logical pixels reach 0.0s Paused
            let first_px = track.left_px + 1.0;
            let near_start_px = track.left_px + 3.0;
            assert_eq!(timeline_ms_from_track_x(first_px, track, false), 0);
            assert_eq!(timeline_ms_from_track_x(near_start_px, track, false), 0);

            assert!(state.activity.seek_from_track_x(first_px, track, false));
            assert_eq!(state.activity.elapsed_ms, 0);
            assert_eq!(state.activity.playback, PlaybackState::Paused);
            assert_eq!(state.activity.checklist_progress(), (0, 4));

            // Just past the left endpoint tolerance maps linearly and pauses
            let interior_after_start = track.left_px + 6.0;
            assert!(
                state
                    .activity
                    .seek_from_track_x(interior_after_start, track, false)
            );
            assert!(state.activity.elapsed_ms > 0);
            assert!(state.activity.elapsed_ms < TOTAL_DURATION_MS);
            assert_eq!(state.activity.playback, PlaybackState::Paused);
        }

        // Narrow track bounds endpoint tolerance to <= 5% of width, preserving linear quarters/midpoint
        let narrow = TimelineTrackBounds {
            left_px: 10.0,
            width_px: 20.0,
        };
        assert_eq!(timeline_ms_from_track_x(11.0, narrow, false), 0);
        assert_eq!(timeline_ms_from_track_x(15.0, narrow, false), 3_000);
        assert_eq!(timeline_ms_from_track_x(20.0, narrow, false), 6_000);
        assert_eq!(timeline_ms_from_track_x(25.0, narrow, false), 9_000);
        assert_eq!(
            timeline_ms_from_track_x(29.0, narrow, false),
            TOTAL_DURATION_MS
        );

        // Direct endpoint seeks reach exact start/Completed
        assert!(state.activity.seek_to_ms(TOTAL_DURATION_MS, false));
        assert_eq!(state.activity.elapsed_ms, TOTAL_DURATION_MS);
        assert_eq!(state.activity.playback, PlaybackState::Completed);

        assert!(state.activity.seek_to_ms(0, false));
        assert_eq!(state.activity.elapsed_ms, 0);
        assert_eq!(state.activity.playback, PlaybackState::Paused);
    }
}
