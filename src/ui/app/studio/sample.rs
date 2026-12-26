//! A made-up chat with a bit of everything, for judging a theme. It is always the same, is never
//! saved and starts nothing. It takes the place of the open session only while a frame is drawn, so
//! nothing that acts on a session can ever reach it.

use std::time::{Duration, Instant};

use gpui_kit::Context;

use super::{MuApp, Studio};
use crate::model::{
    ActiveWorkerSnapshot, AgentNode, AgentRoleKind, ChecklistItem, ChecklistStatus, EffortLevel, FlightEntry, ModelSpec, Provider, Session, TokenUsage,
    ToolCallEntry, WorkerActivity, WorkerRunStatus, split_markdown_code_blocks,
};
use crate::ui::app::{PendingQuestion, QuestionPromptItem};

const ID: &str = "theme-studio-sample";

/// What stands above the message box. All at once would leave no room for the messages.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Dock {
    #[default]
    Messages,
    Workers,
    Question,
    Steps,
}

impl Dock {
    pub(super) const ALL: [(Self, &'static str); 4] =
        [(Self::Messages, "Messages"), (Self::Workers, "Workers"), (Self::Question, "Question"), (Self::Steps, "Checklist")];
}

pub(super) struct Sample {
    session: Session,
    pub(super) dock: Dock,
    /// The one on screen, to bring a newly chosen one into view.
    drawn: Dock,
    workers: Vec<ActiveWorkerSnapshot>,
    steps: Vec<ChecklistItem>,
    question: Option<PendingQuestion>,
    /// The index of the real session while the sample is in its place.
    away: Option<usize>,
    /// When the answer started to be written again.
    typing: Option<Instant>,
}

const ANSWER: &str = "## Refunds now arrive on the same day\n\nThe job waited for the nightly run. It starts **right after approval** now, and a refund that fails is tried again *three times*. See `src/refunds/queue.ts` and [the notes](https://example.com).\n\n- Approved refunds go straight into the queue\n- A failed one shows its reason\n- Totals are checked before anything is sent\n\n```ts\n// Starts as soon as a refund is approved\nexport async function enqueue(refund: Refund, tries = 3) {\n  const total = refund.lines.reduce((sum, l) => sum + l.amount, 0);\n  if (total !== refund.total) throw new Error(\"Totals differ\");\n  return queue.add(\"refund\", { id: refund.id, tries });\n}\n```\n\n| Step | Before | Now |\n| --- | --- | --- |\n| Approval | 1 min | 1 min |\n| Payout | 14 h | 40 s |\n\n> Older refunds keep their dates.\n\n```mu_map\n{\"title\":\"How a refund works\",\"steps\":[{\"name\":\"POST /refunds\",\"kind\":\"route\",\"does\":\"Support opens the refund.\",\"to\":[2]},{\"name\":\"enqueue\",\"kind\":\"function\",\"does\":\"Checks the totals.\",\"to\":[3,4]},{\"name\":\"refunds\",\"kind\":\"table\",\"does\":\"Keeps every refund.\"},{\"name\":\"payout\",\"kind\":\"job\",\"does\":\"Sends the money.\"}]}\n```\n";

const LAST: &str = "I am checking the last case now: a refund in another currency. The rate of the purchase day is used, not the one of today, so the customer gets back exactly what was paid. Two tests cover it, and both pass.";

fn turn(id: &str, body: &str, tools: Vec<ToolCallEntry>, streaming: bool) -> FlightEntry {
    FlightEntry::AgentTurn {
        id: format!("{ID}-{id}"),
        role: "Lead".into(),
        kind: AgentRoleKind::Lead,
        model: ModelSpec::opus(),
        effort: EffortLevel::Medium,
        ultracode: false,
        worker_badge: None,
        body: body.into(),
        duration_label: if streaming { "live".into() } else { "24s".into() },
        tokens: TokenUsage { input_tokens: 18_400, output_tokens: 920, ..TokenUsage::default() },
        tokens_per_sec: None,
        tools,
        streaming,
        thinking: false,
        thinking_ms: 3200,
        thinking_started_at: None,
        thought_text: "The payout is slow because the job only runs at night. Starting it on approval is the smaller change.".into(),
        details_expanded: false,
        parsed_segments: split_markdown_code_blocks(body),
        parsed_body_len: body.len(),
    }
}

fn tool(id: usize, verb: &str, target: &str, (added, removed): (usize, usize), lines: &[&str]) -> ToolCallEntry {
    ToolCallEntry {
        id: format!("{ID}-tool-{id}"),
        verb: verb.into(),
        target: target.into(),
        added,
        removed,
        lines: lines.iter().map(|l| l.to_string()).collect(),
        expanded: id == 1,
    }
}

fn worker(index: usize, role: &str, task: &str, status: WorkerRunStatus) -> ActiveWorkerSnapshot {
    ActiveWorkerSnapshot {
        id: format!("{ID}-worker-{index}"),
        index,
        role: role.into(),
        model_name: "Sonnet 5.6".into(),
        provider: Provider::Anthropic,
        effort_label: "Medium".into(),
        sandbox: "Own folder".into(),
        task: task.into(),
        status,
        preview: String::new(),
        full_output: String::new(),
        tokens: TokenUsage::default(),
        duration_ms: 48_000,
        worktree_path: None,
        folder: None,
        changed_files: vec![],
        expanded: false,
        activity: WorkerActivity::default(),
        task_id: None,
        waits_for: None,
    }
}

impl Sample {
    pub(super) fn new() -> Self {
        let mut s = Session::new_blank("C:/Projects/shop".into(), "main".into(), AgentNode::default_chain(), 1);
        s.id = ID.into();
        s.title = "Faster refunds".into();
        s.entries = vec![
            FlightEntry::Prompt {
                id: format!("{ID}-p1"),
                text: "Refunds take until the next day. Can they arrive sooner?".into(),
                timestamp: chrono::Local::now(),
                checkpoint: None,
                badge: None,
            },
            turn(
                "a1",
                ANSWER,
                vec![
                    tool(0, "Read", "src/refunds/queue.ts", (0, 0), &[]),
                    tool(1, "Edit", "src/refunds/queue.ts", (6, 2), &["- await nightly.add(refund);", "+ await enqueue(refund);"]),
                    tool(2, "Bash", "npm test", (0, 0), &["12 passed"]),
                ],
                false,
            ),
            FlightEntry::SystemNote { text: "The connection was lost for a moment. Trying again.".into(), is_error: true },
            FlightEntry::Prompt { id: format!("{ID}-p2"), text: "And in another currency?".into(), timestamp: chrono::Local::now(), checkpoint: None, badge: None },
            turn("a2", LAST, vec![], false),
            FlightEntry::SystemNote { text: "Checkpoint saved.".into(), is_error: false },
        ];
        let steps = [("Start on approval", ChecklistStatus::Done), ("Try again on failure", ChecklistStatus::InProgress), ("Tell support", ChecklistStatus::Pending)]
            .map(|(title, status)| ChecklistItem { title: title.into(), status })
            .to_vec();
        let workers = vec![
            worker(1, "Worker", "Write the tests for refunds", WorkerRunStatus::Running),
            worker(2, "Reviewer", "Check the totals", WorkerRunStatus::Done),
            worker(3, "Worker", "Update the help page", WorkerRunStatus::Failed),
        ];
        let question = PendingQuestion {
            id: format!("{ID}-q"),
            asked_at: Instant::now(),
            items: vec![QuestionPromptItem {
                question: "Which refunds should start at once?".into(),
                header: "Refunds".into(),
                options: vec!["All of them".into(), "Up to 100 €".into()],
                pictures: vec![],
                descriptions: vec!["Every approved refund".into(), "Larger ones wait for a second look".into()],
                recommended: Some(0),
                multi_select: false,
                selected: vec![0],
                custom_answer: String::new(),
            }],
            active_idx: 0,
            reply: None,
            secret: None,
        };
        Self { session: s, dock: Dock::default(), drawn: Dock::default(), workers, steps, question: Some(question), away: None, typing: None }
    }

    /// The last answer as far as it is written now. Returns whether more is to come.
    fn write_on(&mut self) -> bool {
        let Some(start) = self.typing else { return false };
        let words: Vec<&str> = LAST.split_inclusive(' ').collect();
        let n = (start.elapsed().as_millis() / 90) as usize;
        let done = n >= words.len();
        let text: String = words[..n.min(words.len())].concat();
        self.session.entries[4] = turn("a2", &text, vec![], !done);
        if done {
            self.typing = None;
        }
        !done
    }
}

impl MuApp {
    pub(super) fn toggle_sample(&mut self, cx: &mut Context<Self>) {
        // The review would cover it.
        self.close_changes_review(cx);
        self.studio(cx, |s: &mut Studio| {
            s.sample = if s.sample.is_some() { None } else { Some(Sample::new()) };
        });
        if self.studio.as_ref().is_some_and(|s| s.sample.is_none()) {
            self.pending_scroll_bottom = true;
        }
    }

    /// Writes the last answer once more, word by word.
    pub(super) fn play_sample(&mut self, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            let sample = s.sample.get_or_insert_with(Sample::new);
            sample.typing = Some(Instant::now());
        });
        self.pending_scroll_bottom = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(90)).await;
                let more = this.update(cx, |this, cx| {
                    let more = this.studio.as_mut().and_then(|s| s.sample.as_mut()).is_some_and(Sample::write_on);
                    cx.notify();
                    more
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Puts the sample in the place of the open session. Every call needs its `sample_out`.
    pub(in crate::ui::app) fn sample_in(&mut self) {
        let Some(sample) = self.studio.as_mut().and_then(|s| s.sample.as_mut()) else { return };
        if sample.away.is_some() {
            return;
        }
        // The list of steps is the last thing in the chat: out of view if the chat is scrolled up.
        if std::mem::replace(&mut sample.drawn, sample.dock) != sample.dock {
            self.pending_scroll_bottom = true;
        }
        let only = |d: Dock| sample.dock == d;
        sample.session.active_workers = if only(Dock::Workers) { sample.workers.clone() } else { vec![] };
        sample.session.checklist = if only(Dock::Steps) { sample.steps.clone() } else { vec![] };
        let asks = only(Dock::Question);
        sample.away = Some(self.active_session_idx);
        self.active_session_idx = usize::MAX;
        std::mem::swap(&mut self.draft_session, &mut sample.session);
        if asks && let Some(q) = sample.question.take() {
            self.pending_questions.insert(ID.into(), q);
        }
    }

    pub(in crate::ui::app) fn sample_out(&mut self) {
        let Some(sample) = self.studio.as_mut().and_then(|s| s.sample.as_mut()) else { return };
        let Some(idx) = sample.away.take() else { return };
        self.active_session_idx = idx;
        std::mem::swap(&mut self.draft_session, &mut sample.session);
        if let Some(q) = self.pending_questions.remove(ID) {
            sample.question = Some(q);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_shows_every_kind_of_part_and_no_real_one() {
        let s = Sample::new();
        let segments: usize = s.session.entries.iter().filter_map(|e| if let FlightEntry::AgentTurn { parsed_segments, .. } = e { Some(parsed_segments.len()) } else { None }).sum();
        assert!(segments >= 4);
        assert!(s.session.entries.iter().any(|e| matches!(e, FlightEntry::SystemNote { is_error: true, .. })));
        assert!(s.question.is_some() && !s.steps.is_empty() && s.workers.len() == 3);
        assert!(!std::path::Path::new(&s.session.working_dir).exists());
    }

    #[test]
    fn the_last_answer_ends_where_it_was() {
        let mut s = Sample::new();
        s.typing = Instant::now().checked_sub(Duration::from_secs(60));
        assert!(!s.write_on());
        let FlightEntry::AgentTurn { body, streaming, .. } = &s.session.entries[4] else { panic!() };
        assert!(body == LAST && !streaming);
    }
}
