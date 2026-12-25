use std::collections::BTreeSet;

use crate::model::{ModelSpec, Provider};

pub const STREAM_CHUNK_STANDARD_MS: u64 = 160;
pub const STREAM_CHUNK_REDUCED_MS: u64 = 240;
pub const STREAM_CHUNK_INSTANT_MS: u64 = 55;
pub const SIMULATED_TEST_COMMAND: &str = "cargo test webhook_retry";

#[allow(unused_imports)]
pub use crate::ui::transcript_nav::{
    AUTO_FOLLOW_THRESHOLD_PX, interpolate_scroll_y, is_near_bottom, should_animate_scroll,
    should_auto_follow,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationPhase {
    NotStarted,
    StreamingIntro,
    PausedIntro,
    AwaitingApproval,
    StreamingOutcome,
    PausedOutcome,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Pending,
    Approved,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationTickOutcome {
    Ignored,
    Advanced,
    ReachedApproval,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Removed,
    Added,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffLine {
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub kind: DiffLineKind,
    pub text: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: &'static str,
    pub lines: &'static [DiffLine],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineDiff {
    pub file_path: &'static str,
    pub added_count: usize,
    pub removed_count: usize,
    pub hunks: &'static [DiffHunk],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeSample {
    pub id: &'static str,
    pub language: &'static str,
    pub file_path: &'static str,
    pub code: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationTurn {
    pub id: &'static str,
    pub role: ConversationRole,
    pub author: String,
    pub provider: Option<Provider>,
    pub timestamp: &'static str,
    pub summary: &'static str,
    pub body_markdown: String,
    pub code_sample: Option<CodeSample>,
    pub inline_diff: Option<InlineDiff>,
    pub default_folded: bool,
}

pub const WEBHOOK_RETRY_CODE_ID: &str = "code-webhook-retry-rs";

pub const WEBHOOK_RETRY_RUST_CODE: &str = r#"use std::time::Duration;

pub const MAX_ATTEMPTS: u8 = 3; // 1 initial try + 2 backoffs
const BACKOFF_SCHEDULE_MS: [u64; 2] = [200, 600];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryOutcome {
    pub status: u16,
    pub attempt: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryError {
    Rejected { status: u16, attempt: u8 },
    Exhausted { attempts: u8, last_status: Option<u16>, elapsed_ms: u64 },
}

pub struct WebhookRetryPolicy {
    pub max_attempts: u8,
    pub backoffs: [Duration; 2],
}

impl Default for WebhookRetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: MAX_ATTEMPTS,
            backoffs: BACKOFF_SCHEDULE_MS.map(Duration::from_millis),
        }
    }
}

impl WebhookRetryPolicy {
    pub fn is_retryable(status: u16) -> bool {
        status == 429 || (500..=599).contains(&status)
    }

    pub fn next_backoff(&self, attempt_index: u8) -> Option<Duration> {
        self.backoffs.get(usize::from(attempt_index)).copied()
    }

    pub async fn send_with_retry<F, Fut>(&self, mut deliver: F) -> Result<DeliveryOutcome, RetryError>
    where
        F: FnMut(u8) -> Fut,
        Fut: std::future::Future<Output = Result<u16, u16>>,
    {
        let mut last_status = None;
        let mut elapsed_ms = 0u64;

        for attempt in 1..=self.max_attempts {
            match deliver(attempt).await {
                Ok(status) if (200..300).contains(&status) => {
                    return Ok(DeliveryOutcome { status, attempt });
                }
                Ok(status) | Err(status) => {
                    last_status = Some(status);
                    if !Self::is_retryable(status) {
                        return Err(RetryError::Rejected { status, attempt });
                    }
                    if let Some(delay) = self.next_backoff(attempt.saturating_sub(1)) {
                        elapsed_ms += delay.as_millis() as u64;
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        }

        Err(RetryError::Exhausted {
            attempts: self.max_attempts,
            last_status,
            elapsed_ms,
        })
    }
}"#;

pub const WEBHOOK_DIFF_HUNK_1_LINES: &[DiffLine] = &[
    DiffLine {
        old_line: Some(18),
        new_line: Some(18),
        kind: DiffLineKind::Context,
        text: "pub struct WebhookRetryPolicy {",
    },
    DiffLine {
        old_line: Some(19),
        new_line: None,
        kind: DiffLineKind::Removed,
        text: "    pub max_attempts: Option<u8>, // unbounded when None",
    },
    DiffLine {
        old_line: None,
        new_line: Some(19),
        kind: DiffLineKind::Added,
        text: "    pub max_attempts: u8,",
    },
    DiffLine {
        old_line: Some(20),
        new_line: Some(20),
        kind: DiffLineKind::Context,
        text: "    pub backoffs: [Duration; 2],",
    },
    DiffLine {
        old_line: Some(21),
        new_line: Some(21),
        kind: DiffLineKind::Context,
        text: "}",
    },
];

pub const WEBHOOK_DIFF_HUNK_2_LINES: &[DiffLine] = &[
    DiffLine {
        old_line: Some(67),
        new_line: None,
        kind: DiffLineKind::Removed,
        text: "        Err(RetryError::Timeout)",
    },
    DiffLine {
        old_line: None,
        new_line: Some(67),
        kind: DiffLineKind::Added,
        text: "        Err(RetryError::Exhausted {",
    },
    DiffLine {
        old_line: None,
        new_line: Some(68),
        kind: DiffLineKind::Added,
        text: "            attempts: self.max_attempts,",
    },
    DiffLine {
        old_line: None,
        new_line: Some(69),
        kind: DiffLineKind::Added,
        text: "            last_status,",
    },
    DiffLine {
        old_line: None,
        new_line: Some(70),
        kind: DiffLineKind::Added,
        text: "            elapsed_ms,",
    },
    DiffLine {
        old_line: None,
        new_line: Some(71),
        kind: DiffLineKind::Added,
        text: "        })",
    },
    DiffLine {
        old_line: Some(68),
        new_line: Some(72),
        kind: DiffLineKind::Context,
        text: "    }",
    },
];

pub const WEBHOOK_DIFF_HUNKS: &[DiffHunk] = &[
    DiffHunk {
        header: "@@ -18,4 +18,4 @@",
        lines: WEBHOOK_DIFF_HUNK_1_LINES,
    },
    DiffHunk {
        header: "@@ -67,2 +67,6 @@ pub async fn send_with_retry",
        lines: WEBHOOK_DIFF_HUNK_2_LINES,
    },
];

pub const WEBHOOK_INLINE_DIFF: InlineDiff = InlineDiff {
    file_path: "src/webhook/retry.rs",
    added_count: 6,
    removed_count: 2,
    hunks: WEBHOOK_DIFF_HUNKS,
};

pub const INTRO_STREAM_CHUNKS: &[&str] = &[
    "### Edge-case walkthrough\n\n",
    "I double-checked `WebhookRetryPolicy::send_with_retry` against the retry budget:\n\n",
    "- **3 total attempts (`MAX_ATTEMPTS = 3`, 2 waits):** attempt 1 runs immediately; retries on `429` and `5xx` wait `200ms` before attempt 2 and `600ms` before attempt 3 before returning `RetryError::Exhausted`.\n",
    "- **Non-retryable 4xx payloads:** statuses like `400` or `401` exit on attempt 1 with `RetryError::Rejected { status, attempt }`, avoiding wasted retries.\n",
    "- **Actionable exhaustion reporting:** `RetryError::Exhausted` preserves `attempts: 3`, `last_status`, and accumulated backoff `elapsed_ms` (`800ms` across the 2 waits) so callers can separate upstream `503`/`429` outages from bad signatures.\n\n",
    "Before I wrap up, I want to run the targeted retry suite (`cargo test webhook_retry`) to verify all four cases locally.",
];

pub const APPROVED_OUTCOME_CHUNKS: &[&str] = &[
    "### Simulated test run passed\n\n",
    "Executed local preview of `cargo test webhook_retry` (simulated — no shell command was run):\n\n",
    "- `webhook_retry::caps_at_three_total_attempts_with_two_backoffs` — **ok**\n",
    "- `webhook_retry::stops_immediately_on_400_bad_payload` — **ok**\n",
    "- `webhook_retry::retries_429_and_503_then_succeeds_on_attempt_3` — **ok**\n",
    "- `webhook_retry::exhausted_error_includes_last_status_and_elapsed_ms` — **ok**\n\n",
    "Result: `4 passed; 0 failed` in `0.04s`. The retry cap and `RetryError::Exhausted` formatting are ready for review.",
];

pub const DENIED_OUTCOME_CHUNKS: &[&str] = &[
    "### Command skipped\n\n",
    "Understood — I did not run `cargo test webhook_retry` (simulated local decision).\n\n",
    "- The proposed `WebhookRetryPolicy` implementation and inline diff remain intact above for manual inspection.\n",
    "- No real command is wired to this playground demo; use **Replay** in the toolbar (or the card button above) and choose **Approve** to preview the simulated 4-test results instead.\n",
];

#[derive(Debug, Clone)]
pub struct ConversationState {
    pub lead_model: ModelSpec,
    pub turns: Vec<ConversationTurn>,
    pub folded_turn_ids: BTreeSet<String>,
    pub folded_code_ids: BTreeSet<String>,
    pub copied_code_id: Option<String>,
    pub copy_feedback_gen: u64,
    pub phase: ConversationPhase,
    pub stream_gen: u64,
    pub scroll_anim_gen: u64,
    pub intro_chunks_revealed: usize,
    pub decision: ApprovalDecision,
    pub outcome_chunks_revealed: usize,
    pub auto_follow_enabled: bool,
}

impl ConversationState {
    pub fn new(selected_model: &ModelSpec) -> Self {
        let turns = build_seed_turns(selected_model);
        let folded_turn_ids = turns
            .iter()
            .filter(|t| t.default_folded)
            .map(|t| t.id.to_string())
            .collect();
        Self {
            lead_model: selected_model.clone(),
            turns,
            folded_turn_ids,
            folded_code_ids: BTreeSet::new(),
            copied_code_id: None,
            copy_feedback_gen: 0,
            phase: ConversationPhase::NotStarted,
            stream_gen: 0,
            scroll_anim_gen: 0,
            intro_chunks_revealed: 0,
            decision: ApprovalDecision::Pending,
            outcome_chunks_revealed: 0,
            auto_follow_enabled: true,
        }
    }

    pub fn sync_idle_model(&mut self, selected_model: &ModelSpec) {
        if self.phase == ConversationPhase::NotStarted {
            self.lead_model = selected_model.clone();
            self.sync_assistant_authors(selected_model);
        }
    }

    fn sync_assistant_authors(&mut self, model: &ModelSpec) {
        for turn in &mut self.turns {
            if turn.role == ConversationRole::Assistant {
                turn.author = model.display_name.clone();
                turn.provider = Some(model.provider);
            }
        }
    }

    /// Starts streaming automatically on first visit to the Conversation tab.
    /// If the user paused or already finished, preserves their exact position.
    pub fn on_enter_tab(&mut self, selected_model: &ModelSpec) -> Option<u64> {
        if self.phase == ConversationPhase::NotStarted {
            self.lead_model = selected_model.clone();
            self.sync_assistant_authors(selected_model);
            self.phase = ConversationPhase::StreamingIntro;
            self.intro_chunks_revealed = 1;
            self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
            return Some(self.stream_gen);
        }
        None
    }

    /// Pauses active streaming when switching away from the Conversation tab
    /// and invalidates any in-flight stream or scroll animation timers.
    pub fn on_leave_tab(&mut self) {
        match self.phase {
            ConversationPhase::StreamingIntro => {
                self.phase = ConversationPhase::PausedIntro;
                self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
            }
            ConversationPhase::StreamingOutcome => {
                self.phase = ConversationPhase::PausedOutcome;
                self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
            }
            _ => {}
        }
        self.scroll_anim_gen = self.scroll_anim_gen.wrapping_add(1).max(1);
    }

    pub fn is_streaming(&self) -> bool {
        matches!(
            self.phase,
            ConversationPhase::StreamingIntro | ConversationPhase::StreamingOutcome
        )
    }

    pub fn is_paused(&self) -> bool {
        matches!(
            self.phase,
            ConversationPhase::PausedIntro | ConversationPhase::PausedOutcome
        )
    }

    pub fn can_toggle_pause(&self) -> bool {
        self.is_streaming() || self.is_paused()
    }

    pub fn has_pending_decision(&self) -> bool {
        self.phase == ConversationPhase::AwaitingApproval
            && self.decision == ApprovalDecision::Pending
    }

    pub fn show_approval_card(&self) -> bool {
        matches!(
            self.phase,
            ConversationPhase::AwaitingApproval
                | ConversationPhase::StreamingOutcome
                | ConversationPhase::PausedOutcome
                | ConversationPhase::Completed
        )
    }

    pub fn toggle_play_pause(&mut self) -> Option<u64> {
        match self.phase {
            ConversationPhase::StreamingIntro => {
                self.phase = ConversationPhase::PausedIntro;
                self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
                None
            }
            ConversationPhase::PausedIntro => {
                self.phase = ConversationPhase::StreamingIntro;
                self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
                Some(self.stream_gen)
            }
            ConversationPhase::StreamingOutcome => {
                self.phase = ConversationPhase::PausedOutcome;
                self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
                None
            }
            ConversationPhase::PausedOutcome => {
                self.phase = ConversationPhase::StreamingOutcome;
                self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
                Some(self.stream_gen)
            }
            ConversationPhase::NotStarted => {
                self.phase = ConversationPhase::StreamingIntro;
                self.intro_chunks_revealed = 1;
                self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
                Some(self.stream_gen)
            }
            ConversationPhase::AwaitingApproval | ConversationPhase::Completed => None,
        }
    }

    pub fn replay(&mut self, selected_model: &ModelSpec) -> u64 {
        self.lead_model = selected_model.clone();
        self.sync_assistant_authors(selected_model);
        self.phase = ConversationPhase::StreamingIntro;
        self.intro_chunks_revealed = 1;
        self.decision = ApprovalDecision::Pending;
        self.outcome_chunks_revealed = 0;
        self.copied_code_id = None;
        self.auto_follow_enabled = true;
        self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
        self.scroll_anim_gen = self.scroll_anim_gen.wrapping_add(1).max(1);
        self.stream_gen
    }

    pub fn tick(&mut self, tick_gen: u64, discrete_fast: bool) -> ConversationTickOutcome {
        if tick_gen != self.stream_gen {
            return ConversationTickOutcome::Ignored;
        }
        let step = if discrete_fast { 2 } else { 1 };
        match self.phase {
            ConversationPhase::StreamingIntro => {
                self.intro_chunks_revealed =
                    (self.intro_chunks_revealed + step).min(INTRO_STREAM_CHUNKS.len());
                if self.intro_chunks_revealed >= INTRO_STREAM_CHUNKS.len() {
                    self.phase = ConversationPhase::AwaitingApproval;
                    self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
                    ConversationTickOutcome::ReachedApproval
                } else {
                    ConversationTickOutcome::Advanced
                }
            }
            ConversationPhase::StreamingOutcome => {
                let total = self.active_outcome_chunks().len();
                self.outcome_chunks_revealed = (self.outcome_chunks_revealed + step).min(total);
                if self.outcome_chunks_revealed >= total {
                    self.phase = ConversationPhase::Completed;
                    self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
                    ConversationTickOutcome::Completed
                } else {
                    ConversationTickOutcome::Advanced
                }
            }
            _ => ConversationTickOutcome::Ignored,
        }
    }

    pub fn approve_command(&mut self) -> Option<u64> {
        if !self.has_pending_decision() {
            return None;
        }
        self.decision = ApprovalDecision::Approved;
        self.phase = ConversationPhase::StreamingOutcome;
        self.outcome_chunks_revealed = 1;
        self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
        Some(self.stream_gen)
    }

    pub fn deny_command(&mut self) -> Option<u64> {
        if !self.has_pending_decision() {
            return None;
        }
        self.decision = ApprovalDecision::Denied;
        self.phase = ConversationPhase::StreamingOutcome;
        self.outcome_chunks_revealed = 1;
        self.stream_gen = self.stream_gen.wrapping_add(1).max(1);
        Some(self.stream_gen)
    }

    pub fn active_outcome_chunks(&self) -> &'static [&'static str] {
        match self.decision {
            ApprovalDecision::Approved => APPROVED_OUTCOME_CHUNKS,
            ApprovalDecision::Denied => DENIED_OUTCOME_CHUNKS,
            ApprovalDecision::Pending => &[],
        }
    }

    pub fn intro_markdown_visible(&self) -> String {
        let count = self.intro_chunks_revealed.min(INTRO_STREAM_CHUNKS.len());
        INTRO_STREAM_CHUNKS[..count].concat()
    }

    pub fn outcome_markdown_visible(&self) -> String {
        let chunks = self.active_outcome_chunks();
        let count = self.outcome_chunks_revealed.min(chunks.len());
        chunks[..count].concat()
    }

    pub fn toggle_turn_folded(&mut self, turn_id: &str) -> bool {
        if self.folded_turn_ids.contains(turn_id) {
            self.folded_turn_ids.remove(turn_id);
            false
        } else {
            self.folded_turn_ids.insert(turn_id.to_string());
            true
        }
    }

    pub fn is_turn_folded(&self, turn_id: &str) -> bool {
        self.folded_turn_ids.contains(turn_id)
    }

    #[allow(dead_code)]
    pub fn folded_turn_count(&self) -> usize {
        self.folded_turn_ids.len()
    }

    pub fn expand_older_turns(&mut self) {
        for turn in &self.turns {
            if turn.default_folded {
                self.folded_turn_ids.remove(turn.id);
            }
        }
    }

    pub fn toggle_code_folded(&mut self, code_id: &str) -> bool {
        if self.folded_code_ids.contains(code_id) {
            self.folded_code_ids.remove(code_id);
            false
        } else {
            self.folded_code_ids.insert(code_id.to_string());
            true
        }
    }

    pub fn is_code_folded(&self, code_id: &str) -> bool {
        self.folded_code_ids.contains(code_id)
    }

    /// Returns the entire plain source code for a code block, even when collapsed.
    pub fn code_plain_text(&self, code_id: &str) -> Option<&'static str> {
        self.turns
            .iter()
            .filter_map(|t| t.code_sample)
            .find(|sample| sample.id == code_id)
            .map(|sample| sample.code)
    }

    pub fn mark_code_copied(&mut self, code_id: &str) -> u64 {
        self.copied_code_id = Some(code_id.to_string());
        self.copy_feedback_gen = self.copy_feedback_gen.wrapping_add(1).max(1);
        self.copy_feedback_gen
    }

    pub fn clear_code_copied(&mut self, copy_gen: u64) -> bool {
        if copy_gen != self.copy_feedback_gen {
            return false;
        }
        self.copied_code_id = None;
        true
    }

    pub fn next_scroll_anim_gen(&mut self) -> u64 {
        self.scroll_anim_gen = self.scroll_anim_gen.wrapping_add(1).max(1);
        self.scroll_anim_gen
    }

    pub fn status_label(&self) -> &'static str {
        match self.phase {
            ConversationPhase::NotStarted => "Ready",
            ConversationPhase::StreamingIntro => "Streaming",
            ConversationPhase::PausedIntro | ConversationPhase::PausedOutcome => "Paused",
            ConversationPhase::AwaitingApproval => "Decision pending",
            ConversationPhase::StreamingOutcome => match self.decision {
                ApprovalDecision::Approved => "Simulating tests",
                ApprovalDecision::Denied => "Acknowledging",
                ApprovalDecision::Pending => "Streaming",
            },
            ConversationPhase::Completed => match self.decision {
                ApprovalDecision::Approved => "Approved (simulated)",
                ApprovalDecision::Denied => "Denied (simulated)",
                ApprovalDecision::Pending => "Complete",
            },
        }
    }

    #[allow(dead_code)]
    pub fn reset(&mut self, selected_model: &ModelSpec) {
        let next_stream_gen = self.stream_gen.wrapping_add(1).max(1);
        let next_scroll_gen = self.scroll_anim_gen.wrapping_add(1).max(1);
        let next_copy_gen = self.copy_feedback_gen.wrapping_add(1).max(1);
        *self = Self::new(selected_model);
        self.stream_gen = next_stream_gen;
        self.scroll_anim_gen = next_scroll_gen;
        self.copy_feedback_gen = next_copy_gen;
    }
}

fn build_seed_turns(lead_model: &ModelSpec) -> Vec<ConversationTurn> {
    let lead_name = lead_model.display_name.clone();
    let lead_provider = Some(lead_model.provider);
    vec![
        ConversationTurn {
            id: "turn-1-user",
            role: ConversationRole::User,
            author: "You".into(),
            provider: None,
            timestamp: "10:12",
            summary: "Requested retry cap on webhook worker + clear timeout error",
            body_markdown: "Add a retry cap to the webhook worker and return a clear timeout message when attempts run out.".into(),
            code_sample: None,
            inline_diff: None,
            default_folded: true,
        },
        ConversationTurn {
            id: "turn-2-assistant",
            role: ConversationRole::Assistant,
            author: lead_name.clone(),
            provider: lead_provider,
            timestamp: "10:13",
            summary: "Found unbounded retry loop in src/webhook/retry.rs & generic Timeout error",
            body_markdown: "I inspected `src/webhook/retry.rs`. Right now `max_attempts` defaults to `None` (unbounded retries on `5xx`), and exhausted deliveries collapse into `RetryError::Timeout` without reporting the last HTTP status or accumulated backoff time.".into(),
            code_sample: None,
            inline_diff: None,
            default_folded: true,
        },
        ConversationTurn {
            id: "turn-3-user",
            role: ConversationRole::User,
            author: "You".into(),
            provider: None,
            timestamp: "10:14",
            summary: "Confirmed 3 total attempts (2 waits: 200ms, 600ms) and fail-fast on 4xx",
            body_markdown: "Cap it at **3 total attempts** (`MAX_ATTEMPTS = 3`, 2 waits: `200ms`, then `600ms`). Retry `429` and `5xx` only, keep other `4xx` responses non-retryable, and include `last_status` plus accumulated backoff (`elapsed_ms`) on `RetryError::Exhausted`.".into(),
            code_sample: None,
            inline_diff: None,
            default_folded: true,
        },
        ConversationTurn {
            id: "turn-4-handoff",
            role: ConversationRole::Assistant,
            author: lead_name,
            provider: lead_provider,
            timestamp: "10:15",
            summary: "Implemented WebhookRetryPolicy (MAX_ATTEMPTS = 3, 2 waits) + inline diff",
            body_markdown: "Updated `src/webhook/retry.rs` with a bounded `WebhookRetryPolicy` (`MAX_ATTEMPTS = 3`, 2 waits: `200ms` and `600ms`) and structured `RetryError::Exhausted` metadata. Here is the updated module and the compact diff against the previous policy:".into(),
            code_sample: Some(CodeSample {
                id: WEBHOOK_RETRY_CODE_ID,
                language: "rust",
                file_path: "src/webhook/retry.rs",
                code: WEBHOOK_RETRY_RUST_CODE,
            }),
            inline_diff: Some(WEBHOOK_INLINE_DIFF),
            default_folded: false,
        },
        ConversationTurn {
            id: "turn-5-followup",
            role: ConversationRole::User,
            author: "You".into(),
            provider: None,
            timestamp: "10:16",
            summary: "Asked for edge-case walkthrough and targeted retry tests",
            body_markdown: "Looks clean. Walk through the edge cases and run the targeted webhook retry tests.".into(),
            code_sample: None,
            inline_diff: None,
            default_folded: false,
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RustTokenKind {
    Plain,
    Keyword,
    Type,
    StringLit,
    Number,
    Comment,
    Macro,
    Attribute,
    Lifetime,
    Punct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RustToken<'a> {
    pub kind: RustTokenKind,
    pub text: &'a str,
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while",
];

const RUST_PRIMITIVE_TYPES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize", "Self",
];

/// Scoped, zero-dependency Rust line tokenizer for readable syntax highlighting
/// on both dark (Void/Obsidian/Midnight) and Paper light themes.
/// Concatenating all returned token slices reproduces `line` verbatim.
pub fn tokenize_rust_line(line: &str) -> Vec<RustToken<'_>> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut out = Vec::new();

    while i < len {
        // Line comment
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            out.push(RustToken {
                kind: RustTokenKind::Comment,
                text: &line[i..],
            });
            break;
        }

        // Attribute: #[...]
        if bytes[i] == b'#' && i + 1 < len && bytes[i + 1] == b'[' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b']' {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            out.push(RustToken {
                kind: RustTokenKind::Attribute,
                text: &line[start..i],
            });
            continue;
        }

        // Double-quoted string literal
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push(RustToken {
                kind: RustTokenKind::StringLit,
                text: &line[start..i],
            });
            continue;
        }

        // Lifetime or char literal
        if bytes[i] == b'\'' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i < len && bytes[i] == b'\'' {
                i += 1;
                out.push(RustToken {
                    kind: RustTokenKind::StringLit,
                    text: &line[start..i],
                });
            } else {
                out.push(RustToken {
                    kind: RustTokenKind::Lifetime,
                    text: &line[start..i],
                });
            }
            continue;
        }

        // Numeric literal
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
            {
                i += 1;
            }
            out.push(RustToken {
                kind: RustTokenKind::Number,
                text: &line[start..i],
            });
            continue;
        }

        // Identifier / keyword / type / macro
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i < len && bytes[i] == b'!' {
                i += 1;
                out.push(RustToken {
                    kind: RustTokenKind::Macro,
                    text: &line[start..i],
                });
                continue;
            }
            let word = &line[start..i];
            let kind = if RUST_KEYWORDS.contains(&word) {
                RustTokenKind::Keyword
            } else if RUST_PRIMITIVE_TYPES.contains(&word)
                || word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            {
                RustTokenKind::Type
            } else {
                RustTokenKind::Plain
            };
            out.push(RustToken { kind, text: word });
            continue;
        }

        // Whitespace
        if bytes[i].is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(RustToken {
                kind: RustTokenKind::Plain,
                text: &line[start..i],
            });
            continue;
        }

        // Punctuation / symbols (advance by one UTF-8 char)
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        out.push(RustToken {
            kind: RustTokenKind::Punct,
            text: &line[i..i + ch_len],
        });
        i += ch_len;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_model(name: &str, provider: Provider) -> ModelSpec {
        ModelSpec {
            display_name: name.into(),
            cli_model_id: name.to_lowercase().replace(' ', "-"),
            pi_model_id: name.to_lowercase().replace(' ', "-"),
            provider,
        }
    }

    #[test]
    fn initial_state_seeds_folded_older_turns_and_expanded_handoff_code() {
        let model = sample_model("Claude Opus 5.5", Provider::Anthropic);
        let state = ConversationState::new(&model);

        assert_eq!(state.phase, ConversationPhase::NotStarted);
        assert_eq!(state.decision, ApprovalDecision::Pending);
        assert_eq!(state.turns.len(), 5);
        assert_eq!(state.folded_turn_count(), 3);
        assert!(state.is_turn_folded("turn-1-user"));
        assert!(state.is_turn_folded("turn-2-assistant"));
        assert!(state.is_turn_folded("turn-3-user"));
        assert!(!state.is_turn_folded("turn-4-handoff"));
        assert!(!state.is_turn_folded("turn-5-followup"));
        assert!(!state.is_code_folded(WEBHOOK_RETRY_CODE_ID));
        assert!(WEBHOOK_RETRY_RUST_CODE.lines().count() >= 40);
        assert!(WEBHOOK_RETRY_RUST_CODE.contains("MAX_ATTEMPTS: u8 = 3"));
    }

    #[test]
    fn first_visit_auto_streams_and_pauses_cleanly_at_approval_without_auto_approving() {
        let astra = sample_model("GPT-6.3 Astra", Provider::OpenAI);
        let mut state = ConversationState::new(&astra);

        let stream_gen = state.on_enter_tab(&astra).expect("starts streaming on first visit");
        assert_eq!(state.phase, ConversationPhase::StreamingIntro);
        assert_eq!(state.lead_model.display_name, "GPT-6.3 Astra");
        assert_eq!(state.turns[3].author, "GPT-6.3 Astra");
        assert_eq!(state.intro_chunks_revealed, 1);

        // Stale gen is strictly ignored
        assert_eq!(state.tick(stream_gen + 99, false), ConversationTickOutcome::Ignored);

        // Advance until approval pause
        let mut reached = false;
        for _ in 0..20 {
            match state.tick(stream_gen, false) {
                ConversationTickOutcome::Advanced => {}
                ConversationTickOutcome::ReachedApproval => {
                    reached = true;
                    break;
                }
                other => panic!("unexpected tick outcome before approval: {other:?}"),
            }
        }
        assert!(reached);
        assert_eq!(state.phase, ConversationPhase::AwaitingApproval);
        assert_eq!(state.decision, ApprovalDecision::Pending);
        assert!(state.has_pending_decision());
        assert!(state.intro_markdown_visible().contains("3 total attempts (`MAX_ATTEMPTS = 3`, 2 waits)"));
        assert!(state.intro_markdown_visible().contains("`800ms` across the 2 waits"));

        // Further ticks must NOT silently auto-approve
        assert_eq!(state.tick(stream_gen, false), ConversationTickOutcome::Ignored);
        assert_eq!(state.decision, ApprovalDecision::Pending);
    }

    #[test]
    fn approve_and_deny_produce_distinct_local_outcomes_and_replay_switches_branch() {
        let model = sample_model("Claude Opus 5.5", Provider::Anthropic);
        let mut state = ConversationState::new(&model);
        let stream_gen = state.on_enter_tab(&model).unwrap();
        while state.tick(stream_gen, true) == ConversationTickOutcome::Advanced {}
        assert_eq!(state.phase, ConversationPhase::AwaitingApproval);

        // Approve branch
        let approve_gen = state.approve_command().expect("approval starts outcome stream");
        assert_eq!(state.decision, ApprovalDecision::Approved);
        assert_eq!(state.phase, ConversationPhase::StreamingOutcome);
        while state.tick(approve_gen, true) == ConversationTickOutcome::Advanced {}
        assert_eq!(state.phase, ConversationPhase::Completed);
        let approved_md = state.outcome_markdown_visible();
        assert!(approved_md.contains("4 passed; 0 failed"));
        assert!(approved_md.contains("simulated"));

        // Replay with a different model and choose Deny branch
        let astra = sample_model("GPT-6.3 Astra", Provider::OpenAI);
        let replay_gen = state.replay(&astra);
        assert_eq!(state.lead_model.display_name, "GPT-6.3 Astra");
        assert_eq!(state.decision, ApprovalDecision::Pending);
        assert_eq!(state.phase, ConversationPhase::StreamingIntro);
        // Old gen rejected
        assert_eq!(state.tick(approve_gen, false), ConversationTickOutcome::Ignored);

        while state.tick(replay_gen, true) == ConversationTickOutcome::Advanced {}
        assert_eq!(state.phase, ConversationPhase::AwaitingApproval);

        let deny_gen = state.deny_command().expect("denial starts outcome stream");
        assert_eq!(state.decision, ApprovalDecision::Denied);
        while state.tick(deny_gen, true) == ConversationTickOutcome::Advanced {}
        assert_eq!(state.phase, ConversationPhase::Completed);
        let denied_md = state.outcome_markdown_visible();
        assert!(denied_md.contains("did not run"));
        assert!(denied_md.contains("Replay"));
        assert!(denied_md.contains("simulated"));
        assert!(!denied_md.contains("in your terminal"));
        assert_ne!(approved_md, denied_md);
    }

    #[test]
    fn leaving_tab_pauses_streaming_and_rejects_stale_ticks() {
        let model = sample_model("Claude Opus 5.5", Provider::Anthropic);
        let mut state = ConversationState::new(&model);
        let stream_gen = state.on_enter_tab(&model).unwrap();
        assert_eq!(state.tick(stream_gen, false), ConversationTickOutcome::Advanced);
        let revealed = state.intro_chunks_revealed;

        state.on_leave_tab();
        assert_eq!(state.phase, ConversationPhase::PausedIntro);
        assert_eq!(state.tick(stream_gen, false), ConversationTickOutcome::Ignored);
        assert_eq!(state.intro_chunks_revealed, revealed);

        // Re-entering does not reset position; user can explicitly resume
        assert!(state.on_enter_tab(&model).is_none());
        let resumed_gen = state.toggle_play_pause().expect("resume starts new gen");
        assert_ne!(resumed_gen, stream_gen);
        assert_eq!(state.phase, ConversationPhase::StreamingIntro);
    }

    #[test]
    fn folding_turns_and_code_blocks_preserves_full_plain_copy_text() {
        let model = sample_model("Claude Opus 5.5", Provider::Anthropic);
        let mut state = ConversationState::new(&model);

        // Toggle older folded turn open then closed
        assert!(!state.toggle_turn_folded("turn-1-user"));
        assert!(!state.is_turn_folded("turn-1-user"));
        assert!(state.toggle_turn_folded("turn-1-user"));
        assert!(state.is_turn_folded("turn-1-user"));

        // Collapse code block and verify full plain code text is still returned verbatim
        let expanded_copy = state
            .code_plain_text(WEBHOOK_RETRY_CODE_ID)
            .expect("code sample present");
        assert!(state.toggle_code_folded(WEBHOOK_RETRY_CODE_ID));
        assert!(state.is_code_folded(WEBHOOK_RETRY_CODE_ID));
        let collapsed_copy = state
            .code_plain_text(WEBHOOK_RETRY_CODE_ID)
            .expect("code sample still present when collapsed");
        assert_eq!(expanded_copy, WEBHOOK_RETRY_RUST_CODE);
        assert_eq!(collapsed_copy, WEBHOOK_RETRY_RUST_CODE);

        // Copy feedback generation invalidation
        let copy_gen = state.mark_code_copied(WEBHOOK_RETRY_CODE_ID);
        assert_eq!(state.copied_code_id.as_deref(), Some(WEBHOOK_RETRY_CODE_ID));
        assert!(!state.clear_code_copied(copy_gen + 1));
        assert!(state.copied_code_id.is_some());
        assert!(state.clear_code_copied(copy_gen));
        assert!(state.copied_code_id.is_none());
    }

    #[test]
    fn reset_invalidates_stale_timers_and_restores_clean_defaults() {
        let model = sample_model("Claude Opus 5.5", Provider::Anthropic);
        let mut state = ConversationState::new(&model);
        let old_gen = state.on_enter_tab(&model).unwrap();
        let old_copy_gen = state.mark_code_copied(WEBHOOK_RETRY_CODE_ID);
        state.toggle_code_folded(WEBHOOK_RETRY_CODE_ID);

        state.reset(&model);
        assert_eq!(state.phase, ConversationPhase::NotStarted);
        assert_eq!(state.decision, ApprovalDecision::Pending);
        assert!(!state.is_code_folded(WEBHOOK_RETRY_CODE_ID));
        assert!(state.copied_code_id.is_none());
        assert_eq!(state.tick(old_gen, false), ConversationTickOutcome::Ignored);
        assert!(!state.clear_code_copied(old_copy_gen));
    }

    #[test]
    fn scroll_auto_follow_and_motion_policies_respect_user_position_and_reduced_mode() {
        // Near bottom -> auto-follow allowed
        assert!(is_near_bottom(-480.0, 500.0, AUTO_FOLLOW_THRESHOLD_PX));
        assert!(should_auto_follow(true, -480.0, 500.0));

        // Scrolled up inspecting code -> never yank user back
        assert!(!is_near_bottom(-120.0, 500.0, AUTO_FOLLOW_THRESHOLD_PX));
        assert!(!should_auto_follow(true, -120.0, 500.0));
        assert!(!should_auto_follow(false, -500.0, 500.0));

        // Short content that fits in viewport -> considered near bottom
        assert!(is_near_bottom(0.0, 0.0, AUTO_FOLLOW_THRESHOLD_PX));

        // Motion policy for programmatic navigation
        assert!(should_animate_scroll(false, false));
        assert!(!should_animate_scroll(true, false));
        assert!(!should_animate_scroll(false, true));
        assert!(!should_animate_scroll(true, true));

        // Eased interpolation bounds
        assert!((interpolate_scroll_y(0.0, -400.0, 0.0) - 0.0).abs() < 1e-4);
        assert!((interpolate_scroll_y(0.0, -400.0, 1.0) - (-400.0)).abs() < 1e-4);
        assert!(interpolate_scroll_y(0.0, -400.0, 0.5) < -300.0);
    }

    #[test]
    fn rust_tokenizer_round_trips_every_line_of_sample_code() {
        for line in WEBHOOK_RETRY_RUST_CODE.lines() {
            let tokens = tokenize_rust_line(line);
            let reconstructed: String = tokens.iter().map(|t| t.text).collect();
            assert_eq!(reconstructed, line);
        }

        let tokens = tokenize_rust_line("#[derive(Debug)] pub const MAX_ATTEMPTS: u8 = 3; // cap");
        assert!(tokens.iter().any(|t| t.kind == RustTokenKind::Attribute));
        assert!(tokens.iter().any(|t| t.kind == RustTokenKind::Keyword && t.text == "pub"));
        assert!(tokens.iter().any(|t| t.kind == RustTokenKind::Type && t.text == "u8"));
        assert!(tokens.iter().any(|t| t.kind == RustTokenKind::Number && t.text == "3"));
        assert!(tokens.iter().any(|t| t.kind == RustTokenKind::Comment));
    }

    #[test]
    fn inline_diff_matches_displayed_rust_source_lines_hunk_headers_and_totals() {
        let source_lines: Vec<&str> = WEBHOOK_RETRY_RUST_CODE.lines().collect();
        assert_eq!(source_lines.len(), 73);
        assert_eq!(WEBHOOK_INLINE_DIFF.hunks.len(), 2);

        let mut total_added = 0usize;
        let mut total_removed = 0usize;

        for hunk in WEBHOOK_INLINE_DIFF.hunks {
            // Parse standard unified hunk header: @@ -old_start,old_count +new_start,new_count @@...
            let body = hunk
                .header
                .strip_prefix("@@ ")
                .and_then(|rest| rest.split(" @@").next())
                .unwrap_or_else(|| panic!("malformed hunk header: {}", hunk.header));
            let mut parts = body.split_whitespace();
            let old_spec = parts.next().expect("old range").strip_prefix('-').expect("'-' prefix");
            let new_spec = parts.next().expect("new range").strip_prefix('+').expect("'+' prefix");
            let (old_start, old_count): (u32, usize) = {
                let (s, c) = old_spec.split_once(',').expect("old start,count");
                (s.parse().unwrap(), c.parse().unwrap())
            };
            let (new_start, new_count): (u32, usize) = {
                let (s, c) = new_spec.split_once(',').expect("new start,count");
                (s.parse().unwrap(), c.parse().unwrap())
            };

            let mut expected_old = old_start;
            let mut expected_new = new_start;
            let mut hunk_old_lines = 0usize;
            let mut hunk_new_lines = 0usize;

            for row in hunk.lines {
                match row.kind {
                    DiffLineKind::Context => {
                        assert_eq!(row.old_line, Some(expected_old));
                        assert_eq!(row.new_line, Some(expected_new));
                        let idx = (expected_new as usize) - 1;
                        assert_eq!(
                            source_lines[idx], row.text,
                            "context line {} must match displayed source verbatim",
                            expected_new
                        );
                        expected_old += 1;
                        expected_new += 1;
                        hunk_old_lines += 1;
                        hunk_new_lines += 1;
                    }
                    DiffLineKind::Removed => {
                        assert_eq!(row.old_line, Some(expected_old));
                        assert_eq!(row.new_line, None);
                        expected_old += 1;
                        hunk_old_lines += 1;
                        total_removed += 1;
                    }
                    DiffLineKind::Added => {
                        assert_eq!(row.old_line, None);
                        assert_eq!(row.new_line, Some(expected_new));
                        let idx = (expected_new as usize) - 1;
                        assert_eq!(
                            source_lines[idx], row.text,
                            "added line {} must match displayed source verbatim",
                            expected_new
                        );
                        expected_new += 1;
                        hunk_new_lines += 1;
                        total_added += 1;
                    }
                }
            }

            assert_eq!(
                hunk_old_lines, old_count,
                "old line count mismatch in hunk {}",
                hunk.header
            );
            assert_eq!(
                hunk_new_lines, new_count,
                "new line count mismatch in hunk {}",
                hunk.header
            );
        }

        assert_eq!(total_added, WEBHOOK_INLINE_DIFF.added_count);
        assert_eq!(total_removed, WEBHOOK_INLINE_DIFF.removed_count);
    }
}
