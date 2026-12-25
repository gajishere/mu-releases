use std::collections::BTreeSet;

use crate::conversation::{
    DiffHunk, DiffLine, DiffLineKind, InlineDiff, WEBHOOK_INLINE_DIFF,
};

/// Minimum window width (px) at which side-by-side Split diff is enabled.
/// Below this width (e.g. 860x580), the viewer automatically falls back to Unified.
pub const SPLIT_MIN_VIEWPORT_PX: f32 = 980.0;

/// Shared layout constants for deterministic active-hunk scroll-into-view math.
pub const REVIEW_DIFF_TOP_PAD_PX: f32 = 12.0;
pub const REVIEW_HUNK_GAP_PX: f32 = 12.0;
pub const REVIEW_HUNK_HEADER_H_PX: f32 = 28.0;
pub const REVIEW_DIFF_LINE_H_PX: f32 = 19.0;
pub const REVIEW_HUNK_BODY_PAD_Y_PX: f32 = 8.0;
pub const REVIEW_HUNK_BORDER_PX: f32 = 2.0;

pub const WEBHOOK_TEST_HUNK_1_LINES: &[DiffLine] = &[
    DiffLine {
        old_line: Some(18),
        new_line: Some(18),
        kind: DiffLineKind::Context,
        text: "#[tokio::test]",
    },
    DiffLine {
        old_line: Some(19),
        new_line: Some(19),
        kind: DiffLineKind::Context,
        text: "async fn stops_immediately_on_400_bad_payload() {",
    },
    DiffLine {
        old_line: Some(20),
        new_line: None,
        kind: DiffLineKind::Removed,
        text: "    let policy = WebhookRetryPolicy { max_attempts: None, ..Default::default() };",
    },
    DiffLine {
        old_line: None,
        new_line: Some(20),
        kind: DiffLineKind::Added,
        text: "    let policy = WebhookRetryPolicy::default();",
    },
    DiffLine {
        old_line: None,
        new_line: Some(21),
        kind: DiffLineKind::Added,
        text: "    assert_eq!(policy.max_attempts, 3);",
    },
    DiffLine {
        old_line: Some(21),
        new_line: Some(22),
        kind: DiffLineKind::Context,
        text: "    let err = policy.send_with_retry(|_| async { Err(400) }).await.unwrap_err();",
    },
    DiffLine {
        old_line: Some(22),
        new_line: None,
        kind: DiffLineKind::Removed,
        text: "    assert_eq!(err, RetryError::Timeout);",
    },
    DiffLine {
        old_line: None,
        new_line: Some(23),
        kind: DiffLineKind::Added,
        text: "    assert_eq!(err, RetryError::Rejected { status: 400, attempt: 1 });",
    },
    DiffLine {
        old_line: None,
        new_line: Some(24),
        kind: DiffLineKind::Added,
        text: "    assert_eq!(policy.next_backoff(0), Some(Duration::from_millis(200)));",
    },
    DiffLine {
        old_line: None,
        new_line: Some(25),
        kind: DiffLineKind::Added,
        text: "    assert_eq!(policy.next_backoff(1), Some(Duration::from_millis(600)));",
    },
    DiffLine {
        old_line: Some(23),
        new_line: Some(26),
        kind: DiffLineKind::Context,
        text: "}",
    },
];

pub const WEBHOOK_TEST_HUNK_2_LINES: &[DiffLine] = &[
    DiffLine {
        old_line: Some(44),
        new_line: Some(47),
        kind: DiffLineKind::Context,
        text: "    assert_eq!(outcome.attempt, 1);",
    },
    DiffLine {
        old_line: Some(45),
        new_line: Some(48),
        kind: DiffLineKind::Context,
        text: "}",
    },
    DiffLine {
        old_line: None,
        new_line: Some(49),
        kind: DiffLineKind::Added,
        text: "",
    },
    DiffLine {
        old_line: None,
        new_line: Some(50),
        kind: DiffLineKind::Added,
        text: "#[tokio::test]",
    },
    DiffLine {
        old_line: None,
        new_line: Some(51),
        kind: DiffLineKind::Added,
        text: "async fn caps_at_three_total_attempts_with_two_backoffs() {",
    },
    DiffLine {
        old_line: None,
        new_line: Some(52),
        kind: DiffLineKind::Added,
        text: "    let policy = WebhookRetryPolicy::default();",
    },
    DiffLine {
        old_line: None,
        new_line: Some(53),
        kind: DiffLineKind::Added,
        text: "    let mut attempts = 0u8;",
    },
    DiffLine {
        old_line: None,
        new_line: Some(54),
        kind: DiffLineKind::Added,
        text: "    let _ = policy.send_with_retry(|n| { attempts = n; async { Err(503) } }).await;",
    },
    DiffLine {
        old_line: None,
        new_line: Some(55),
        kind: DiffLineKind::Added,
        text: "    assert_eq!(attempts, 3); // 1 initial attempt + 2 waits (200ms, 600ms)",
    },
    DiffLine {
        old_line: None,
        new_line: Some(56),
        kind: DiffLineKind::Added,
        text: "}",
    },
    DiffLine {
        old_line: None,
        new_line: Some(57),
        kind: DiffLineKind::Added,
        text: "",
    },
    DiffLine {
        old_line: None,
        new_line: Some(58),
        kind: DiffLineKind::Added,
        text: "#[tokio::test]",
    },
    DiffLine {
        old_line: None,
        new_line: Some(59),
        kind: DiffLineKind::Added,
        text: "async fn retries_429_and_503_then_succeeds_on_attempt_3() {",
    },
    DiffLine {
        old_line: None,
        new_line: Some(60),
        kind: DiffLineKind::Added,
        text: "    let statuses = [Err(429), Err(503), Ok(200)];",
    },
    DiffLine {
        old_line: None,
        new_line: Some(61),
        kind: DiffLineKind::Added,
        text: "    let out = WebhookRetryPolicy::default().send_with_retry(|n| async move { statuses[(n - 1) as usize] }).await.unwrap();",
    },
    DiffLine {
        old_line: None,
        new_line: Some(62),
        kind: DiffLineKind::Added,
        text: "    assert_eq!(out, DeliveryOutcome { status: 200, attempt: 3 });",
    },
    DiffLine {
        old_line: None,
        new_line: Some(63),
        kind: DiffLineKind::Added,
        text: "}",
    },
    DiffLine {
        old_line: None,
        new_line: Some(64),
        kind: DiffLineKind::Added,
        text: "",
    },
    DiffLine {
        old_line: None,
        new_line: Some(65),
        kind: DiffLineKind::Added,
        text: "#[tokio::test]",
    },
    DiffLine {
        old_line: None,
        new_line: Some(66),
        kind: DiffLineKind::Added,
        text: "async fn exhausted_error_includes_last_status_and_elapsed_ms() {",
    },
    DiffLine {
        old_line: None,
        new_line: Some(67),
        kind: DiffLineKind::Added,
        text: "    let err = WebhookRetryPolicy::default().send_with_retry(|_| async { Err(503) }).await.unwrap_err();",
    },
    DiffLine {
        old_line: None,
        new_line: Some(68),
        kind: DiffLineKind::Added,
        text: "    assert_eq!(err, RetryError::Exhausted { attempts: 3, last_status: Some(503), elapsed_ms: 800 });",
    },
    DiffLine {
        old_line: None,
        new_line: Some(69),
        kind: DiffLineKind::Added,
        text: "}",
    },
];

pub const WEBHOOK_TEST_DIFF_HUNKS: &[DiffHunk] = &[
    DiffHunk {
        header: "@@ -18,6 +18,9 @@ fn stops_immediately_on_400_bad_payload",
        lines: WEBHOOK_TEST_HUNK_1_LINES,
    },
    DiffHunk {
        header: "@@ -44,2 +47,23 @@ mod webhook_retry",
        lines: WEBHOOK_TEST_HUNK_2_LINES,
    },
];

pub const WEBHOOK_TEST_INLINE_DIFF: InlineDiff = InlineDiff {
    file_path: "tests/webhook_retry.rs",
    added_count: 26,
    removed_count: 2,
    hunks: WEBHOOK_TEST_DIFF_HUNKS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffViewMode {
    Unified,
    Split,
}

impl DiffViewMode {
    pub fn label(self) -> &'static str {
        match self {
            DiffViewMode::Unified => "Unified",
            DiffViewMode::Split => "Split",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitDiffRow {
    pub left: Option<DiffLine>,
    pub right: Option<DiffLine>,
}

/// Aligns unified diff lines into side-by-side Split rows.
/// Context lines align 1:1; contiguous Removed/Added runs pair line-by-line with
/// `None` blank placeholders when one side has more lines than the other.
pub fn build_split_rows(lines: &[DiffLine]) -> Vec<SplitDiffRow> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut i = 0;

    while i < lines.len() {
        match lines[i].kind {
            DiffLineKind::Context => {
                rows.push(SplitDiffRow {
                    left: Some(lines[i]),
                    right: Some(lines[i]),
                });
                i += 1;
            }
            DiffLineKind::Removed | DiffLineKind::Added => {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                while i < lines.len() && lines[i].kind == DiffLineKind::Removed {
                    removed.push(lines[i]);
                    i += 1;
                }
                while i < lines.len() && lines[i].kind == DiffLineKind::Added {
                    added.push(lines[i]);
                    i += 1;
                }
                let pair_len = removed.len().max(added.len());
                for idx in 0..pair_len {
                    rows.push(SplitDiffRow {
                        left: removed.get(idx).copied(),
                        right: added.get(idx).copied(),
                    });
                }
            }
        }
    }

    rows
}

/// Derives the number of added lines directly from the diff's hunks.
pub fn diff_added_count(diff: &InlineDiff) -> usize {
    diff.hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .filter(|l| l.kind == DiffLineKind::Added)
        .count()
}

/// Derives the number of removed lines directly from the diff's hunks.
pub fn diff_removed_count(diff: &InlineDiff) -> usize {
    diff.hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .filter(|l| l.kind == DiffLineKind::Removed)
        .count()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewFileEntry {
    pub id: &'static str,
    pub diff: InlineDiff,
}

impl ReviewFileEntry {
    pub fn file_name(&self) -> &'static str {
        self.diff
            .file_path
            .rsplit('/')
            .next()
            .unwrap_or(self.diff.file_path)
    }

    pub fn dir_path(&self) -> &'static str {
        match self.diff.file_path.rsplit_once('/') {
            Some((dir, _)) => dir,
            None => "",
        }
    }

    pub fn added_count(&self) -> usize {
        diff_added_count(&self.diff)
    }

    pub fn removed_count(&self) -> usize {
        diff_removed_count(&self.diff)
    }

    pub fn hunk_count(&self) -> usize {
        self.diff.hunks.len()
    }
}

/// Computes the vertical scroll distance (positive px from top) to bring `active_hunk_idx`
/// cleanly to the top of the diff scroll viewport.
pub fn compute_hunk_scroll_y(
    diff: &InlineDiff,
    mode: DiffViewMode,
    active_hunk_idx: usize,
) -> f32 {
    if active_hunk_idx == 0 || diff.hunks.is_empty() {
        return 0.0;
    }
    let target = active_hunk_idx.min(diff.hunks.len() - 1);
    let mut y = REVIEW_DIFF_TOP_PAD_PX;
    for hunk in &diff.hunks[..target] {
        let row_count = match mode {
            DiffViewMode::Unified => hunk.lines.len(),
            DiffViewMode::Split => build_split_rows(hunk.lines).len(),
        };
        let card_h = REVIEW_HUNK_HEADER_H_PX
            + REVIEW_HUNK_BODY_PAD_Y_PX
            + (row_count as f32) * REVIEW_DIFF_LINE_H_PX
            + REVIEW_HUNK_BORDER_PX;
        y += card_h + REVIEW_HUNK_GAP_PX;
    }
    (y - REVIEW_DIFF_TOP_PAD_PX).max(0.0)
}

#[derive(Debug, Clone)]
pub struct ReviewState {
    pub open: bool,
    pub files: Vec<ReviewFileEntry>,
    pub selected_file_idx: usize,
    pub active_hunk_idx: usize,
    pub reviewed_file_ids: BTreeSet<String>,
    pub preferred_view_mode: DiffViewMode,
    pub paused_conversation_stream: bool,
}

impl ReviewState {
    pub fn new() -> Self {
        Self {
            open: false,
            files: vec![
                ReviewFileEntry {
                    id: "file-webhook-retry-rs",
                    diff: WEBHOOK_INLINE_DIFF,
                },
                ReviewFileEntry {
                    id: "file-tests-webhook-retry-rs",
                    diff: WEBHOOK_TEST_INLINE_DIFF,
                },
            ],
            selected_file_idx: 0,
            active_hunk_idx: 0,
            reviewed_file_ids: BTreeSet::new(),
            preferred_view_mode: DiffViewMode::Unified,
            paused_conversation_stream: false,
        }
    }

    pub fn open_review(&mut self, paused_conversation_stream: bool) {
        self.open = true;
        self.paused_conversation_stream = paused_conversation_stream;
    }

    /// Closes Changes review and returns `true` if a Conversation stream was paused
    /// specifically when entering review and should now be restored.
    pub fn close_review(&mut self) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        let should_resume = self.paused_conversation_stream;
        self.paused_conversation_stream = false;
        should_resume
    }

    pub fn selected_file(&self) -> &ReviewFileEntry {
        self.files
            .get(self.selected_file_idx)
            .unwrap_or(&self.files[0])
    }

    pub fn select_file(&mut self, idx: usize) -> bool {
        if idx >= self.files.len() {
            return false;
        }
        if self.selected_file_idx == idx && self.active_hunk_idx == 0 {
            return false;
        }
        self.selected_file_idx = idx;
        self.active_hunk_idx = 0;
        true
    }

    pub fn select_hunk(&mut self, hunk_idx: usize) -> bool {
        let count = self.selected_file().hunk_count();
        if count == 0 || hunk_idx >= count {
            return false;
        }
        if self.active_hunk_idx == hunk_idx {
            return false;
        }
        self.active_hunk_idx = hunk_idx;
        true
    }

    pub fn total_hunks(&self) -> usize {
        self.files.iter().map(|f| f.hunk_count()).sum()
    }

    /// Returns `(1-based current hunk across all files, total hunks across all files)`.
    pub fn global_hunk_position(&self) -> (usize, usize) {
        let total = self.total_hunks();
        if total == 0 {
            return (0, 0);
        }
        let prior: usize = self.files[..self.selected_file_idx]
            .iter()
            .map(|f| f.hunk_count())
            .sum();
        let current = (prior + self.active_hunk_idx + 1).min(total);
        (current, total)
    }

    pub fn can_prev_change(&self) -> bool {
        self.active_hunk_idx > 0 || self.selected_file_idx > 0
    }

    pub fn can_next_change(&self) -> bool {
        let last_file = self.files.len().saturating_sub(1);
        let cur_hunks = self.selected_file().hunk_count();
        self.active_hunk_idx + 1 < cur_hunks || self.selected_file_idx < last_file
    }

    pub fn next_change(&mut self) -> bool {
        let cur_hunks = self.selected_file().hunk_count();
        if self.active_hunk_idx + 1 < cur_hunks {
            self.active_hunk_idx += 1;
            true
        } else if self.selected_file_idx + 1 < self.files.len() {
            self.selected_file_idx += 1;
            self.active_hunk_idx = 0;
            true
        } else {
            false
        }
    }

    pub fn prev_change(&mut self) -> bool {
        if self.active_hunk_idx > 0 {
            self.active_hunk_idx -= 1;
            true
        } else if self.selected_file_idx > 0 {
            self.selected_file_idx -= 1;
            self.active_hunk_idx = self.selected_file().hunk_count().saturating_sub(1);
            true
        } else {
            false
        }
    }

    pub fn is_file_reviewed(&self, file_id: &str) -> bool {
        self.reviewed_file_ids.contains(file_id)
    }

    pub fn toggle_file_reviewed(&mut self, file_id: &str) -> bool {
        if self.reviewed_file_ids.contains(file_id) {
            self.reviewed_file_ids.remove(file_id);
            false
        } else {
            self.reviewed_file_ids.insert(file_id.to_string());
            true
        }
    }

    pub fn toggle_selected_reviewed(&mut self) -> bool {
        let id = self.selected_file().id;
        self.toggle_file_reviewed(id)
    }

    pub fn reviewed_count(&self) -> usize {
        self.files
            .iter()
            .filter(|f| self.reviewed_file_ids.contains(f.id))
            .count()
    }

    pub fn total_files(&self) -> usize {
        self.files.len()
    }

    pub fn all_reviewed(&self) -> bool {
        let total = self.total_files();
        total > 0 && self.reviewed_count() == total
    }

    pub fn total_added_count(&self) -> usize {
        self.files.iter().map(|f| f.added_count()).sum()
    }

    pub fn total_removed_count(&self) -> usize {
        self.files.iter().map(|f| f.removed_count()).sum()
    }

    pub fn split_available(viewport_w: f32) -> bool {
        viewport_w >= SPLIT_MIN_VIEWPORT_PX
    }

    pub fn effective_view_mode(&self, viewport_w: f32) -> DiffViewMode {
        if Self::split_available(viewport_w) {
            self.preferred_view_mode
        } else {
            DiffViewMode::Unified
        }
    }

    pub fn set_view_mode(&mut self, mode: DiffViewMode) -> bool {
        if self.preferred_view_mode == mode {
            return false;
        }
        self.preferred_view_mode = mode;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_hunk_header(header: &str) -> (u32, usize, u32, usize) {
        let stripped = header
            .strip_prefix("@@ -")
            .expect("hunk header must start with '@@ -'");
        let range_part = stripped
            .split(" @@")
            .next()
            .expect("hunk header must contain closing ' @@'");
        let mut parts = range_part.split(" +");
        let old_part = parts.next().expect("old range");
        let new_part = parts.next().expect("new range");
        let parse_range = |s: &str| -> (u32, usize) {
            if let Some((start, count)) = s.split_once(',') {
                (start.parse().unwrap(), count.parse().unwrap())
            } else {
                (s.parse().unwrap(), 1)
            }
        };
        let (old_start, old_count) = parse_range(old_part);
        let (new_start, new_count) = parse_range(new_part);
        (old_start, old_count, new_start, new_count)
    }

    #[test]
    fn fixtures_reuse_webhook_diff_and_have_exact_headers_lines_and_counts() {
        let review = ReviewState::new();
        assert_eq!(review.total_files(), 2);
        assert_eq!(review.files[0].diff, WEBHOOK_INLINE_DIFF);
        assert_eq!(review.files[0].diff.file_path, "src/webhook/retry.rs");
        assert_eq!(review.files[0].added_count(), 6);
        assert_eq!(review.files[0].removed_count(), 2);
        assert_eq!(review.files[0].hunk_count(), 2);

        assert_eq!(review.files[1].diff.file_path, "tests/webhook_retry.rs");
        assert_eq!(review.files[1].hunk_count(), 2);

        for entry in &review.files {
            assert_eq!(
                entry.added_count(),
                entry.diff.added_count,
                "derived added count mismatch for {}",
                entry.diff.file_path
            );
            assert_eq!(
                entry.removed_count(),
                entry.diff.removed_count,
                "derived removed count mismatch for {}",
                entry.diff.file_path
            );

            for hunk in entry.diff.hunks {
                let (old_start, old_count, new_start, new_count) = parse_hunk_header(hunk.header);
                let mut expected_old = old_start;
                let mut expected_new = new_start;
                let mut seen_old = 0usize;
                let mut seen_new = 0usize;

                for line in hunk.lines {
                    match line.kind {
                        DiffLineKind::Context => {
                            assert_eq!(line.old_line, Some(expected_old));
                            assert_eq!(line.new_line, Some(expected_new));
                            expected_old += 1;
                            expected_new += 1;
                            seen_old += 1;
                            seen_new += 1;
                        }
                        DiffLineKind::Removed => {
                            assert_eq!(line.old_line, Some(expected_old));
                            assert_eq!(line.new_line, None);
                            expected_old += 1;
                            seen_old += 1;
                        }
                        DiffLineKind::Added => {
                            assert_eq!(line.old_line, None);
                            assert_eq!(line.new_line, Some(expected_new));
                            expected_new += 1;
                            seen_new += 1;
                        }
                    }
                }
                assert_eq!(
                    seen_old, old_count,
                    "old line count mismatch in {} ({})",
                    entry.diff.file_path, hunk.header
                );
                assert_eq!(
                    seen_new, new_count,
                    "new line count mismatch in {} ({})",
                    entry.diff.file_path, hunk.header
                );
            }
        }

        // Verify aggregate totals are derived consistently
        assert_eq!(
            review.total_added_count(),
            review.files[0].added_count() + review.files[1].added_count()
        );
        assert_eq!(
            review.total_removed_count(),
            review.files[0].removed_count() + review.files[1].removed_count()
        );

        // Verify all 4 named tests and retry semantics from activity.rs are present
        let test_text: String = review.files[1]
            .diff
            .hunks
            .iter()
            .flat_map(|h| h.lines.iter())
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join("\n");
        for expected in [
            "caps_at_three_total_attempts_with_two_backoffs",
            "stops_immediately_on_400_bad_payload",
            "retries_429_and_503_then_succeeds_on_attempt_3",
            "exhausted_error_includes_last_status_and_elapsed_ms",
            "200",
            "600",
            "429",
            "503",
            "400",
            "RetryError::Exhausted",
            "elapsed_ms: 800",
        ] {
            assert!(
                test_text.contains(expected),
                "tests/webhook_retry.rs patch missing '{expected}'"
            );
        }
    }

    #[test]
    fn split_diff_alignment_pairs_changes_and_inserts_blank_placeholders() {
        // Hunk 2 of src/webhook/retry.rs: 1 removed, 5 added, 1 context
        let rows = build_split_rows(WEBHOOK_INLINE_DIFF.hunks[1].lines);
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].left.unwrap().kind, DiffLineKind::Removed);
        assert_eq!(rows[0].right.unwrap().kind, DiffLineKind::Added);
        for row in &rows[1..5] {
            assert!(row.left.is_none(), "expected blank old-side placeholder");
            assert_eq!(row.right.unwrap().kind, DiffLineKind::Added);
        }
        assert_eq!(rows[5].left.unwrap().kind, DiffLineKind::Context);
        assert_eq!(rows[5].right.unwrap().kind, DiffLineKind::Context);
        assert_eq!(rows[5].left.unwrap().old_line, Some(68));
        assert_eq!(rows[5].right.unwrap().new_line, Some(72));

        // Pure removals emit blank right-side placeholders
        let removed_only = [
            DiffLine {
                old_line: Some(1),
                new_line: None,
                kind: DiffLineKind::Removed,
                text: "old_a",
            },
            DiffLine {
                old_line: Some(2),
                new_line: None,
                kind: DiffLineKind::Removed,
                text: "old_b",
            },
        ];
        let rem_rows = build_split_rows(&removed_only);
        assert_eq!(rem_rows.len(), 2);
        assert!(rem_rows[0].left.is_some() && rem_rows[0].right.is_none());
        assert!(rem_rows[1].left.is_some() && rem_rows[1].right.is_none());
    }

    #[test]
    fn hunk_and_file_navigation_moves_cleanly_across_all_changes() {
        let mut review = ReviewState::new();
        assert_eq!(review.global_hunk_position(), (1, 4));
        assert!(!review.can_prev_change());
        assert!(review.can_next_change());

        // Move through all 4 hunks across the 2 files
        assert!(review.next_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (0, 1));
        assert_eq!(review.global_hunk_position(), (2, 4));

        assert!(review.next_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (1, 0));
        assert_eq!(review.global_hunk_position(), (3, 4));

        assert!(review.next_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (1, 1));
        assert_eq!(review.global_hunk_position(), (4, 4));
        assert!(!review.can_next_change());
        assert!(!review.next_change());

        // Navigate backward across file boundary
        assert!(review.prev_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (1, 0));
        assert!(review.prev_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (0, 1));
        assert!(review.prev_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (0, 0));
        assert!(!review.prev_change());

        // Scroll offset for hunk 0 is 0 and positive for hunk 1
        assert_eq!(
            compute_hunk_scroll_y(&review.files[0].diff, DiffViewMode::Unified, 0),
            0.0
        );
        assert!(
            compute_hunk_scroll_y(&review.files[0].diff, DiffViewMode::Unified, 1) > 0.0
        );
    }

    #[test]
    fn mark_reviewed_is_reversible_tracks_progress_and_clamps_split_at_narrow_width() {
        let mut review = ReviewState::new();
        assert_eq!(review.reviewed_count(), 0);
        assert!(!review.all_reviewed());

        assert!(review.toggle_selected_reviewed());
        assert_eq!(review.reviewed_count(), 1);
        assert!(!review.all_reviewed());

        // Reversible unmark
        assert!(!review.toggle_selected_reviewed());
        assert_eq!(review.reviewed_count(), 0);

        // Mark both files -> completed state
        assert!(review.toggle_file_reviewed("file-webhook-retry-rs"));
        assert!(review.toggle_file_reviewed("file-tests-webhook-retry-rs"));
        assert_eq!(review.reviewed_count(), 2);
        assert!(review.all_reviewed());

        // Split mode works at 1160px, falls back to Unified at 860px, restores on grow
        assert_eq!(review.effective_view_mode(1160.0), DiffViewMode::Unified);
        assert!(review.set_view_mode(DiffViewMode::Split));
        assert_eq!(review.effective_view_mode(1160.0), DiffViewMode::Split);
        assert_eq!(review.effective_view_mode(860.0), DiffViewMode::Unified);
        assert_eq!(review.effective_view_mode(1160.0), DiffViewMode::Split);
    }
}
