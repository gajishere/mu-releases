use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::git::{
    DiffFileMeta, DiffHunk, GitFileStatus, HunkLine, HunkLineKind, PAIRING_MISMATCH_REASON,
    WorkingTreeSnapshot, binary_index_ids, count_file_diff_hunks, is_binary_file_diff,
};
use crate::model::{DiffLineKind, FileDiff};

/// Minimum window width (px) at which side-by-side Split diff is enabled.
/// Below this width, the viewer automatically falls back to Unified.
pub const SPLIT_MIN_VIEWPORT_PX: f32 = 980.0;

/// Shared layout constants for deterministic active-hunk scroll-into-view math.
#[allow(dead_code)]
pub const REVIEW_DIFF_TOP_PAD_PX: f32 = 12.0;
#[allow(dead_code)]
pub const REVIEW_HUNK_GAP_PX: f32 = 12.0;
#[allow(dead_code)]
pub const REVIEW_HUNK_HEADER_H_PX: f32 = 28.0;
#[allow(dead_code)]
pub const REVIEW_DIFF_LINE_H_PX: f32 = 19.0;
#[allow(dead_code)]
pub const REVIEW_HUNK_BODY_PAD_Y_PX: f32 = 8.0;
#[allow(dead_code)]
pub const REVIEW_HUNK_BORDER_PX: f32 = 2.0;

/// Fixed row height used by the virtualized diff list (`uniform_list`).
pub const REVIEW_VIRTUAL_ROW_H_PX: f32 = 22.0;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitDiffRow {
    pub left: Option<HunkLine>,
    pub right: Option<HunkLine>,
}

/// Aligns unified hunk lines into side-by-side Split rows.
/// Context lines align 1:1; contiguous Removed/Added runs pair line-by-line with
/// `None` blank placeholders when one side has more lines than the other.
pub fn build_split_rows(lines: &[HunkLine]) -> Vec<SplitDiffRow> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut i = 0;

    while i < lines.len() {
        match lines[i].kind {
            HunkLineKind::Context => {
                rows.push(SplitDiffRow {
                    left: Some(lines[i].clone()),
                    right: Some(lines[i].clone()),
                });
                i += 1;
            }
            HunkLineKind::Removed | HunkLineKind::Added => {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                while i < lines.len() && lines[i].kind == HunkLineKind::Removed {
                    removed.push(lines[i].clone());
                    i += 1;
                }
                while i < lines.len() && lines[i].kind == HunkLineKind::Added {
                    added.push(lines[i].clone());
                    i += 1;
                }
                let pair_len = removed.len().max(added.len());
                for idx in 0..pair_len {
                    rows.push(SplitDiffRow {
                        left: removed.get(idx).cloned(),
                        right: added.get(idx).cloned(),
                    });
                }
            }
        }
    }

    rows
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineDiff {
    pub file_path: String,
    pub added_count: usize,
    pub removed_count: usize,
    pub hunks: Vec<DiffHunk>,
    pub is_binary: bool,
}

/// Armed two-step discard confirmation bound to session, repo root, NUL-derived action path,
/// and diff content hash. Any mismatch on click disarms and requires a fresh first click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArmedDiscard {
    pub session_id: String,
    pub repo_root: PathBuf,
    pub action_path: String,
    pub diff_hash: u64,
}

impl ArmedDiscard {
    pub fn matches_live(
        &self,
        session_id: &str,
        repo_root: Option<&Path>,
        action_path: Option<&str>,
        diff_hash: u64,
    ) -> bool {
        self.session_id == session_id
            && repo_root == Some(self.repo_root.as_path())
            && action_path == Some(self.action_path.as_str())
            && self.diff_hash == diff_hash
    }
}

/// Click-time target for Stage/Discard actions captured at render time and revalidated against
/// live session state before executing any git command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileActionTarget {
    pub session_id: String,
    pub repo_root: PathBuf,
    pub action_path: String,
    pub diff_hash: u64,
    pub status: GitFileStatus,
}

impl FileActionTarget {
    pub fn armed_key(&self) -> ArmedDiscard {
        ArmedDiscard {
            session_id: self.session_id.clone(),
            repo_root: self.repo_root.clone(),
            action_path: self.action_path.clone(),
            diff_hash: self.diff_hash,
        }
    }
}

/// Minimum delay between arming Discard and accepting a confirming click so a fast
/// double-click cannot both arm and destroy edits.
pub const DISCARD_CONFIRM_MIN_DELAY: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscardClickAction {
    Arm,
    IgnoreTooSoon,
    Confirm,
}

/// Pure two-step Discard click transition with a 400 ms arm-to-confirm guard.
pub fn evaluate_discard_click(
    armed: Option<(&ArmedDiscard, Instant)>,
    candidate: &ArmedDiscard,
    now: Instant,
) -> DiscardClickAction {
    match armed {
        Some((current, armed_at)) if current == candidate => {
            if now.saturating_duration_since(armed_at) < DISCARD_CONFIRM_MIN_DELAY {
                DiscardClickAction::IgnoreTooSoon
            } else {
                DiscardClickAction::Confirm
            }
        }
        _ => DiscardClickAction::Arm,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotActionCheck {
    Matched(DiffFileMeta),
    Disabled(String),
    Changed,
}

/// Verifies an action target against a freshly fetched `WorkingTreeSnapshot` by matching
/// repo root, NUL-derived `action_path`, status, and full diff content hash.
pub fn verify_target_against_snapshot(
    target: &FileActionTarget,
    snap: &WorkingTreeSnapshot,
    for_discard: bool,
) -> SnapshotActionCheck {
    if snap.repo_root.as_ref() != Some(&target.repo_root) {
        return SnapshotActionCheck::Changed;
    }
    if snap.metas.len() != snap.diffs.len() {
        return SnapshotActionCheck::Disabled(PAIRING_MISMATCH_REASON.into());
    }
    for (diff, fm) in snap.diffs.iter().zip(snap.metas.iter()) {
        if fm.action_path.as_deref() == Some(target.action_path.as_str()) {
            let disabled = if for_discard {
                fm.discard_disabled_reason()
            } else {
                fm.stage_disabled_reason()
            };
            if let Some(reason) = disabled {
                return SnapshotActionCheck::Disabled(reason);
            }
            if diff_content_hash(diff) != target.diff_hash || fm.status != target.status {
                return SnapshotActionCheck::Changed;
            }
            return SnapshotActionCheck::Matched(fm.clone());
        }
    }
    // Check whether the file is present with actions disabled (e.g. pairing mismatch or type
    // change) so confirm does not loop on "File changed since review".
    for (diff, fm) in snap.diffs.iter().zip(snap.metas.iter()) {
        if fm.action_path.is_none()
            && (diff.path == target.action_path || fm.display_label == target.action_path)
        {
            if fm.status.is_pairing_mismatch() {
                return SnapshotActionCheck::Disabled(PAIRING_MISMATCH_REASON.into());
            }
            let reason = if for_discard {
                fm.discard_disabled_reason()
            } else {
                fm.stage_disabled_reason()
            }
            .unwrap_or_else(|| PAIRING_MISMATCH_REASON.into());
            return SnapshotActionCheck::Disabled(reason);
        }
    }
    if !snap.metas.is_empty()
        && snap
            .metas
            .iter()
            .all(|fm| fm.action_path.is_none() && fm.status.is_pairing_mismatch())
    {
        return SnapshotActionCheck::Disabled(PAIRING_MISMATCH_REASON.into());
    }
    SnapshotActionCheck::Changed
}

pub fn check_fresh_snapshot_for_action(
    dir: &Path,
    target: &FileActionTarget,
    for_discard: bool,
) -> (WorkingTreeSnapshot, SnapshotActionCheck) {
    let snap = crate::git::working_tree_snapshot(dir);
    let check = verify_target_against_snapshot(target, &snap, for_discard);
    (snap, check)
}

#[derive(Debug)]
pub enum VerifiedDiscardOutcome {
    Discarded(String),
    Changed(WorkingTreeSnapshot),
    Disabled {
        snap: WorkingTreeSnapshot,
        reason: String,
    },
    GitError(anyhow::Error),
}

/// Re-snapshots `dir` immediately before invoking git discard so edits made after the diff
/// was fetched cannot be wiped by a stale confirmation.
pub fn execute_verified_discard(dir: &Path, target: &FileActionTarget) -> VerifiedDiscardOutcome {
    let (snap, check) = check_fresh_snapshot_for_action(dir, target, true);
    match check {
        SnapshotActionCheck::Matched(fresh_meta) => {
            match crate::git::discard_file_changes_with_status(
                &target.repo_root,
                &target.action_path,
                Some(&fresh_meta.status),
            ) {
                Ok(res) => VerifiedDiscardOutcome::Discarded(res.message),
                Err(err) => VerifiedDiscardOutcome::GitError(err),
            }
        }
        SnapshotActionCheck::Disabled(reason) => VerifiedDiscardOutcome::Disabled { snap, reason },
        SnapshotActionCheck::Changed => VerifiedDiscardOutcome::Changed(snap),
    }
}

/// Stable in-memory key for reviewed marks: file path + hash of that file's diff content.
/// When a file's diff changes (including binary index object ids), its hash changes so it becomes unreviewed again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReviewFileKey {
    pub path: String,
    pub content_hash: u64,
}

/// Deterministic 64-bit FNV-1a hash of a `FileDiff`'s content (including binary index object ids).
pub fn diff_content_hash(file: &FileDiff) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x00000100000001B3;

    let mut hash = FNV_OFFSET;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    };

    mix(file.path.as_bytes());
    mix(&[0xff]);
    mix(&(file.added as u64).to_le_bytes());
    mix(&(file.removed as u64).to_le_bytes());
    if let Some(ids) = binary_index_ids(file) {
        mix(&[0xfd]);
        mix(ids.as_bytes());
        mix(&[0x00]);
    }
    for line in &file.lines {
        let tag = match line.kind {
            DiffLineKind::Header => 1u8,
            DiffLineKind::Context => 2u8,
            DiffLineKind::Added => 3u8,
            DiffLineKind::Removed => 4u8,
        };
        mix(&[tag]);
        mix(line.text.as_bytes());
        mix(&[0x00]);
    }
    hash
}

/// Lightweight per-file summary stored for all files in the review; hunks are parsed lazily
/// only for the currently selected file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFileEntry {
    pub display_label: String,
    /// Exact repo-root-relative path from NUL-delimited git output (`-z`); `None` disables mutations.
    pub action_path: Option<String>,
    pub status: GitFileStatus,
    pub added_count: usize,
    pub removed_count: usize,
    pub hunk_count: usize,
    pub is_binary: bool,
    pub content_hash: u64,
}

impl ReviewFileEntry {
    #[allow(dead_code)]
    pub fn from_file_diff(file: &FileDiff) -> Self {
        Self::from_file_diff_with_meta(file, None)
    }

    pub fn from_file_diff_with_meta(file: &FileDiff, meta: Option<&DiffFileMeta>) -> Self {
        let is_binary = is_binary_file_diff(file);
        let hunk_count = count_file_diff_hunks(file);
        let content_hash = diff_content_hash(file);
        let (display_label, action_path, status) = match meta {
            Some(m) => (
                m.display_label.clone(),
                m.action_path.clone(),
                m.status.clone(),
            ),
            None => (
                file.path.clone(),
                None,
                GitFileStatus::Other("missing git status".into()),
            ),
        };
        Self {
            display_label,
            action_path,
            status,
            added_count: file.added,
            removed_count: file.removed,
            hunk_count,
            is_binary,
            content_hash,
        }
    }

    pub fn identity_path(&self) -> &str {
        self.action_path.as_deref().unwrap_or(&self.display_label)
    }

    pub fn review_key(&self) -> ReviewFileKey {
        ReviewFileKey {
            path: self.identity_path().to_string(),
            content_hash: self.content_hash,
        }
    }

    pub fn file_name(&self) -> &str {
        let p = self.identity_path();
        p.rsplit('/').next().unwrap_or(p)
    }

    pub fn dir_path(&self) -> &str {
        match self.identity_path().rsplit_once('/') {
            Some((dir, _)) => dir,
            None => "",
        }
    }

    pub fn added_count(&self) -> usize {
        self.added_count
    }

    pub fn removed_count(&self) -> usize {
        self.removed_count
    }

    pub fn hunk_count(&self) -> usize {
        self.hunk_count
    }

    pub fn stage_disabled_reason(&self) -> Option<String> {
        if let Some(reason) = self.status.stage_disabled_reason() {
            return Some(reason);
        }
        if self.action_path.is_none() {
            return Some("Cannot stage without verified git path".into());
        }
        None
    }

    pub fn discard_disabled_reason(&self) -> Option<String> {
        if let Some(reason) = self.status.discard_disabled_reason() {
            return Some(reason);
        }
        if self.action_path.is_none() {
            return Some("Cannot discard without verified git path".into());
        }
        None
    }
}

/// Computes the vertical scroll distance (positive px from top) to bring `active_hunk_idx`
/// cleanly to the top of the diff scroll viewport.
#[allow(dead_code)]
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
            DiffViewMode::Split => build_split_rows(&hunk.lines).len(),
        };
        let card_h = REVIEW_HUNK_HEADER_H_PX
            + REVIEW_HUNK_BODY_PAD_Y_PX
            + (row_count as f32) * REVIEW_DIFF_LINE_H_PX
            + REVIEW_HUNK_BORDER_PX;
        y += card_h + REVIEW_HUNK_GAP_PX;
    }
    (y - REVIEW_DIFF_TOP_PAD_PX).max(0.0)
}

/// Flat row representation for virtualized diff rendering (`uniform_list`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffVirtualRow {
    HunkHeader {
        hunk_idx: usize,
        total_hunks: usize,
        header: Arc<str>,
    },
    UnifiedLine {
        hunk_idx: usize,
        line: HunkLine,
    },
    SplitLine {
        hunk_idx: usize,
        row: SplitDiffRow,
    },
    HunkSpacer,
}

/// Flattens hunks into uniform-height rows for `uniform_list`, sharing line/header `Arc<str>` text
/// and returning `(rows, hunk_row_indices)` where `hunk_row_indices[h]` is the row index of hunk `h`'s header.
pub fn build_virtual_rows_from_hunks(
    hunks: &[DiffHunk],
    mode: DiffViewMode,
) -> (Vec<DiffVirtualRow>, Vec<usize>) {
    let total_hunks = hunks.len();
    let mut rows = Vec::new();
    let mut hunk_starts = Vec::with_capacity(total_hunks);

    for (hunk_idx, hunk) in hunks.iter().enumerate() {
        if hunk_idx > 0 {
            rows.push(DiffVirtualRow::HunkSpacer);
        }
        hunk_starts.push(rows.len());
        rows.push(DiffVirtualRow::HunkHeader {
            hunk_idx,
            total_hunks,
            header: Arc::clone(&hunk.header),
        });
        match mode {
            DiffViewMode::Unified => {
                for line in &hunk.lines {
                    rows.push(DiffVirtualRow::UnifiedLine {
                        hunk_idx,
                        line: line.clone(),
                    });
                }
            }
            DiffViewMode::Split => {
                for row in build_split_rows(&hunk.lines) {
                    rows.push(DiffVirtualRow::SplitLine { hunk_idx, row });
                }
            }
        }
    }

    (rows, hunk_starts)
}

/// Flattens an `InlineDiff`'s hunks into uniform-height rows for `uniform_list`.
#[allow(dead_code)]
pub fn build_virtual_rows(
    diff: &InlineDiff,
    mode: DiffViewMode,
) -> (Vec<DiffVirtualRow>, Vec<usize>) {
    build_virtual_rows_from_hunks(&diff.hunks, mode)
}

/// Returns the index of the widest row in `rows` (approximated by character count)
/// so `uniform_list::with_width_from_item` measures horizontal overflow from the
/// widest line rather than item 0 (which is always a hunk header).
pub fn widest_virtual_row_index(rows: &[DiffVirtualRow]) -> Option<usize> {
    rows.iter()
        .enumerate()
        .max_by_key(|(_, row)| match row {
            DiffVirtualRow::UnifiedLine { line, .. } => line.text.chars().count() + 12,
            DiffVirtualRow::HunkHeader { header, .. } => header.chars().count() + 16,
            DiffVirtualRow::SplitLine { row, .. } => {
                let l = row.left.as_ref().map_or(0, |x| x.text.chars().count());
                let r = row.right.as_ref().map_or(0, |x| x.text.chars().count());
                l.max(r)
            }
            DiffVirtualRow::HunkSpacer => 0,
        })
        .map(|(idx, _)| idx)
}

#[derive(Debug, Clone, Default)]
struct SessionReviewMemory {
    reviewed_keys: BTreeSet<ReviewFileKey>,
    selected_file_path: Option<String>,
    active_hunk_idx: usize,
}

#[derive(Debug, Clone)]
pub struct ReviewState {
    pub open: bool,
    pub files: Vec<ReviewFileEntry>,
    pub selected_file_idx: usize,
    pub active_hunk_idx: usize,
    pub reviewed_keys: BTreeSet<ReviewFileKey>,
    pub preferred_view_mode: DiffViewMode,
    active_session_id: String,
    session_memory: BTreeMap<String, SessionReviewMemory>,
}

impl Default for ReviewState {
    fn default() -> Self {
        Self::new()
    }
}

impl ReviewState {
    pub fn new() -> Self {
        Self {
            open: false,
            files: Vec::new(),
            selected_file_idx: 0,
            active_hunk_idx: 0,
            reviewed_keys: BTreeSet::new(),
            preferred_view_mode: DiffViewMode::Unified,
            active_session_id: String::new(),
            session_memory: BTreeMap::new(),
        }
    }

    fn save_current_session_memory(&mut self) {
        let entry = SessionReviewMemory {
            reviewed_keys: self.reviewed_keys.clone(),
            selected_file_path: self
                .selected_file()
                .map(|f| f.identity_path().to_string()),
            active_hunk_idx: self.active_hunk_idx,
        };
        self.session_memory
            .insert(self.active_session_id.clone(), entry);
    }

    fn switch_session_if_needed(&mut self, session_id: &str) -> Option<(Option<String>, usize)> {
        if self.active_session_id == session_id {
            return None;
        }
        self.save_current_session_memory();
        self.active_session_id = session_id.to_string();
        self.files.clear();
        self.selected_file_idx = 0;
        self.active_hunk_idx = 0;

        if let Some(mem) = self.session_memory.get(session_id).cloned() {
            self.reviewed_keys = mem.reviewed_keys;
            Some((mem.selected_file_path, mem.active_hunk_idx))
        } else {
            self.reviewed_keys = BTreeSet::new();
            Some((None, 0))
        }
    }

    fn sync_from_diffs_with_hint(
        &mut self,
        diffs: &[FileDiff],
        metas: &[DiffFileMeta],
        prev_path: Option<String>,
        prev_hunk: usize,
        reset_fallback_to_zero: bool,
    ) {
        let aligned = metas.len() == diffs.len();
        self.files = diffs
            .iter()
            .enumerate()
            .map(|(i, file)| {
                let meta = if aligned { metas.get(i) } else { None };
                ReviewFileEntry::from_file_diff_with_meta(file, meta)
            })
            .collect();

        if self.files.is_empty() {
            self.selected_file_idx = 0;
            self.active_hunk_idx = 0;
            return;
        }

        if let Some(path) = prev_path
            && let Some(pos) = self.files.iter().position(|f| f.identity_path() == path)
        {
            self.selected_file_idx = pos;
            let max_hunk = self.files[pos].hunk_count().saturating_sub(1);
            self.active_hunk_idx = prev_hunk.min(max_hunk);
            return;
        }

        self.selected_file_idx = if reset_fallback_to_zero {
            0
        } else {
            self.selected_file_idx.min(self.files.len() - 1)
        };
        self.active_hunk_idx = 0;
    }

    /// Rebuilds the review file list from live `FileDiff`s while preserving the
    /// currently selected file (by path) if it still exists, clamping the active
    /// hunk index, and keeping in-memory reviewed marks intact.
    pub fn sync_from_diffs_with_meta(&mut self, diffs: &[FileDiff], metas: &[DiffFileMeta]) {
        let prev_path = self
            .selected_file()
            .map(|f| f.identity_path().to_string());
        let prev_hunk = self.active_hunk_idx;
        self.sync_from_diffs_with_hint(diffs, metas, prev_path, prev_hunk, false);
    }

    #[allow(dead_code)]
    pub fn sync_from_diffs(&mut self, diffs: &[FileDiff]) {
        self.sync_from_diffs_with_meta(diffs, &[]);
    }

    pub fn sync_from_diffs_for_session_with_meta(
        &mut self,
        session_id: &str,
        diffs: &[FileDiff],
        metas: &[DiffFileMeta],
    ) {
        if let Some((saved_path, saved_hunk)) = self.switch_session_if_needed(session_id) {
            self.sync_from_diffs_with_hint(diffs, metas, saved_path, saved_hunk, true);
        } else {
            self.sync_from_diffs_with_meta(diffs, metas);
        }
    }

    #[allow(dead_code)]
    pub fn sync_from_diffs_for_session(&mut self, session_id: &str, diffs: &[FileDiff]) {
        self.sync_from_diffs_for_session_with_meta(session_id, diffs, &[]);
    }

    #[allow(dead_code)]
    pub fn open_review(&mut self, diffs: &[FileDiff]) {
        self.sync_from_diffs(diffs);
        self.open = true;
    }

    pub fn open_review_for_session_with_meta(
        &mut self,
        session_id: &str,
        diffs: &[FileDiff],
        metas: &[DiffFileMeta],
    ) {
        self.sync_from_diffs_for_session_with_meta(session_id, diffs, metas);
        self.open = true;
    }

    #[allow(dead_code)]
    pub fn open_review_for_session(&mut self, session_id: &str, diffs: &[FileDiff]) {
        self.open_review_for_session_with_meta(session_id, diffs, &[]);
    }

    pub fn close_review(&mut self) -> bool {
        if !self.open {
            return false;
        }
        self.save_current_session_memory();
        self.open = false;
        true
    }

    pub fn prune_sessions(&mut self, live_session_ids: &[String]) {
        self.session_memory
            .retain(|id, _| id.is_empty() || live_session_ids.iter().any(|live| live == id));
    }

    pub fn selected_file(&self) -> Option<&ReviewFileEntry> {
        self.files.get(self.selected_file_idx)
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
        let Some(file) = self.selected_file() else {
            return false;
        };
        let count = file.hunk_count();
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
        if total == 0 || self.files.is_empty() {
            return (0, 0);
        }
        let sel = self.selected_file_idx.min(self.files.len() - 1);
        let prior: usize = self.files[..sel].iter().map(|f| f.hunk_count()).sum();
        let cur_hunks = self.files[sel].hunk_count();
        if cur_hunks == 0 {
            return (prior.min(total), total);
        }
        let current = (prior + self.active_hunk_idx + 1).min(total);
        (current, total)
    }

    pub fn can_prev_change(&self) -> bool {
        if self.files.is_empty() {
            return false;
        }
        self.active_hunk_idx > 0 || self.selected_file_idx > 0
    }

    pub fn can_next_change(&self) -> bool {
        if self.files.is_empty() {
            return false;
        }
        let last_file = self.files.len() - 1;
        let cur_hunks = self
            .selected_file()
            .map(|f| f.hunk_count())
            .unwrap_or(0);
        self.active_hunk_idx + 1 < cur_hunks || self.selected_file_idx < last_file
    }

    pub fn next_change(&mut self) -> bool {
        if self.files.is_empty() {
            return false;
        }
        let cur_hunks = self
            .selected_file()
            .map(|f| f.hunk_count())
            .unwrap_or(0);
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
        if self.files.is_empty() {
            return false;
        }
        if self.active_hunk_idx > 0 {
            self.active_hunk_idx -= 1;
            true
        } else if self.selected_file_idx > 0 {
            self.selected_file_idx -= 1;
            self.active_hunk_idx = self
                .selected_file()
                .map(|f| f.hunk_count().saturating_sub(1))
                .unwrap_or(0);
            true
        } else {
            false
        }
    }

    pub fn is_entry_reviewed(&self, entry: &ReviewFileEntry) -> bool {
        self.reviewed_keys.contains(&entry.review_key())
    }

    pub fn toggle_file_reviewed_at(&mut self, idx: usize) -> bool {
        let Some(key) = self.files.get(idx).map(ReviewFileEntry::review_key) else {
            return false;
        };
        if self.reviewed_keys.contains(&key) {
            self.reviewed_keys.remove(&key);
            false
        } else {
            self.reviewed_keys.insert(key);
            true
        }
    }

    pub fn toggle_selected_reviewed(&mut self) -> bool {
        self.toggle_file_reviewed_at(self.selected_file_idx)
    }

    pub fn reviewed_count(&self) -> usize {
        self.files
            .iter()
            .filter(|f| self.is_entry_reviewed(f))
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
    use crate::git::{parse_file_diff_hunks, parse_unified_diff};

    const SAMPLE_DIFF: &str = "\
diff --git a/src/alpha.rs b/src/alpha.rs
index 1111111..2222222 100644
--- a/src/alpha.rs
+++ b/src/alpha.rs
@@ -1,3 +1,4 @@
 fn a() {
-    old();
+    new();
+    extra();
 }
@@ -20,2 +21,2 @@
 fn b() {
-    x();
+    y();
 }
diff --git a/tests/beta.rs b/tests/beta.rs
index 3333333..4444444 100644
--- a/tests/beta.rs
+++ b/tests/beta.rs
@@ -5,2 +5,3 @@
 #[test]
 fn t() {
+    assert!(true);
 }
";

    #[test]
    fn split_rows_align_context_and_pair_removed_added_runs() {
        let lines = vec![
            HunkLine { old_line: Some(1), new_line: Some(1), kind: HunkLineKind::Context, text: "ctx".into() },
            HunkLine { old_line: Some(2), new_line: None, kind: HunkLineKind::Removed, text: "old1".into() },
            HunkLine { old_line: None, new_line: Some(2), kind: HunkLineKind::Added, text: "new1".into() },
            HunkLine { old_line: None, new_line: Some(3), kind: HunkLineKind::Added, text: "new2".into() },
            HunkLine { old_line: Some(3), new_line: Some(4), kind: HunkLineKind::Context, text: "end".into() },
        ];

        let rows = build_split_rows(&lines);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].left.as_ref().unwrap().text.as_ref(), "ctx");
        assert_eq!(rows[0].right.as_ref().unwrap().text.as_ref(), "ctx");
        assert_eq!(rows[1].left.as_ref().unwrap().text.as_ref(), "old1");
        assert_eq!(rows[1].right.as_ref().unwrap().text.as_ref(), "new1");
        assert!(rows[2].left.is_none());
        assert_eq!(rows[2].right.as_ref().unwrap().text.as_ref(), "new2");
        assert_eq!(rows[3].left.as_ref().unwrap().text.as_ref(), "end");
        assert_eq!(rows[3].right.as_ref().unwrap().text.as_ref(), "end");

        let removed_only = vec![
            HunkLine { old_line: Some(1), new_line: None, kind: HunkLineKind::Removed, text: "a".into() },
            HunkLine { old_line: Some(2), new_line: None, kind: HunkLineKind::Removed, text: "b".into() },
        ];
        let rem_rows = build_split_rows(&removed_only);
        assert_eq!(rem_rows.len(), 2);
        assert!(rem_rows[0].left.is_some() && rem_rows[0].right.is_none());
        assert!(rem_rows[1].left.is_some() && rem_rows[1].right.is_none());
    }

    #[test]
    fn navigation_moves_across_hunks_and_files_and_handles_empty() {
        let mut empty = ReviewState::new();
        assert_eq!(empty.global_hunk_position(), (0, 0));
        assert!(!empty.can_prev_change());
        assert!(!empty.can_next_change());
        assert!(!empty.next_change());
        assert!(!empty.prev_change());

        let diffs = parse_unified_diff(SAMPLE_DIFF);
        let mut review = ReviewState::new();
        review.open_review(&diffs);

        assert_eq!(review.total_files(), 2);
        assert_eq!(review.total_hunks(), 3);
        assert_eq!(review.global_hunk_position(), (1, 3));
        assert!(!review.can_prev_change());
        assert!(review.can_next_change());

        assert!(review.next_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (0, 1));
        assert_eq!(review.global_hunk_position(), (2, 3));

        assert!(review.next_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (1, 0));
        assert_eq!(review.global_hunk_position(), (3, 3));
        assert!(!review.can_next_change());
        assert!(!review.next_change());

        assert!(review.prev_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (0, 1));
        assert!(review.prev_change());
        assert_eq!((review.selected_file_idx, review.active_hunk_idx), (0, 0));
        assert!(!review.prev_change());

        let inline0 = InlineDiff {
            file_path: diffs[0].path.clone(),
            added_count: diffs[0].added,
            removed_count: diffs[0].removed,
            hunks: parse_file_diff_hunks(&diffs[0]),
            is_binary: false,
        };
        assert_eq!(
            compute_hunk_scroll_y(&inline0, DiffViewMode::Unified, 0),
            0.0
        );
        assert!(compute_hunk_scroll_y(&inline0, DiffViewMode::Unified, 1) > 0.0);

        let (rows, hunk_starts) = build_virtual_rows(&inline0, DiffViewMode::Unified);
        assert_eq!(hunk_starts.len(), 2);
        assert_eq!(hunk_starts[0], 0);
        assert!(hunk_starts[1] > 0);
        assert!(matches!(rows[hunk_starts[1]], DiffVirtualRow::HunkHeader { hunk_idx: 1, .. }));
    }

    #[test]
    fn reviewed_marks_survive_reopen_and_reset_when_diff_content_changes() {
        let diffs_v1 = parse_unified_diff(SAMPLE_DIFF);
        let mut review = ReviewState::new();
        review.open_review(&diffs_v1);

        assert_eq!(review.reviewed_count(), 0);
        assert!(review.toggle_file_reviewed_at(0));
        assert!(review.toggle_file_reviewed_at(1));
        assert!(review.all_reviewed());
        assert_eq!(review.reviewed_count(), 2);

        // Close and reopen with identical diffs: marks survive.
        assert!(review.close_review());
        review.open_review(&diffs_v1);
        assert_eq!(review.reviewed_count(), 2);
        assert!(review.all_reviewed());

        // Modify src/alpha.rs diff while leaving tests/beta.rs unchanged.
        let diffs_v2 = parse_unified_diff(
            "\
diff --git a/src/alpha.rs b/src/alpha.rs
index 1111111..9999999 100644
--- a/src/alpha.rs
+++ b/src/alpha.rs
@@ -1,3 +1,4 @@
 fn a() {
-    old();
+    changed_again();
+    extra();
 }
diff --git a/tests/beta.rs b/tests/beta.rs
index 3333333..4444444 100644
--- a/tests/beta.rs
+++ b/tests/beta.rs
@@ -5,2 +5,3 @@
 #[test]
 fn t() {
+    assert!(true);
 }
",
        );

        review.select_file(1);
        review.sync_from_diffs(&diffs_v2);

        // Selected file (tests/beta.rs) is preserved across refresh.
        assert_eq!(review.selected_file_idx, 1);
        assert_eq!(review.selected_file().unwrap().identity_path(), "tests/beta.rs");
        // src/alpha.rs reset to unreviewed because its diff hash changed; tests/beta.rs stayed reviewed.
        assert!(!review.is_entry_reviewed(&review.files[0]));
        assert!(review.is_entry_reviewed(&review.files[1]));
        assert_eq!(review.reviewed_count(), 1);
        assert!(!review.all_reviewed());
    }

    #[test]
    fn split_mode_falls_back_to_unified_below_threshold() {
        let mut review = ReviewState::new();
        assert!(review.set_view_mode(DiffViewMode::Split));
        assert!(ReviewState::split_available(SPLIT_MIN_VIEWPORT_PX));
        assert!(!ReviewState::split_available(SPLIT_MIN_VIEWPORT_PX - 1.0));
        assert_eq!(
            review.effective_view_mode(SPLIT_MIN_VIEWPORT_PX),
            DiffViewMode::Split
        );
        assert_eq!(
            review.effective_view_mode(SPLIT_MIN_VIEWPORT_PX - 100.0),
            DiffViewMode::Unified
        );
    }

    #[test]
    fn widest_virtual_row_picks_longest_code_line_over_hunk_header() {
        let long_line = "x".repeat(240);
        let raw = format!(
            "diff --git a/src/long.rs b/src/long.rs\n\
--- a/src/long.rs\n\
+++ b/src/long.rs\n\
@@ -1,2 +1,2 @@\n\
 short\n\
+{long_line}\n"
        );
        let diffs = parse_unified_diff(&raw);
        let hunks = parse_file_diff_hunks(&diffs[0]);
        let (rows, _) = build_virtual_rows_from_hunks(&hunks, DiffViewMode::Unified);
        // Row 0 is HunkHeader, row 1 is "short", row 2 is the 240-char line.
        assert_eq!(widest_virtual_row_index(&rows), Some(2));
    }

    #[test]
    fn reviewed_keys_and_selected_file_are_scoped_per_session() {
        let diffs_a = parse_unified_diff(SAMPLE_DIFF);
        let diffs_b = parse_unified_diff(SAMPLE_DIFF);
        let mut review = ReviewState::new();

        review.open_review_for_session("sess-a", &diffs_a);
        assert!(review.select_file(1));
        assert!(review.toggle_file_reviewed_at(1));
        assert_eq!(review.reviewed_count(), 1);
        assert!(review.close_review());

        // Opening session B starts fresh with its own selection and reviewed set.
        review.open_review_for_session("sess-b", &diffs_b);
        assert_eq!(review.selected_file_idx, 0);
        assert_eq!(review.reviewed_count(), 0);
        assert!(review.toggle_file_reviewed_at(0));
        assert!(review.close_review());

        // Returning to session A restores session A's selection and reviewed marks.
        review.open_review_for_session("sess-a", &diffs_a);
        assert_eq!(review.selected_file_idx, 1);
        assert_eq!(review.reviewed_count(), 1);
        assert!(review.is_entry_reviewed(&review.files[1]));
        assert!(!review.is_entry_reviewed(&review.files[0]));
    }

    #[test]
    fn binary_file_reviewed_mark_clears_when_binary_revision_changes() {
        let bin_v1 = parse_unified_diff(
            "\
diff --git a/assets/logo.png b/assets/logo.png
index 1111111..2222222 100644
Binary files a/assets/logo.png and b/assets/logo.png differ
",
        );
        let bin_v2 = parse_unified_diff(
            "\
diff --git a/assets/logo.png b/assets/logo.png
index 1111111..3333333 100644
Binary files a/assets/logo.png and b/assets/logo.png differ
",
        );

        assert_ne!(diff_content_hash(&bin_v1[0]), diff_content_hash(&bin_v2[0]));

        let mut review = ReviewState::new();
        review.open_review(&bin_v1);
        assert!(review.files[0].is_binary);
        assert!(review.toggle_file_reviewed_at(0));
        assert!(review.is_entry_reviewed(&review.files[0]));

        // After the binary changes to a new blob id, its reviewed mark must reset.
        review.sync_from_diffs(&bin_v2);
        assert!(!review.is_entry_reviewed(&review.files[0]));
        assert_eq!(review.reviewed_count(), 0);
    }

    #[test]
    fn armed_discard_invalidates_on_session_root_path_or_hash_mismatch() {
        let armed = ArmedDiscard {
            session_id: "sess-1".into(),
            repo_root: PathBuf::from("/repo/a"),
            action_path: "src/lib.rs".into(),
            diff_hash: 0xdead_beef,
        };
        assert!(armed.matches_live(
            "sess-1",
            Some(Path::new("/repo/a")),
            Some("src/lib.rs"),
            0xdead_beef
        ));
        assert!(!armed.matches_live(
            "sess-2",
            Some(Path::new("/repo/a")),
            Some("src/lib.rs"),
            0xdead_beef
        ));
        assert!(!armed.matches_live(
            "sess-1",
            Some(Path::new("/repo/b")),
            Some("src/lib.rs"),
            0xdead_beef
        ));
        assert!(!armed.matches_live(
            "sess-1",
            Some(Path::new("/repo/a")),
            Some("src/other.rs"),
            0xdead_beef
        ));
        assert!(!armed.matches_live(
            "sess-1",
            Some(Path::new("/repo/a")),
            Some("src/lib.rs"),
            0xcafe_babe
        ));
    }

    #[test]
    fn review_entry_carries_status_and_disables_discard_for_unsafe_or_unverified_entries() {
        let diffs = parse_unified_diff(SAMPLE_DIFF);
        let unverified = ReviewFileEntry::from_file_diff(&diffs[0]);
        assert!(unverified.discard_disabled_reason().is_some());

        let rename_meta = DiffFileMeta {
            action_path: Some("src/new.rs".into()),
            display_label: "src/old.rs → src/new.rs".into(),
            status: GitFileStatus::Renamed {
                old_path: "src/old.rs".into(),
            },
        };
        let rename_entry = ReviewFileEntry::from_file_diff_with_meta(&diffs[0], Some(&rename_meta));
        assert_eq!(rename_entry.action_path.as_deref(), Some("src/new.rs"));
        assert_eq!(rename_entry.display_label, "src/old.rs → src/new.rs");
        assert!(rename_entry.discard_disabled_reason().is_none());

        let unmerged_meta = DiffFileMeta {
            action_path: Some("src/conflict.rs".into()),
            display_label: "src/conflict.rs".into(),
            status: GitFileStatus::Other("unmerged conflict".into()),
        };
        let unmerged_entry =
            ReviewFileEntry::from_file_diff_with_meta(&diffs[0], Some(&unmerged_meta));
        assert!(unmerged_entry.discard_disabled_reason().is_some());
    }

    #[test]
    fn virtual_rows_share_backing_text_via_arc() {
        let diffs = parse_unified_diff(SAMPLE_DIFF);
        let hunks = parse_file_diff_hunks(&diffs[0]);
        let (rows, _) = build_virtual_rows_from_hunks(&hunks, DiffViewMode::Split);

        let DiffVirtualRow::HunkHeader { header, .. } = &rows[0] else {
            panic!("expected hunk header");
        };
        assert!(Arc::ptr_eq(header, &hunks[0].header));

        let DiffVirtualRow::SplitLine { row, .. } = &rows[1] else {
            panic!("expected split context row");
        };
        let left = row.left.as_ref().unwrap();
        let right = row.right.as_ref().unwrap();
        assert!(Arc::ptr_eq(&left.text, &hunks[0].lines[0].text));
        assert!(Arc::ptr_eq(&left.text, &right.text));
    }

    #[test]
    fn discard_click_requires_400ms_delay_between_arm_and_confirm() {
        let target_a = ArmedDiscard {
            session_id: "sess-1".into(),
            repo_root: PathBuf::from("/repo/a"),
            action_path: "src/a.rs".into(),
            diff_hash: 111,
        };
        let target_b = ArmedDiscard {
            session_id: "sess-1".into(),
            repo_root: PathBuf::from("/repo/a"),
            action_path: "src/b.rs".into(),
            diff_hash: 222,
        };
        let t0 = Instant::now();

        assert_eq!(evaluate_discard_click(None, &target_a, t0), DiscardClickAction::Arm);
        assert_eq!(
            evaluate_discard_click(Some((&target_a, t0)), &target_a, t0),
            DiscardClickAction::IgnoreTooSoon
        );
        assert_eq!(
            evaluate_discard_click(
                Some((&target_a, t0)),
                &target_a,
                t0 + Duration::from_millis(399),
            ),
            DiscardClickAction::IgnoreTooSoon
        );
        assert_eq!(
            evaluate_discard_click(
                Some((&target_a, t0)),
                &target_a,
                t0 + Duration::from_millis(400),
            ),
            DiscardClickAction::Confirm
        );
        assert_eq!(
            evaluate_discard_click(
                Some((&target_a, t0)),
                &target_b,
                t0 + Duration::from_millis(50),
            ),
            DiscardClickAction::Arm
        );
    }

    #[test]
    fn stale_discard_and_stage_checks_refuse_after_newer_file_edit() {
        let dir = std::env::temp_dir()
            .join(format!("mu-review-stale-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());

        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };

        run_git(&["init", "-q"]);
        run_git(&["config", "user.name", "Mu Test"]);
        run_git(&["config", "user.email", "mu@example.com"]);
        run_git(&["config", "core.autocrlf", "false"]);

        std::fs::write(dir.join("notes.txt"), "v1\n").unwrap();
        run_git(&["add", "notes.txt"]);
        run_git(&["commit", "-q", "-m", "init"]);

        // First edit reviewed and armed.
        std::fs::write(dir.join("notes.txt"), "v2 reviewed\n").unwrap();
        let snap1 = crate::git::working_tree_snapshot(&dir);
        let repo_root = snap1.repo_root.clone().expect("repo root");
        assert_eq!(snap1.diffs.len(), 1);
        let stale_target = FileActionTarget {
            session_id: "sess-1".into(),
            repo_root: repo_root.clone(),
            action_path: snap1.metas[0].action_path.clone().unwrap(),
            diff_hash: diff_content_hash(&snap1.diffs[0]),
            status: snap1.metas[0].status.clone(),
        };

        // Newer edit lands on disk after the diff was fetched and armed.
        std::fs::write(dir.join("notes.txt"), "v3 newer unreviewed work\n").unwrap();

        // Confirming Discard with the stale target must refuse and preserve the newer edit.
        let outcome = execute_verified_discard(&dir, &stale_target);
        let VerifiedDiscardOutcome::Changed(fresh_snap) = outcome else {
            panic!("expected stale discard to return Changed, got {outcome:?}");
        };
        assert_eq!(
            std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
            "v3 newer unreviewed work\n"
        );
        assert_eq!(fresh_snap.diffs.len(), 1);
        assert_ne!(diff_content_hash(&fresh_snap.diffs[0]), stale_target.diff_hash);

        // Stage check against the stale target must also detect the change.
        let (_, stage_check) = check_fresh_snapshot_for_action(&dir, &stale_target, false);
        assert_eq!(stage_check, SnapshotActionCheck::Changed);

        // Once re-targeted from the fresh snapshot, Discard succeeds and restores HEAD.
        let fresh_target = FileActionTarget {
            session_id: "sess-1".into(),
            repo_root,
            action_path: fresh_snap.metas[0].action_path.clone().unwrap(),
            diff_hash: diff_content_hash(&fresh_snap.diffs[0]),
            status: fresh_snap.metas[0].status.clone(),
        };
        assert!(matches!(
            execute_verified_discard(&dir, &fresh_target),
            VerifiedDiscardOutcome::Discarded(_)
        ));
        assert_eq!(std::fs::read_to_string(dir.join("notes.txt")).unwrap(), "v1\n");
    }

    #[test]
    fn pairing_mismatch_on_confirm_reports_cannot_verify_instead_of_changed() {
        let diffs = parse_unified_diff(SAMPLE_DIFF);
        let target = FileActionTarget {
            session_id: "sess-1".into(),
            repo_root: PathBuf::from("/repo/a"),
            action_path: "src/alpha.rs".into(),
            diff_hash: diff_content_hash(&diffs[0]),
            status: GitFileStatus::Modified,
        };

        let mismatched_snap = WorkingTreeSnapshot {
            raw: SAMPLE_DIFF.into(),
            repo_root: Some(PathBuf::from("/repo/a")),
            diffs: vec![diffs[0].clone()],
            metas: vec![DiffFileMeta {
                action_path: None,
                display_label: "src/alpha.rs".into(),
                status: GitFileStatus::Other(PAIRING_MISMATCH_REASON.into()),
            }],
        };

        assert_eq!(
            verify_target_against_snapshot(&target, &mismatched_snap, true),
            SnapshotActionCheck::Disabled(
                "Cannot verify this file against git; use git directly".into()
            )
        );
        assert_eq!(
            verify_target_against_snapshot(&target, &mismatched_snap, false),
            SnapshotActionCheck::Disabled(
                "Cannot verify this file against git; use git directly".into()
            )
        );

        let type_change_snap = WorkingTreeSnapshot {
            raw: SAMPLE_DIFF.into(),
            repo_root: Some(PathBuf::from("/repo/a")),
            diffs: vec![diffs[0].clone()],
            metas: vec![DiffFileMeta {
                action_path: None,
                display_label: "src/alpha.rs".into(),
                status: GitFileStatus::Other(crate::git::TYPE_CHANGE_REASON.into()),
            }],
        };
        assert_eq!(
            verify_target_against_snapshot(&target, &type_change_snap, true),
            SnapshotActionCheck::Disabled("type change: use git directly".into())
        );
    }
}
