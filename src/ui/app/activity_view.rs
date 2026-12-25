use std::collections::HashMap;
use std::time::Instant;

use crate::backend::AgentEvent;
use crate::model::{WorkerRunStatus, WorkerWait};
use crate::ui::activity::{ActivityLog, RunEnd, WorkerPhase};

pub(crate) const MAX_ACTIVITY_LOGS: usize = 16;

/// True for events addressed to a delegated worker's own transcript turn.
pub(crate) fn event_is_delegated_worker(ev: &AgentEvent) -> bool {
    let id = match ev {
        AgentEvent::StageStarted { node, .. } => node.id.as_str(),
        AgentEvent::ThinkingState { node_id, .. }
        | AgentEvent::TextDelta { node_id, .. }
        | AgentEvent::ToolActivity { node_id, .. }
        | AgentEvent::ToolUpsert { node_id, .. }
        | AgentEvent::ToolEnded { node_id, .. }
        | AgentEvent::StageError { node_id, .. }
        | AgentEvent::StageFinished { node_id, .. } => node_id.as_str(),
        _ => return false,
    };
    crate::model::is_delegated_worker_id(id)
}

pub(crate) struct ActivityController {
    logs: HashMap<String, ActivityLog>,
    pub(crate) open: bool,
    /// Whether the card's tool list is expanded (collapsed to the latest rows by default).
    pub(crate) tools_expanded: bool,
}

impl ActivityController {
    pub(crate) fn new() -> Self {
        Self {
            logs: HashMap::new(),
            open: false,
            tools_expanded: false,
        }
    }

    /// A run that starts with its workers (an approved research plan) has no Lead stage to open its log.
    pub(crate) fn log_mut(&mut self, session_id: &str) -> Option<&mut ActivityLog> {
        self.logs.get_mut(session_id)
    }

    pub(crate) fn begin_run(&mut self, session_id: &str, at: Instant) {
        if !self.logs.contains_key(session_id) {
            self.evict_oldest_finished_if_full();
        }
        self.logs.insert(session_id.to_string(), ActivityLog::new(at));
        self.open = true;
    }

    pub(crate) fn observe(&mut self, ev: &AgentEvent, at: Instant) {
        // Delegated workers get their lanes from `WorkersUpdated`; their transcript-bubble events
        // would only duplicate them.
        if event_is_delegated_worker(ev) {
            return;
        }
        match ev {
            AgentEvent::StageStarted {
                session_id,
                stage_index,
                node,
            } => {
                let needs_new = match self.logs.get(session_id.as_str()) {
                    None => true,
                    Some(log) => log.is_finished(),
                };
                if needs_new {
                    if !self.logs.contains_key(session_id.as_str()) {
                        self.evict_oldest_finished_if_full();
                    }
                    self.logs
                        .insert(session_id.clone(), ActivityLog::new(at));
                    // A new run opens the timeline once. Closing it by hand keeps it
                    // closed until the next run starts.
                    self.open = true;
                }
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.stage_started(
                        *stage_index,
                        &node.id,
                        &node.role,
                        &node.model.display_name,
                        node.model.provider,
                        at,
                    );
                }
            }
            AgentEvent::ThinkingState {
                session_id,
                node_id,
                active,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.thinking(node_id, *active, at);
                }
            }
            AgentEvent::TextDelta {
                session_id,
                node_id,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.text(node_id, at);
                }
            }
            AgentEvent::ToolActivity {
                session_id,
                node_id,
                verb,
                target,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.tool(node_id, None, verb, target, at);
                }
            }
            AgentEvent::ToolUpsert {
                session_id,
                node_id,
                tool_id,
                verb,
                target,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.tool(node_id, Some(tool_id.as_str()), verb, target, at);
                }
            }
            AgentEvent::ToolEnded {
                session_id,
                node_id,
                tool_id,
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.tool_end(node_id, tool_id, at);
                }
            }
            AgentEvent::ApprovalNeeded { session_id, .. } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.approval_start(at);
                }
            }
            AgentEvent::WorkersUpdated {
                session_id,
                workers,
            }
            | AgentEvent::BackgroundWaveStarted {
                session_id,
                workers,
                ..
            }
            | AgentEvent::BackgroundWaveUpdated {
                session_id,
                workers,
                ..
            }
            | AgentEvent::BackgroundWaveFinished {
                session_id,
                workers,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    let background = !matches!(ev, AgentEvent::WorkersUpdated { .. });
                    for w in workers {
                        let phase = match w.status {
                            WorkerRunStatus::Queued => WorkerPhase::Queued,
                            WorkerRunStatus::Running => WorkerPhase::Running,
                            WorkerRunStatus::Done => WorkerPhase::Done,
                            WorkerRunStatus::Failed => WorkerPhase::Failed,
                        };
                        log.worker_status(
                            &w.id,
                            &w.role,
                            &w.model_name,
                            w.provider,
                            phase,
                            at,
                        );
                        if background {
                            log.in_background(&w.id);
                        }
                        // Live activity (pi workers only: `started_ms == 0` means unknown).
                        // Both calls are idempotent for repeated identical snapshots: a tool is
                        // keyed by its start time and a Thinking segment is never reopened.
                        if phase == WorkerPhase::Running && w.activity.started_ms > 0 {
                            match w.activity.phase {
                                WorkerWait::Tool => {
                                    let tid = format!("{}:{}", w.id, w.activity.tool_started_ms);
                                    let verb = if w.activity.tool.is_empty() {
                                        "tool"
                                    } else {
                                        w.activity.tool.as_str()
                                    };
                                    log.tool(&w.id, Some(tid.as_str()), verb, &w.activity.arg, at);
                                }
                                WorkerWait::Model => log.thinking(&w.id, true, at),
                                // (The worker's own split, from its snapshot, already excludes approval.)
                                WorkerWait::Starting | WorkerWait::Idle | WorkerWait::Approval => {}
                            }
                        }
                    }
                    if matches!(ev, AgentEvent::BackgroundWaveFinished { .. }) {
                        log.wave_finished(workers.iter().map(|w| w.id.as_str()), at);
                    }
                }
            }
            AgentEvent::StageError {
                session_id,
                node_id,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.stage_error(node_id, at);
                }
            }
            AgentEvent::StageFinished {
                session_id,
                node_id,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    log.stage_finished(node_id, at);
                }
            }
            AgentEvent::RunCompleted {
                session_id,
                cancelled,
                ..
            } => {
                if let Some(log) = self.logs.get_mut(session_id.as_str()) {
                    let end = if *cancelled {
                        RunEnd::Stopped
                    } else {
                        RunEnd::Completed
                    };
                    log.finish(end, at);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn approval_resolved(&mut self, sid: &str, at: Instant) {
        if let Some(log) = self.logs.get_mut(sid) {
            log.approval_end(at);
        }
    }

    pub(crate) fn forget(&mut self, sid: &str) {
        self.logs.remove(sid);
    }

    pub(crate) fn log(&self, sid: &str) -> Option<&ActivityLog> {
        self.logs.get(sid)
    }

    pub(crate) fn seek(&mut self, sid: &str, ms: Option<u32>) -> bool {
        let Some(log) = self.logs.get_mut(sid) else {
            return false;
        };
        if log.seek_ms == ms {
            return false;
        }
        log.seek_ms = ms;
        true
    }

    fn evict_oldest_finished_if_full(&mut self) {
        while self.logs.len() >= MAX_ACTIVITY_LOGS {
            let oldest_finished_key = self
                .logs
                .iter()
                .filter_map(|(k, log)| log.finished.map(|(t, _)| (t, k)))
                .min_by_key(|(t, _)| *t)
                .map(|(_, k)| k.clone());
            match oldest_finished_key {
                Some(key) => {
                    self.logs.remove(&key);
                }
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use crate::model::{
        ActiveWorkerSnapshot, AgentNode, AgentRoleKind, ApprovalRequest, EffortLevel,
        HandoffTrigger, ModelSpec, Provider, SandboxMode, TokenUsage,
    };
    use crate::ui::activity::{SegKind, ToolGlyph, TrackOutcome, TrackRole};

    fn t(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn lead_node(id: &str) -> AgentNode {
        AgentNode {
            id: id.into(),
            role: "Orchestrator".into(),
            kind: AgentRoleKind::Lead,
            model: ModelSpec::opus(),
            effort: EffortLevel::High,
            ultracode: false,
            sandbox: SandboxMode::MainWorkspace,
            min_workers: 1,
            max_workers: 1,
            trigger: HandoffTrigger::Entry,
            brief: String::new(),
            chat: false,
        }
    }

    fn worker_snap(id: &str, role: &str, status: WorkerRunStatus) -> ActiveWorkerSnapshot {
        ActiveWorkerSnapshot {
            task_id: None,
            waits_for: None,
            id: id.into(),
            index: 1,
            role: role.into(),
            model_name: "Claude Sonnet 5.5".into(),
            provider: Provider::Anthropic,
            effort_label: "High".into(),
            sandbox: "worktree".into(),
            task: "do work".into(),
            status,
            preview: String::new(),
            full_output: String::new(),
            tokens: TokenUsage::default(),
            duration_ms: 0,
            worktree_path: None,
            folder: None,
            changed_files: Vec::new(),
            expanded: false,
            activity: Default::default(),
        }
    }

    #[test]
    fn new_run_opens_the_timeline_once_and_respects_a_manual_close() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();
        assert!(!ctrl.open);
        let start = |stage_index| AgentEvent::StageStarted {
            session_id: "s-open".to_string(),
            stage_index,
            node: lead_node("lead-t1"),
        };
        ctrl.observe(&start(0), base);
        assert!(ctrl.open, "a new run opens the timeline");
        ctrl.open = false;
        ctrl.observe(&start(1), base);
        assert!(!ctrl.open, "a later stage of the same run does not reopen it");
    }

    #[test]
    fn delegated_worker_turn_events_are_ignored_by_the_timeline() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();
        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s-dw".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        let tracks_before = ctrl.log("s-dw").unwrap().tracks.len();
        let dw = crate::model::delegated_worker_id("lead-t1", 1, 0);
        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s-dw".into(),
                stage_index: 0,
                node: lead_node(&dw),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::TextDelta {
                session_id: "s-dw".into(),
                node_id: dw.clone(),
                delta: "x".into(),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::StageFinished {
                session_id: "s-dw".into(),
                stage_index: 0,
                node_id: dw,
                duration_ms: 1,
            },
            base,
        );
        let log = ctrl.log("s-dw").unwrap();
        assert_eq!(log.tracks.len(), tracks_before);
        assert!(!log.is_finished());
    }

    #[test]
    fn repeated_worker_tool_snapshots_do_not_duplicate_timeline_entries() {
        use crate::model::WorkerActivity;
        let base = Instant::now();
        let mut ctrl = ActivityController::new();
        let sid = "s2".to_string();
        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: sid.clone(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        let mk = |phase: WorkerWait, tool_started_ms: u64| {
            let mut w = worker_snap("w1", "Coder", WorkerRunStatus::Running);
            w.activity = WorkerActivity {
                phase,
                tool: "bash".into(),
                arg: "cargo test".into(),
                tool_started_ms,
                started_ms: 100,
                ..Default::default()
            };
            AgentEvent::WorkersUpdated {
                session_id: sid.clone(),
                workers: vec![w],
            }
        };
        ctrl.observe(&mk(WorkerWait::Tool, 500), t(base, 100));
        ctrl.observe(&mk(WorkerWait::Tool, 500), t(base, 200));
        ctrl.observe(&mk(WorkerWait::Tool, 500), t(base, 300));
        assert_eq!(ctrl.log(&sid).unwrap().tools.len(), 1);
        ctrl.observe(&mk(WorkerWait::Model, 500), t(base, 400));
        ctrl.observe(&mk(WorkerWait::Model, 500), t(base, 500));
        ctrl.observe(&mk(WorkerWait::Tool, 900), t(base, 600));
        let log = ctrl.log(&sid).unwrap();
        assert_eq!(log.tools.len(), 2);
        assert!(log.tools[0].end.is_some());
    }

    #[test]
    fn tool_ended_event_moves_the_lead_to_model_wait() {
        use crate::ui::activity::LeadWait;
        let base = Instant::now();
        let mut ctrl = ActivityController::new();
        let sid = "s3".to_string();
        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: sid.clone(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::ToolUpsert {
                session_id: sid.clone(),
                node_id: "lead-t1".into(),
                tool_id: "c1".into(),
                verb: "bash".into(),
                target: "cargo test".into(),
                preview: Vec::new(),
                auto_expand: false,
            },
            t(base, 100),
        );
        assert!(matches!(ctrl.log(&sid).unwrap().lead_wait(), Some(LeadWait::Tool(_))));
        ctrl.observe(
            &AgentEvent::ToolEnded {
                session_id: sid.clone(),
                node_id: "lead-t1".into(),
                tool_id: "c1".into(),
            },
            t(base, 5_100),
        );
        let log = ctrl.log(&sid).unwrap();
        assert!(log.lead_open_tool().is_none());
        assert!(matches!(log.lead_wait(), Some(LeadWait::Model(_))));
        assert_eq!(log.lead_time_split_ms(t(base, 6_100)), Some((1_100, 5_000, 0)));
    }

    #[test]
    fn full_run_with_lead_tools_two_workers_and_run_completed() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();
        let sid = "s1".to_string();

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: sid.clone(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::ToolUpsert {
                session_id: sid.clone(),
                node_id: "lead-t1".into(),
                tool_id: "call-1".into(),
                verb: "Read".into(),
                target: "src/main.rs".into(),
                preview: Vec::new(),
                auto_expand: false,
            },
            t(base, 200),
        );
        ctrl.observe(
            &AgentEvent::ToolUpsert {
                session_id: sid.clone(),
                node_id: "lead-t1".into(),
                tool_id: "call-1".into(),
                verb: "Read".into(),
                target: "src/main.rs (done)".into(),
                preview: Vec::new(),
                auto_expand: false,
            },
            t(base, 350),
        );
        ctrl.observe(
            &AgentEvent::WorkersUpdated {
                session_id: sid.clone(),
                workers: vec![
                    worker_snap("w1", "Coder", WorkerRunStatus::Queued),
                    worker_snap("w2", "Tester", WorkerRunStatus::Queued),
                ],
            },
            t(base, 500),
        );
        ctrl.observe(
            &AgentEvent::WorkersUpdated {
                session_id: sid.clone(),
                workers: vec![
                    worker_snap("w1", "Coder", WorkerRunStatus::Running),
                    worker_snap("w2", "Tester", WorkerRunStatus::Running),
                ],
            },
            t(base, 700),
        );
        ctrl.observe(
            &AgentEvent::WorkersUpdated {
                session_id: sid.clone(),
                workers: vec![
                    worker_snap("w1", "Coder", WorkerRunStatus::Done),
                    worker_snap("w2", "Tester", WorkerRunStatus::Done),
                ],
            },
            t(base, 1_500),
        );
        ctrl.observe(
            &AgentEvent::TextDelta {
                session_id: sid.clone(),
                node_id: "lead-t1".into(),
                delta: "All done.".into(),
            },
            t(base, 1_800),
        );
        ctrl.observe(
            &AgentEvent::StageFinished {
                session_id: sid.clone(),
                stage_index: 0,
                node_id: "lead-t1".into(),
                duration_ms: 2_000,
            },
            t(base, 2_000),
        );
        ctrl.observe(
            &AgentEvent::RunCompleted {
                session_id: sid.clone(),
                run_id: 0,
                cancelled: false,
                unconsumed_commands: Vec::new(),
            },
            t(base, 2_000),
        );

        let log = ctrl.log("s1").expect("log created");
        assert_eq!(log.tracks.len(), 3);
        assert_eq!(log.tracks[0].role, TrackRole::Lead);
        assert_eq!(log.tracks[1].role, TrackRole::Worker);
        assert_eq!(log.tracks[2].role, TrackRole::Worker);
        assert_eq!(log.tools.len(), 1);
        assert_eq!(log.tools[0].glyph, ToolGlyph::Read);
        assert_eq!(log.tools[0].target, "src/main.rs (done)");
        assert_eq!(log.tools[0].end, Some(t(base, 1_800)));
        assert_eq!(log.finished, Some((t(base, 2_000), RunEnd::Completed)));
        assert_eq!(log.total_ms(), 2_000);
    }

    #[test]
    fn stopped_run_closes_approval_and_marks_stopped() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();
        let sid = "s-stop".to_string();

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: sid.clone(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::ApprovalNeeded {
                session_id: sid.clone(),
                request: ApprovalRequest {
                    id: "req-1".into(),
                    title: "Run shell".into(),
                    command: "rm -rf build".into(),
                    dangerous: true,
                    origin: String::new(),
                },
            },
            t(base, 200),
        );
        ctrl.approval_resolved("s-stop", t(base, 400));
        ctrl.observe(
            &AgentEvent::RunCompleted {
                session_id: sid.clone(),
                run_id: 0,
                cancelled: true,
                unconsumed_commands: Vec::new(),
            },
            t(base, 500),
        );

        let log = ctrl.log("s-stop").unwrap();
        assert_eq!(log.finished, Some((t(base, 500), RunEnd::Stopped)));
        assert_eq!(log.tracks[0].outcome, TrackOutcome::Stopped);
        let approval_seg = log.tracks[0].segs.last().unwrap();
        assert_eq!(approval_seg.kind, SegKind::Approval);
        assert_eq!(approval_seg.end, Some(t(base, 400)));
    }

    #[test]
    fn records_background_session_events_independently() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();

        for sid in ["active-s", "bg-s"] {
            ctrl.observe(
                &AgentEvent::StageStarted {
                    session_id: sid.into(),
                    stage_index: 0,
                    node: lead_node("lead-t1"),
                },
                base,
            );
        }
        ctrl.observe(
            &AgentEvent::ToolActivity {
                session_id: "bg-s".into(),
                node_id: "lead-t1".into(),
                verb: "Shell".into(),
                target: "cargo test".into(),
                preview: Vec::new(),
            },
            t(base, 300),
        );

        assert_eq!(ctrl.log("active-s").unwrap().tools.len(), 0);
        assert_eq!(ctrl.log("bg-s").unwrap().tools.len(), 1);
    }

    #[test]
    fn forget_removes_log_and_late_run_completed_is_ignored() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        assert!(ctrl.log("s1").is_some());

        ctrl.forget("s1");
        assert!(ctrl.log("s1").is_none());

        ctrl.observe(
            &AgentEvent::RunCompleted {
                session_id: "s1".into(),
                run_id: 0,
                cancelled: false,
                unconsumed_commands: Vec::new(),
            },
            t(base, 500),
        );
        assert!(ctrl.log("s1").is_none());
    }

    #[test]
    fn second_run_replaces_finished_log() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::ToolActivity {
                session_id: "s1".into(),
                node_id: "lead-t1".into(),
                verb: "Read".into(),
                target: "old.rs".into(),
                preview: Vec::new(),
            },
            t(base, 100),
        );
        ctrl.observe(
            &AgentEvent::RunCompleted {
                session_id: "s1".into(),
                run_id: 0,
                cancelled: false,
                unconsumed_commands: Vec::new(),
            },
            t(base, 200),
        );
        assert_eq!(ctrl.log("s1").unwrap().tools.len(), 1);

        // New run replaces finished log
        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            t(base, 1_000),
        );
        let log = ctrl.log("s1").unwrap();
        assert!(!log.is_finished());
        assert_eq!(log.started_at, t(base, 1_000));
        assert!(log.tools.is_empty());
    }

    #[test]
    fn steer_rounds_append_on_same_lead_track() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::TextDelta {
                session_id: "s1".into(),
                node_id: "lead-t1".into(),
                delta: "turn 1".into(),
            },
            t(base, 200),
        );
        ctrl.observe(
            &AgentEvent::StageFinished {
                session_id: "s1".into(),
                stage_index: 0,
                node_id: "lead-t1".into(),
                duration_ms: 400,
            },
            t(base, 400),
        );

        // Steer follow-up round before RunCompleted
        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t2"),
            },
            t(base, 600),
        );
        ctrl.observe(
            &AgentEvent::TextDelta {
                session_id: "s1".into(),
                node_id: "lead-t2".into(),
                delta: "turn 2".into(),
            },
            t(base, 800),
        );

        let log = ctrl.log("s1").unwrap();
        assert_eq!(log.tracks.len(), 1);
        assert_eq!(log.tracks[0].segs.len(), 4);
    }

    #[test]
    fn stage_error_marks_track_failed_even_if_stage_finished_follows() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::StageError {
                session_id: "s1".into(),
                node_id: "lead-t1".into(),
                message: "boom".into(),
            },
            t(base, 300),
        );
        ctrl.observe(
            &AgentEvent::StageFinished {
                session_id: "s1".into(),
                stage_index: 0,
                node_id: "lead-t1".into(),
                duration_ms: 300,
            },
            t(base, 310),
        );

        let log = ctrl.log("s1").unwrap();
        assert_eq!(log.tracks[0].outcome, TrackOutcome::Failed);
    }

    #[test]
    fn event_after_finish_is_ignored() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        ctrl.observe(
            &AgentEvent::RunCompleted {
                session_id: "s1".into(),
                run_id: 0,
                cancelled: false,
                unconsumed_commands: Vec::new(),
            },
            t(base, 500),
        );
        ctrl.observe(
            &AgentEvent::ToolActivity {
                session_id: "s1".into(),
                node_id: "lead-t1".into(),
                verb: "Read".into(),
                target: "late.rs".into(),
                preview: Vec::new(),
            },
            t(base, 900),
        );
        ctrl.observe(
            &AgentEvent::TextDelta {
                session_id: "s1".into(),
                node_id: "lead-t1".into(),
                delta: "late".into(),
            },
            t(base, 950),
        );

        let log = ctrl.log("s1").unwrap();
        assert!(log.tools.is_empty());
        assert_eq!(log.total_ms(), 500);
    }

    #[test]
    fn evicts_oldest_finished_log_at_sixteen() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();

        // Create 16 sessions: s0..s14 finished at increasing times, s15 still running.
        for i in 0..MAX_ACTIVITY_LOGS {
            let sid = format!("s-{i}");
            ctrl.observe(
                &AgentEvent::StageStarted {
                    session_id: sid.clone(),
                    stage_index: 0,
                    node: lead_node("lead-t1"),
                },
                t(base, (i as u64) * 10),
            );
            if i < MAX_ACTIVITY_LOGS - 1 {
                ctrl.observe(
                    &AgentEvent::RunCompleted {
                        session_id: sid,
                        run_id: 0,
                        cancelled: false,
                        unconsumed_commands: Vec::new(),
                    },
                    t(base, (i as u64) * 10 + 5),
                );
            }
        }
        assert_eq!(ctrl.logs.len(), MAX_ACTIVITY_LOGS);

        // 17th session evicts s-0 (the oldest finished log) and keeps the running s-15.
        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s-16".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            t(base, 500),
        );
        assert_eq!(ctrl.logs.len(), MAX_ACTIVITY_LOGS);
        assert!(ctrl.log("s-0").is_none());
        assert!(ctrl.log("s-1").is_some());
        assert!(ctrl.log("s-15").is_some());
        assert!(ctrl.log("s-16").is_some());
    }

    #[test]
    fn seek_updates_and_clears_seek_ms() {
        let base = Instant::now();
        let mut ctrl = ActivityController::new();
        assert!(!ctrl.seek("missing", Some(100)));

        ctrl.observe(
            &AgentEvent::StageStarted {
                session_id: "s1".into(),
                stage_index: 0,
                node: lead_node("lead-t1"),
            },
            base,
        );
        assert!(ctrl.seek("s1", Some(250)));
        assert_eq!(ctrl.log("s1").unwrap().seek_ms, Some(250));
        assert!(!ctrl.seek("s1", Some(250)));
        assert!(ctrl.seek("s1", None));
        assert_eq!(ctrl.log("s1").unwrap().seek_ms, None);
    }

    #[test]
    fn workers_that_outlive_the_lead_stay_live_until_they_finish() {
        let (mut ctrl, base) = (ActivityController::new(), Instant::now());
        let wave = |a, b| vec![worker_snap("w1", "Coder", a), worker_snap("w2", "Tester", b)];
        use WorkerRunStatus::{Done, Queued, Running};
        let lead = || AgentEvent::StageStarted { session_id: "s1".into(), stage_index: 0, node: lead_node("lead") };
        let over = || AgentEvent::RunCompleted { session_id: "s1".into(), run_id: 0, cancelled: false, unconsumed_commands: Vec::new() };
        let moved = |workers| AgentEvent::BackgroundWaveUpdated { session_id: "s1".into(), wave_id: 1, workers };
        ctrl.observe(&lead(), base);
        ctrl.observe(&AgentEvent::BackgroundWaveStarted { session_id: "s1".into(), wave_id: 1, workers: wave(Queued, Queued) }, t(base, 100));
        ctrl.observe(&over(), t(base, 100));
        let outcomes = |c: &ActivityController| c.log("s1").unwrap().tracks.iter().map(|t| t.outcome).collect::<Vec<_>>();
        assert_eq!(outcomes(&ctrl), [TrackOutcome::Done, TrackOutcome::Running, TrackOutcome::Running]);
        ctrl.observe(&moved(wave(Running, Queued)), t(base, 200));
        let log = ctrl.log("s1").unwrap();
        assert!(!log.is_finished() && log.is_lead_over());
        assert_eq!((log.label_at(1, 200), log.label_at(2, 200)), ("Working", "Queued"));
        // A new message beside the live workers keeps their lanes and has its own clock.
        ctrl.observe(&lead(), t(base, 1_000));
        assert!(!ctrl.log("s1").unwrap().is_lead_over());
        assert_eq!(ctrl.log("s1").unwrap().run_started_at, t(base, 1_000));
        ctrl.observe(&over(), t(base, 2_000));
        ctrl.observe(&moved(wave(Done, Running)), t(base, 3_000));
        ctrl.observe(
            &AgentEvent::BackgroundWaveFinished { session_id: "s1".into(), wave_id: 1, cancelled: false, workers: wave(Done, Done), synthesis: None },
            t(base, 5_000),
        );
        let log = ctrl.log("s1").unwrap();
        assert_eq!(outcomes(&ctrl), [TrackOutcome::Done; 3]);
        assert_eq!(log.finished, Some((t(base, 5_000), RunEnd::Completed)));
        assert_eq!(log.track_elapsed_ms_at(1, 5_000), 2_800);
    }
}
