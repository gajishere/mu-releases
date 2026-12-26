use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{
    AnyElement, Context, Div, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ListHorizontalSizingBehavior, MouseButton, ParentElement as _, Pixels, Point,
    Rgba, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled,
    UniformListScrollHandle, Window,
    component::{StyledExt as _, scroll::ScrollableElement as _, tooltip::Tooltip},
    div, prelude::FluentBuilder as _, px, svg, uniform_list,
};

use super::MuApp;
use super::review_comments::{LineComment, Pick};
use gpui_kit::Focusable as _;
use crate::model::Session;
use crate::git::{
    self, DiffFileMeta, DiffHunk, HunkLine, HunkLineKind, parse_file_diff_hunks,
};
use crate::model::FileDiff;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{BadgeTone, chrome_pill, kbd_chip, status_badge};
use crate::ui::review::{
    ArmedDiscard, DiffViewMode, DiffVirtualRow, DiscardClickAction, FileActionTarget,
    REVIEW_VIRTUAL_ROW_H_PX, ReviewState, SnapshotActionCheck, VerifiedDiscardOutcome,
    build_virtual_rows_from_hunks, check_fresh_snapshot_for_action, diff_content_hash,
    evaluate_discard_click, execute_verified_discard, widest_virtual_row_index,
};

#[derive(Debug, Clone, Default)]
pub(crate) struct SessionDiffMeta {
    pub repo_root: Option<PathBuf>,
    pub metas: Vec<DiffFileMeta>,
}

/// Encapsulates all UI state for the full-stage Changes review view so `MuApp`
/// only needs a single `review` field.
pub(crate) struct ReviewController {
    pub state: ReviewState,
    pub focus_handle: FocusHandle,
    pub diff_scroll_handle: UniformListScrollHandle,
    pub diff_split_left_scroll_handle: UniformListScrollHandle,
    pub diff_split_right_scroll_handle: UniformListScrollHandle,
    last_split_scroll_y: Pixels,
    pub open_session_id: Option<String>,
    pub saved_flight_scroll_offset: Option<(String, Point<Pixels>)>,
    pub pending_flight_scroll_restore: Option<(String, Point<Pixels>)>,
    pub pending_discard: Option<(ArmedDiscard, Instant)>,
    pub session_diff_meta: HashMap<String, SessionDiffMeta>,
    /// The changes of the last turn while those are shown instead of all uncommitted ones.
    pub turn: Option<Arc<Vec<FileDiff>>>,
    pub pick: Option<Pick>,
    /// The picked lines in the diff drawer: the file's content hash, the first and the last line picked.
    pub drawer_pick: Option<(u64, usize, usize)>,
    /// The session and lines the comment being written is about.
    pub draft: Option<(String, LineComment)>,
    /// Comments not sent yet, by session.
    pub comments: HashMap<String, Vec<LineComment>>,
    last_synced_quick_sig: u64,
    last_synced_fingerprint: u64,
    cached_hunks_key: Option<(usize, u64)>,
    cached_hunks: Arc<[DiffHunk]>,
    cached_rows_key: Option<(usize, DiffViewMode, u64)>,
    cached_rows: Arc<Vec<DiffVirtualRow>>,
    cached_hunk_starts: Vec<usize>,
    cached_widest_row_idx: Option<usize>,
    cached_split_widest_left_idx: Option<usize>,
    cached_split_widest_right_idx: Option<usize>,
}

impl ReviewController {
    pub fn new(focus_handle: FocusHandle) -> Self {
        Self {
            state: ReviewState::new(),
            focus_handle,
            diff_scroll_handle: UniformListScrollHandle::new(),
            diff_split_left_scroll_handle: UniformListScrollHandle::new(),
            diff_split_right_scroll_handle: UniformListScrollHandle::new(),
            last_split_scroll_y: px(0.),
            open_session_id: None,
            saved_flight_scroll_offset: None,
            pending_flight_scroll_restore: None,
            pending_discard: None,
            session_diff_meta: HashMap::new(),
            turn: None,
            pick: None,
            drawer_pick: None,
            draft: None,
            comments: HashMap::new(),
            last_synced_quick_sig: 0,
            last_synced_fingerprint: 0,
            cached_hunks_key: None,
            cached_hunks: Arc::from([]),
            cached_rows_key: None,
            cached_rows: Arc::new(Vec::new()),
            cached_hunk_starts: Vec::new(),
            cached_widest_row_idx: None,
            cached_split_widest_left_idx: None,
            cached_split_widest_right_idx: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.state.open
    }

    fn invalidate_cache(&mut self) {
        self.cached_hunks_key = None;
        self.cached_rows_key = None;
    }

    /// Reads the shown changes again on the next render.
    pub fn reload(&mut self) {
        self.last_synced_quick_sig = 0;
        self.last_synced_fingerprint = 0;
    }

    /// The rows on screen, and how they are laid out.
    pub fn shown_rows(&self) -> (Arc<Vec<DiffVirtualRow>>, Option<DiffViewMode>) {
        (self.cached_rows.clone(), self.cached_rows_key.map(|k| k.1))
    }

    /// The picked lines, unless the file, its content or the layout changed since.
    pub fn live_pick(&self) -> Option<Pick> {
        self.pick.filter(|p| self.cached_rows_key == Some((p.file, p.mode, p.content_hash)))
    }

    /// Lazily parses hunks and flattens virtual rows for ONLY the currently selected file.
    fn ensure_virtual_rows(
        &mut self,
        selected_diff: Option<&FileDiff>,
        mode: DiffViewMode,
    ) -> (Arc<Vec<DiffVirtualRow>>, usize, Option<usize>) {
        let Some(entry) = self.state.selected_file() else {
            self.cached_hunks_key = None;
            self.cached_hunks = Arc::from([]);
            self.cached_rows_key = None;
            self.cached_rows = Arc::new(Vec::new());
            self.cached_hunk_starts.clear();
            self.cached_widest_row_idx = None;
            self.cached_split_widest_left_idx = None;
            self.cached_split_widest_right_idx = None;
            return (self.cached_rows.clone(), 0, None);
        };
        let hunk_key = (self.state.selected_file_idx, entry.content_hash);
        if self.cached_hunks_key != Some(hunk_key) {
            let parsed = selected_diff
                .map(parse_file_diff_hunks)
                .unwrap_or_default();
            self.cached_hunks = Arc::from(parsed);
            self.cached_hunks_key = Some(hunk_key);
            self.cached_rows_key = None;
        }
        let row_key = (self.state.selected_file_idx, mode, entry.content_hash);
        if self.cached_rows_key != Some(row_key) {
            let (rows, starts) = build_virtual_rows_from_hunks(&self.cached_hunks, mode);
            self.cached_widest_row_idx = if mode == DiffViewMode::Unified {
                widest_unified_row_index(&rows).or_else(|| widest_virtual_row_index(&rows))
            } else {
                widest_virtual_row_index(&rows)
            };
            let (split_l, split_r) = if mode == DiffViewMode::Split {
                widest_split_column_indices(&rows)
            } else {
                (None, None)
            };
            self.cached_split_widest_left_idx = split_l;
            self.cached_split_widest_right_idx = split_r;
            self.cached_rows = Arc::new(rows);
            self.cached_hunk_starts = starts;
            self.cached_rows_key = Some(row_key);
        }
        let target_row = self
            .cached_hunk_starts
            .get(self.state.active_hunk_idx)
            .copied()
            .unwrap_or(0);
        (
            self.cached_rows.clone(),
            target_row,
            self.cached_widest_row_idx,
        )
    }
}

/// Cheap O(files) signature of a session's diff slice using buffer pointers, repo root,
/// and per-file metadata (no per-line text hashing). Because `Session.diffs` is always
/// replaced with a freshly allocated `Vec` before the previous `Vec` is dropped,
/// unchanged renders match in O(files) and skip `diffs_fingerprint`.
pub(super) fn diffs_quick_sig(
    session_id: &str,
    diffs: &[FileDiff],
    meta: Option<&SessionDiffMeta>,
) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x00000100000001B3;
    let mut h = FNV_OFFSET;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV_PRIME);
        }
    };
    mix(session_id.as_bytes());
    mix(&[0xff]);
    if let Some(m) = meta {
        if let Some(root) = &m.repo_root {
            mix(root.to_string_lossy().as_bytes());
        }
        mix(&[0xfc]);
        mix(&(m.metas.as_ptr() as usize as u64).to_le_bytes());
        mix(&(m.metas.len() as u64).to_le_bytes());
    }
    mix(&(diffs.as_ptr() as usize as u64).to_le_bytes());
    mix(&(diffs.len() as u64).to_le_bytes());
    for file in diffs {
        mix(file.path.as_bytes());
        mix(&[0xfe]);
        mix(&(file.added as u64).to_le_bytes());
        mix(&(file.removed as u64).to_le_bytes());
        mix(&(file.lines.as_ptr() as usize as u64).to_le_bytes());
        mix(&(file.lines.len() as u64).to_le_bytes());
    }
    h
}

/// What the review shows: everything uncommitted, or only the last turn, which has no staging
/// and keeps its own reviewed marks.
fn shown_changes<'a>(
    sess: &'a Session,
    turn: Option<&'a Vec<FileDiff>>,
    metas: &'a HashMap<String, SessionDiffMeta>,
) -> (String, &'a [FileDiff], Option<&'a SessionDiffMeta>) {
    match turn {
        Some(diffs) => (format!("{}#turn", sess.id), diffs, None),
        None => (sess.id.clone(), &sess.diffs, metas.get(&sess.id)),
    }
}

fn diffs_fingerprint(
    session_id: &str,
    diffs: &[FileDiff],
    meta: Option<&SessionDiffMeta>,
) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x00000100000001B3;
    let mut h = FNV_OFFSET;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV_PRIME);
        }
    };
    mix(session_id.as_bytes());
    mix(&[0xff]);
    if let Some(m) = meta {
        if let Some(root) = &m.repo_root {
            mix(root.to_string_lossy().as_bytes());
        }
        mix(&[0xfc]);
        for fm in &m.metas {
            if let Some(ap) = &fm.action_path {
                mix(ap.as_bytes());
            }
            mix(&[0xfb]);
            mix(fm.status.badge_label().as_bytes());
            if let git::GitFileStatus::Other(reason) = &fm.status {
                mix(&[0xfa]);
                mix(reason.as_bytes());
            }
        }
    }
    mix(&(diffs.len() as u64).to_le_bytes());
    for file in diffs {
        mix(&diff_content_hash(file).to_le_bytes());
    }
    h
}

impl MuApp {
    pub(crate) fn store_session_diff_meta(
        &mut self,
        session_id: &str,
        repo_root: Option<PathBuf>,
        metas: Vec<DiffFileMeta>,
    ) {
        self.review
            .session_diff_meta
            .insert(session_id.to_string(), SessionDiffMeta { repo_root, metas });
        self.revalidate_pending_discard();
    }

    pub(crate) fn revalidate_pending_discard(&mut self) {
        let Some((armed, _)) = self.review.pending_discard.as_ref() else {
            return;
        };
        let sess = if self.sessions.is_empty() {
            &self.draft_session
        } else {
            &self.sessions[self.active_session_idx.min(self.sessions.len() - 1)]
        };
        let still_valid = self
            .review
            .session_diff_meta
            .get(&sess.id)
            .filter(|meta| meta.metas.len() == sess.diffs.len())
            .is_some_and(|meta| {
                let repo_root = meta.repo_root.as_deref();
                sess.diffs.iter().zip(meta.metas.iter()).any(|(diff, fm)| {
                    fm.discard_disabled_reason().is_none()
                        && armed.matches_live(
                            &sess.id,
                            repo_root,
                            fm.action_path.as_deref(),
                            diff_content_hash(diff),
                        )
                })
            });
        if !still_valid {
            self.review.pending_discard = None;
        }
    }

    pub(crate) fn is_discard_armed(&self, target: &FileActionTarget) -> bool {
        self.review
            .pending_discard
            .as_ref()
            .is_some_and(|(armed, _)| armed == &target.armed_key())
    }

    pub(crate) fn apply_snapshot_to_active_session(&mut self, snap: git::WorkingTreeSnapshot) {
        let sid = {
            let sess = self.active_session_mut();
            sess.diffs = snap.diffs;
            sess.id.clone()
        };
        self.review.last_synced_quick_sig = 0;
        self.store_session_diff_meta(&sid, snap.repo_root, snap.metas);
    }

    pub(crate) fn file_diff_meta_for_active(&self, file_idx: usize) -> Option<&DiffFileMeta> {
        let sess = self.active_session();
        let meta = self.review.session_diff_meta.get(&sess.id)?;
        if meta.metas.len() != sess.diffs.len() {
            return None;
        }
        meta.metas.get(file_idx)
    }

    pub(crate) fn build_file_action_target(&self, file_idx: usize) -> Option<FileActionTarget> {
        let diff_hash = diff_content_hash(self.active_session().diffs.get(file_idx)?);
        self.file_action_target(file_idx, diff_hash)
    }

    /// `diff_hash` is the file's `diff_content_hash`.
    pub(super) fn file_action_target(
        &self,
        file_idx: usize,
        diff_hash: u64,
    ) -> Option<FileActionTarget> {
        if self.review.shows_turn() {
            return None;
        }
        let sess = self.active_session();
        let session_meta = self.review.session_diff_meta.get(&sess.id)?;
        if session_meta.metas.len() != sess.diffs.len() {
            return None;
        }
        let repo_root = session_meta.repo_root.clone()?;
        let file_meta = session_meta.metas.get(file_idx)?;
        let action_path = file_meta.action_path.clone()?;
        Some(FileActionTarget {
            session_id: sess.id.clone(),
            repo_root,
            action_path,
            diff_hash,
            status: file_meta.status.clone(),
        })
    }

    /// Revalidates a click-time action target against live session state and the live working
    /// folder's git repo root.
    fn revalidate_live_action_target(
        &self,
        target: &FileActionTarget,
        for_discard: bool,
    ) -> SnapshotActionCheck {
        let sess = self.active_session();
        if sess.id != target.session_id || !sess.has_folder() {
            return SnapshotActionCheck::Changed;
        }
        let Some(session_meta) = self.review.session_diff_meta.get(&sess.id) else {
            return SnapshotActionCheck::Changed;
        };
        if session_meta.repo_root.as_ref() != Some(&target.repo_root) {
            return SnapshotActionCheck::Changed;
        }
        if session_meta.metas.len() != sess.diffs.len() {
            // Stale session state, not a pairing problem: Changed triggers the refresh that fixes it.
            return SnapshotActionCheck::Changed;
        }
        // Confirm the active session's current working_dir still resolves to the exact same repo root.
        let Ok(live_root) = git::resolve_repo_root(&PathBuf::from(&sess.working_dir)) else {
            return SnapshotActionCheck::Changed;
        };
        if live_root != target.repo_root {
            return SnapshotActionCheck::Changed;
        }
        for (diff, fm) in sess.diffs.iter().zip(session_meta.metas.iter()) {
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
        for (diff, fm) in sess.diffs.iter().zip(session_meta.metas.iter()) {
            if fm.action_path.is_none()
                && (diff.path == target.action_path || fm.display_label == target.action_path)
            {
                if fm.status.is_pairing_mismatch() {
                    return SnapshotActionCheck::Disabled(git::PAIRING_MISMATCH_REASON.into());
                }
                let reason = if for_discard {
                    fm.discard_disabled_reason()
                } else {
                    fm.stage_disabled_reason()
                }
                .unwrap_or_else(|| git::PAIRING_MISMATCH_REASON.into());
                return SnapshotActionCheck::Disabled(reason);
            }
        }
        if !session_meta.metas.is_empty()
            && session_meta
                .metas
                .iter()
                .all(|fm| fm.action_path.is_none() && fm.status.is_pairing_mismatch())
        {
            return SnapshotActionCheck::Disabled(git::PAIRING_MISMATCH_REASON.into());
        }
        SnapshotActionCheck::Changed
    }

    pub(crate) fn handle_stage_action_click(
        &mut self,
        target: FileActionTarget,
        cx: &mut Context<Self>,
    ) {
        self.review.pending_discard = None;
        match self.revalidate_live_action_target(&target, false) {
            SnapshotActionCheck::Matched(_) => {}
            SnapshotActionCheck::Disabled(reason) => {
                self.status_notice = Some(reason);
                cx.notify();
                return;
            }
            SnapshotActionCheck::Changed => {
                self.status_notice =
                    Some("File changed since review; check it and click Stage again".into());
                self.review.last_synced_quick_sig = 0;
                self.refresh_diff(cx);
                return;
            }
        }
        let dir = PathBuf::from(&self.active_session().working_dir);
        let (snap, check) = check_fresh_snapshot_for_action(&dir, &target, false);
        match check {
            SnapshotActionCheck::Matched(_) => {
                self.review.last_synced_quick_sig = 0;
                self.git_stage_file_at(target.repo_root, target.action_path, cx);
            }
            SnapshotActionCheck::Disabled(reason) => {
                self.apply_snapshot_to_active_session(snap);
                self.status_notice = Some(reason);
                cx.notify();
            }
            SnapshotActionCheck::Changed => {
                self.apply_snapshot_to_active_session(snap);
                self.status_notice =
                    Some("File changed since review; check it and click Stage again".into());
                cx.notify();
            }
        }
    }

    pub(crate) fn handle_discard_action_click(
        &mut self,
        target: FileActionTarget,
        cx: &mut Context<Self>,
    ) {
        match self.revalidate_live_action_target(&target, true) {
            SnapshotActionCheck::Matched(_) => {}
            SnapshotActionCheck::Disabled(reason) => {
                self.review.pending_discard = None;
                self.status_notice = Some(reason);
                cx.notify();
                return;
            }
            SnapshotActionCheck::Changed => {
                self.review.pending_discard = None;
                self.status_notice =
                    Some("File changed since review; check it and click Discard again".into());
                self.review.last_synced_quick_sig = 0;
                self.refresh_diff(cx);
                return;
            }
        }

        let candidate = target.armed_key();
        let now = Instant::now();
        let armed_ref = self
            .review
            .pending_discard
            .as_ref()
            .map(|(key, at)| (key, *at));
        match evaluate_discard_click(armed_ref, &candidate, now) {
            DiscardClickAction::Arm => {
                self.review.pending_discard = Some((candidate, now));
                cx.notify();
            }
            DiscardClickAction::IgnoreTooSoon => {}
            DiscardClickAction::Confirm => {
                self.review.pending_discard = None;
                let dir = PathBuf::from(&self.active_session().working_dir);
                match execute_verified_discard(&dir, &target) {
                    VerifiedDiscardOutcome::Discarded(msg) => {
                        self.review.last_synced_quick_sig = 0;
                        self.status_notice = Some(msg);
                        self.refresh_diff(cx);
                    }
                    VerifiedDiscardOutcome::Changed(snap) => {
                        self.apply_snapshot_to_active_session(snap);
                        self.status_notice = Some(
                            "File changed since review; check it and click Discard again".into(),
                        );
                        cx.notify();
                    }
                    VerifiedDiscardOutcome::Disabled { snap, reason } => {
                        self.apply_snapshot_to_active_session(snap);
                        self.status_notice = Some(reason);
                        cx.notify();
                    }
                    VerifiedDiscardOutcome::GitError(err) => {
                        self.status_notice = Some(err.to_string());
                        cx.notify();
                    }
                }
            }
        }
    }

    /// Reconciles review state with the active session at the start of `render`:
    /// - Closes the review immediately if the active session changed or was deleted,
    ///   discarding any saved transcript scroll offset from the old session.
    /// - Prunes per-session review memory and diff metadata for deleted sessions.
    /// - Revalidates any armed discard confirmation (including for the Ctrl+D diff drawer).
    /// - Restores the saved transcript scroll offset only when returning to the
    ///   same session that opened the review.
    pub(crate) fn reconcile_review_for_active_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_sid = self.active_session().id.clone();

        if self.review.state.open
            && self.review.open_session_id.as_deref() != Some(active_sid.as_str())
        {
            self.review.state.close_review();
            self.review.open_session_id = None;
            self.review.turn = None;
            self.review.pick = None;
            self.review.pending_discard = None;
            self.review.saved_flight_scroll_offset = None;
            self.review.pending_flight_scroll_restore = None;
            self.pending_scroll_bottom = true;
            self.flight_scroll_handle.scroll_to_bottom();
        }

        let live_ids: Vec<String> = if self.sessions.is_empty() {
            vec![self.draft_session.id.clone()]
        } else {
            self.sessions.iter().map(|s| s.id.clone()).collect()
        };
        self.review.state.prune_sessions(&live_ids);
        self.review
            .session_diff_meta
            .retain(|id, _| live_ids.iter().any(|live| live == id));
        self.review.comments.retain(|id, _| live_ids.iter().any(|live| live == id));
        self.revalidate_pending_discard();

        if self.review.state.open || self.review.pending_flight_scroll_restore.is_some() {
            self.clear_approval_arm_state();
        }
        if self.review.state.open {
            return;
        }
        if let Some((saved_sid, saved_offset)) = self.review.pending_flight_scroll_restore.take() {
            if saved_sid == active_sid {
                self.flight_scroll_handle.set_offset(saved_offset);
                let h = self.flight_scroll_handle.clone();
                let weak = cx.weak_entity();
                window.defer(cx, move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if this.active_session().id == saved_sid {
                            h.set_offset(saved_offset);
                            cx.notify();
                        }
                    });
                });
            } else {
                self.pending_scroll_bottom = true;
                self.flight_scroll_handle.scroll_to_bottom();
            }
        }
    }

    /// Keeps the open review synchronized with live `Session.diffs` without cloning
    /// diffs or hashing every diff line on steady-state renders.
    pub(crate) fn sync_review_if_open(&mut self) {
        if !self.review.state.open {
            return;
        }
        let sess = if self.sessions.is_empty() {
            &self.draft_session
        } else {
            &self.sessions[self.active_session_idx.min(self.sessions.len() - 1)]
        };
        let turn = self.review.turn.clone();
        let (view_id, diffs, meta) = shown_changes(sess, turn.as_deref(), &self.review.session_diff_meta);
        let quick_sig = diffs_quick_sig(&view_id, diffs, meta);
        if quick_sig == self.review.last_synced_quick_sig {
            return;
        }
        let fp = diffs_fingerprint(&view_id, diffs, meta);
        self.review.last_synced_quick_sig = quick_sig;
        if fp != self.review.last_synced_fingerprint {
            let metas = meta.map(|m| m.metas.as_slice()).unwrap_or(&[]);
            self.review
                .state
                .sync_from_diffs_for_session_with_meta(&view_id, diffs, metas);
            self.review.last_synced_fingerprint = fp;
            self.review.invalidate_cache();
            self.revalidate_pending_discard();
        }
    }

    pub(crate) fn open_changes_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review.state.open {
            return;
        }
        let sid = self.active_session().id.clone();
        self.review.saved_flight_scroll_offset =
            Some((sid.clone(), self.flight_scroll_handle.offset()));
        self.review.pending_flight_scroll_restore = None;
        self.review.pending_discard = None;
        self.review.turn = None;
        self.review.pick = None;
        self.clear_suggestions();
        self.selected_node_id = None;
        self.palette_open = false;
        self.palette_state.close();
        let diff_was_open = self.diff_open;
        self.diff_open = false;
        self.note_diff_open_change(diff_was_open);

        // Disjoint borrow of active session diffs and review controller avoids cloning all diffs.
        {
            let sess = if self.sessions.is_empty() {
                &self.draft_session
            } else {
                &self.sessions[self.active_session_idx.min(self.sessions.len() - 1)]
            };
            let meta = self.review.session_diff_meta.get(&sess.id);
            let quick_sig = diffs_quick_sig(&sess.id, &sess.diffs, meta);
            let fp = diffs_fingerprint(&sess.id, &sess.diffs, meta);
            let metas = meta.map(|m| m.metas.as_slice()).unwrap_or(&[]);
            self.review
                .state
                .open_review_for_session_with_meta(&sess.id, &sess.diffs, metas);
            self.review.open_session_id = Some(sid);
            self.review.last_synced_quick_sig = quick_sig;
            self.review.last_synced_fingerprint = fp;
            self.review.invalidate_cache();
        }

        self.scroll_review_to_active_hunk(window);
        window.focus(&self.review.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn close_changes_review(&mut self, cx: &mut Context<Self>) {
        if !self.review.state.close_review() {
            return;
        }
        self.review.open_session_id = None;
        self.review.pending_discard = None;
        let active_sid = self.active_session().id.clone();
        if let Some((saved_sid, saved_offset)) = self.review.saved_flight_scroll_offset.take() {
            if saved_sid == active_sid {
                self.flight_scroll_handle.set_offset(saved_offset);
                self.review.pending_flight_scroll_restore = Some((saved_sid, saved_offset));
            } else {
                self.review.pending_flight_scroll_restore = None;
                self.pending_scroll_bottom = true;
                self.flight_scroll_handle.scroll_to_bottom();
            }
        }
        cx.notify();
    }

    pub(crate) fn cancel_pending_review_discard(&mut self, cx: &mut Context<Self>) -> bool {
        if self.review.pending_discard.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    fn scroll_review_to_active_hunk(&mut self, window: &Window) {
        let viewport_w: f32 = self.workspace_w(window);
        let mode = self.review.state.effective_view_mode(viewport_w);
        let sess = if self.sessions.is_empty() {
            &self.draft_session
        } else {
            &self.sessions[self.active_session_idx.min(self.sessions.len() - 1)]
        };
        let turn = self.review.turn.clone();
        let diffs = turn.as_deref().unwrap_or(&sess.diffs);
        let selected_diff = diffs.get(self.review.state.selected_file_idx);
        let (_, target_row, _) = self.review.ensure_virtual_rows(selected_diff, mode);
        // Only the lists on screen: a hidden list keeps the request and would later
        // jump to a row index from the other mode.
        if mode == DiffViewMode::Split {
            self.review
                .diff_split_left_scroll_handle
                .scroll_to_item_strict(target_row, ScrollStrategy::Top);
            self.review
                .diff_split_right_scroll_handle
                .scroll_to_item_strict(target_row, ScrollStrategy::Top);
        } else {
            self.review
                .diff_scroll_handle
                .scroll_to_item_strict(target_row, ScrollStrategy::Top);
        }
    }

    fn select_review_file(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let cleared_discard = self.review.pending_discard.take().is_some();
        if self.review.state.select_file(idx) {
            self.scroll_review_to_active_hunk(window);
            window.focus(&self.review.focus_handle, cx);
            cx.notify();
        } else if cleared_discard {
            window.focus(&self.review.focus_handle, cx);
            cx.notify();
        }
    }

    fn select_review_hunk(
        &mut self,
        hunk_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cleared_discard = self.review.pending_discard.take().is_some();
        if self.review.state.select_hunk(hunk_idx) {
            self.scroll_review_to_active_hunk(window);
            window.focus(&self.review.focus_handle, cx);
            cx.notify();
        } else if cleared_discard {
            window.focus(&self.review.focus_handle, cx);
            cx.notify();
        }
    }

    fn review_next_change(&mut self, window: &Window, cx: &mut Context<Self>) {
        let cleared_discard = self.review.pending_discard.take().is_some();
        if self.review.state.next_change() {
            self.scroll_review_to_active_hunk(window);
            cx.notify();
        } else if cleared_discard {
            cx.notify();
        }
    }

    fn review_prev_change(&mut self, window: &Window, cx: &mut Context<Self>) {
        let cleared_discard = self.review.pending_discard.take().is_some();
        if self.review.state.prev_change() {
            self.scroll_review_to_active_hunk(window);
            cx.notify();
        } else if cleared_discard {
            cx.notify();
        }
    }

    fn set_review_view_mode(
        &mut self,
        mode: DiffViewMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cleared_discard = self.review.pending_discard.take().is_some();
        if self.review.state.set_view_mode(mode) {
            self.scroll_review_to_active_hunk(window);
            window.focus(&self.review.focus_handle, cx);
            cx.notify();
        } else if cleared_discard {
            window.focus(&self.review.focus_handle, cx);
            cx.notify();
        }
    }

    fn toggle_review_file_reviewed(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.review.pending_discard = None;
        self.review.state.toggle_file_reviewed_at(idx);
        cx.notify();
    }

    fn toggle_selected_review_file_reviewed(&mut self, cx: &mut Context<Self>) {
        self.review.pending_discard = None;
        self.review.state.toggle_selected_reviewed();
        cx.notify();
    }

    /// Bubble-phase key handler for `J` / `K` hunk navigation inside Changes review.
    /// Acts only when focus is on the review stage itself or the app root, so no
    /// text input (existing or future) can lose typed `j` / `k`.
    pub(crate) fn handle_review_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.review.state.open
            || self.palette_open
            || self.settings_open
            || self.new_session_modal_open
            || self.editing_workdir
            || self.saving_template
        {
            return;
        }
        if ev.keystroke.modifiers.control
            || ev.keystroke.modifiers.alt
            || ev.keystroke.modifiers.platform
            || ev.keystroke.modifiers.function
        {
            return;
        }
        let review_or_root_focused = self.review.focus_handle.is_focused(window)
            || self.review.focus_handle.contains_focused(window, cx)
            || self.focus_handle.is_focused(window);
        if !review_or_root_focused || self.review_note_input.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }

        if ev.keystroke.key.eq_ignore_ascii_case("j") {
            self.review_next_change(window, cx);
            cx.stop_propagation();
        } else if ev.keystroke.key.eq_ignore_ascii_case("k") {
            self.review_prev_change(window, cx);
            cx.stop_propagation();
        } else if ev.keystroke.key.eq_ignore_ascii_case("c") {
            self.pick_active_hunk(window, cx);
            cx.stop_propagation();
        }
    }

    fn render_review_attention_banner(
        &self,
        p: &OledPalette,
        selected_ink: Rgba,
        rad: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sess = self.active_session();
        let approval = sess.pending_approval.as_ref();
        let question = self.pending_questions.get(&sess.id);
        if approval.is_none() && question.is_none() {
            return None;
        }

        let (headline, detail) = if let Some(req) = approval {
            let preview = if !req.title.trim().is_empty() {
                req.title.clone()
            } else {
                req.command.clone()
            };
            ("Approval needed", preview)
        } else if let Some(pq) = question {
            let cur = pq.active_idx.min(pq.items.len().saturating_sub(1));
            let preview = pq
                .items
                .get(cur)
                .map(|item| item.question.clone())
                .unwrap_or_default();
            ("Approval needed · Question waiting", preview)
        } else {
            return None;
        };

        Some(
            div()
                .id("review-attention-banner")
                .w_full()
                .flex_shrink_0()
                .px_3()
                .py_1p5()
                .bg(p.signal_soft)
                .border_b_1()
                .border_color(p.signal)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::ui::theme::ts(11.5))
                                .font_semibold()
                                .text_color(selected_ink)
                                .child(headline),
                        )
                        .when(!detail.trim().is_empty(), |d| {
                            d.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(crate::ui::theme::ts(11.5))
                                    .text_color(p.ink_2)
                                    .child(detail),
                            )
                        }),
                )
                .child(
                    chrome_pill("review-attention-back-btn", p, false, rad)
                        .flex_shrink_0()
                        .h(px(24.))
                        .px(px(8.))
                        .bg(p.bg_0)
                        .border_1()
                        .border_color(p.signal)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.close_changes_review(cx);
                                window.focus(&this.focus_handle, cx);
                            }),
                        )
                        .child(
                            div()
                                .text_size(crate::ui::theme::ts(11.))
                                .font_medium()
                                .text_color(p.ink_1)
                                .child("Back to conversation"),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn render_changes_review_stage(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Review);
        self.sync_review_if_open();

        let p = self.palette();
        let viewport_w: f32 = self.workspace_w(window);
        let split_available = ReviewState::split_available(viewport_w);
        let view_mode = self.review.state.effective_view_mode(viewport_w);
        let preferred_mode = self.review.state.preferred_view_mode;
        let code_font = self.appearance().code_font.clone();
        let rad = self.rad();
        let selected_ink = accent_label_ink(&p);

        let (virtual_rows, _, widest_row_idx) = {
            let sess = if self.sessions.is_empty() {
                &self.draft_session
            } else {
                &self.sessions[self.active_session_idx.min(self.sessions.len() - 1)]
            };
            let turn = self.review.turn.clone();
            let diffs = turn.as_deref().unwrap_or(&sess.diffs);
            let selected_diff = diffs.get(self.review.state.selected_file_idx);
            self.review.ensure_virtual_rows(selected_diff, view_mode)
        };
        let has_folder = self.active_session().has_folder();
        let attention_banner = self.render_review_attention_banner(&p, selected_ink, rad, cx);
        let file_targets: Vec<Option<FileActionTarget>> = (0..self.review.state.files.len())
            .map(|idx| self.build_file_action_target(idx))
            .collect();
        let pending_discard = self.review.pending_discard.clone();

        let review = &self.review.state;
        let reviewed_count = review.reviewed_count();
        let total_files = review.total_files();
        let all_reviewed = review.all_reviewed();
        let (hunk_pos, hunk_total) = review.global_hunk_position();
        let can_prev = review.can_prev_change();
        let can_next = review.can_next_change();
        let total_added = review.total_added_count();
        let total_removed = review.total_removed_count();

        let progress_label = if all_reviewed {
            format!("{reviewed_count}/{total_files} reviewed · Complete")
        } else {
            format!("{reviewed_count}/{total_files} reviewed")
        };

        let rail_w = if self.sessions_open {
            self.sessions_rail_width_for_render(window)
        } else {
            0.0
        };
        let stage_w = (viewport_w - rail_w).max(0.0);
        let toolbar_variant = review_toolbar_variant(stage_w);
        let show_nav_key_hints = toolbar_variant == ReviewToolbarVariant::Full;
        let show_back_key_hint = toolbar_variant != ReviewToolbarVariant::Narrow;

        let toolbar = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex_shrink_0()
            .bg(p.bg_0)
            .border_b_1()
            .border_color(p.line)
            .px_3()
            .py_1p5()
            .flex()
            .when(toolbar_variant == ReviewToolbarVariant::Narrow, |d| {
                d.flex_wrap()
            })
            .items_center()
            .justify_between()
            .gap_x_2()
            .gap_y_1p5()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        chrome_pill("review-back-btn", &p, false, rad)
                            .flex_shrink_0()
                            .h(px(26.))
                            .px(px(8.))
                            .border_1()
                            .border_color(p.line_strong)
                            .gap_1p5()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.close_changes_review(cx);
                                    window.focus(&this.focus_handle, cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/reply.svg")
                                    .size(px(12.))
                                    .flex_shrink_0()
                                    .text_color(p.ink_2),
                            )
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(crate::ui::theme::ts(11.5))
                                    .font_medium()
                                    .text_color(p.ink_1)
                                    .child("Back"),
                            )
                            .when(show_back_key_hint, |d| d.child(kbd_chip(&p, "Esc"))),
                    )
                    .child(
                        self.render_review_scope_switch(&p, selected_ink, cx),
                    )
                    .child(
                        status_badge(
                            &p,
                            progress_label,
                            if all_reviewed {
                                BadgeTone::Success
                            } else {
                                BadgeTone::Neutral
                            },
                        )
                        .min_w_0()
                        .truncate(),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        chrome_pill("review-refresh-btn", &p, false, rad)
                            .flex_shrink_0()
                            .h(px(26.))
                            .px(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.review.pending_discard = None;
                                    this.review.last_synced_quick_sig = 0;
                                    this.refresh_diff(cx);
                                    if this.review.shows_turn() {
                                        this.show_turn_changes(true, cx);
                                    }
                                }),
                            )
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(crate::ui::theme::ts(11.5))
                                    .text_color(p.ink_2)
                                    .child("Refresh"),
                            ),
                    )
                    .child(
                        chrome_pill("review-prev-change-btn", &p, false, rad)
                            .flex_shrink_0()
                            .h(px(26.))
                            .px(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .when(!can_prev, |d| d.opacity(0.42))
                            .when(can_prev, |d| {
                                d.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.review_prev_change(window, cx);
                                    }),
                                )
                            })
                            .child(
                                svg()
                                    .path("icons/arrow-up.svg")
                                    .size(px(11.))
                                    .flex_shrink_0()
                                    .text_color(p.ink_2),
                            )
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(crate::ui::theme::ts(11.5))
                                    .text_color(p.ink_2)
                                    .child("Prev"),
                            )
                            .when(show_nav_key_hints, |d| d.child(kbd_chip(&p, "K"))),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(4.))
                            .font_family(code_font.to_string())
                            .text_size(crate::ui::theme::ts(11.))
                            .text_color(p.ink_3)
                            .child(format!("{hunk_pos}/{hunk_total}")),
                    )
                    .child(
                        chrome_pill("review-next-change-btn", &p, false, rad)
                            .flex_shrink_0()
                            .h(px(26.))
                            .px(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .when(!can_next, |d| d.opacity(0.42))
                            .when(can_next, |d| {
                                d.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.review_next_change(window, cx);
                                    }),
                                )
                            })
                            .child(
                                svg()
                                    .path("icons/arrow-down.svg")
                                    .size(px(11.))
                                    .flex_shrink_0()
                                    .text_color(p.ink_2),
                            )
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(crate::ui::theme::ts(11.5))
                                    .text_color(p.ink_2)
                                    .child("Next"),
                            )
                            .when(show_nav_key_hints, |d| d.child(kbd_chip(&p, "J"))),
                    ),
            );

        // Empty state when no folder is selected or working tree has no changes
        if !has_folder || review.files.is_empty() {
            let (icon_path, icon_color, title, subtitle) = if !has_folder {
                (
                    "icons/files.svg",
                    p.ink_3,
                    "No folder selected for this session",
                    "Choose a working folder for this session to inspect git changes.",
                )
            } else if self.review.shows_turn() {
                (
                    "icons/check.svg",
                    p.ink_3,
                    "The last turn changed no files",
                    "Pick All changes to see everything that isn't committed.",
                )
            } else {
                (
                    "icons/check.svg",
                    p.diff_add_fg,
                    "Working tree clean",
                    "No staged or unstaged git changes detected in this workspace.",
                )
            };

            let empty_body = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(p.bg_0)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(
                    div()
                        .size(px(36.))
                        .rounded(crate::ui::palette::corner(10.))
                        .bg(p.bg_1)
                        .border_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path(icon_path)
                                .size(px(18.))
                                .text_color(icon_color),
                        ),
                )
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(14.))
                        .font_semibold()
                        .text_color(p.ink_1)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(12.))
                        .text_color(p.ink_3)
                        .child(subtitle),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .mt_1()
                        .when(has_folder, |d| {
                            d.child(
                                chrome_pill("review-empty-refresh-btn", &p, false, rad)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .border_1()
                                    .border_color(p.line_strong)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            this.review.last_synced_quick_sig = 0;
                                            this.refresh_diff(cx);
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::ui::theme::ts(11.5))
                                            .font_medium()
                                            .text_color(p.ink_1)
                                            .child("Refresh"),
                                    ),
                            )
                        })
                        .child(
                            chrome_pill("review-empty-back-btn", &p, false, rad)
                                .h(px(28.))
                                .px(px(10.))
                                .border_1()
                                .border_color(p.line)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.close_changes_review(cx);
                                        window.focus(&this.focus_handle, cx);
                                    }),
                                )
                                .child(
                                    div()
                                        .text_size(crate::ui::theme::ts(11.5))
                                        .text_color(p.ink_2)
                                        .child("Back to conversation"),
                                ),
                        ),
                );

            return div()
                .id("review-stage-empty")
                .track_focus(&self.review.focus_handle)
                .flex_1()
                .min_w_0()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .bg(p.bg_0)
                .when_some(attention_banner, |d, b| d.child(b))
                .child(toolbar)
                .child(empty_body)
                .into_any_element();
        }

        let shows_turn = self.review.shows_turn();
        // Left changed-file list pane
        let left_width = px(review_file_list_width_px(stage_w, split_available));
        let mut file_list = div()
            .id("review-file-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1p5();

        for (idx, entry) in review.files.iter().enumerate() {
            let is_selected = idx == review.selected_file_idx;
            let is_reviewed = review.is_entry_reviewed(entry);
            let added = entry.added_count();
            let removed = entry.removed_count();
            let hunks = entry.hunk_count();
            let dir = entry.dir_path().to_string();
            let file_name = entry.file_name().to_string();
            let status_code = entry.status.badge_label();
            let target = file_targets.get(idx).cloned().flatten();
            let is_confirming_discard = target.as_ref().is_some_and(|t| {
                pending_discard
                    .as_ref()
                    .is_some_and(|(armed, _)| armed == &t.armed_key())
            });
            let stage_disabled_reason = if target.is_none() {
                entry
                    .stage_disabled_reason()
                    .or_else(|| Some("Cannot stage without verified git path".into()))
            } else {
                entry.stage_disabled_reason()
            };
            let discard_disabled_reason = if target.is_none() {
                entry
                    .discard_disabled_reason()
                    .or_else(|| Some("Cannot discard without verified git path".into()))
            } else {
                entry.discard_disabled_reason()
            };

            let stage_btn = if let Some(reason) = stage_disabled_reason {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-stage-f-{idx}"
                    ))))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .opacity(0.45)
                    .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(10.))
                            .text_color(p.ink_3)
                            .child("Stage"),
                    )
            } else if let Some(t) = target.clone() {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-stage-f-{idx}"
                    ))))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.handle_stage_action_click(t.clone(), cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(10.))
                            .text_color(p.diff_add_fg)
                            .child("Stage"),
                    )
            } else {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-stage-f-{idx}"
                    ))))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .opacity(0.45)
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(10.))
                            .text_color(p.ink_3)
                            .child("Stage"),
                    )
            };

            let discard_btn = if let Some(reason) = discard_disabled_reason {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-disc-f-{idx}"
                    ))))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .opacity(0.45)
                    .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(10.))
                            .text_color(p.ink_3)
                            .child("Discard"),
                    )
            } else if let Some(t) = target {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-disc-f-{idx}"
                    ))))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(if is_confirming_discard {
                        p.diff_del_bg
                    } else {
                        p.bg_1
                    })
                    .border_1()
                    .border_color(if is_confirming_discard {
                        p.diff_del_fg
                    } else {
                        p.line
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.handle_discard_action_click(t.clone(), cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(10.))
                            .when(is_confirming_discard, |d| d.font_semibold())
                            .text_color(p.diff_del_fg)
                            .child(if is_confirming_discard {
                                "Confirm discard"
                            } else {
                                "Discard"
                            }),
                    )
            } else {
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-disc-f-{idx}"
                    ))))
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .opacity(0.45)
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(10.))
                            .text_color(p.ink_3)
                            .child("Discard"),
                    )
            };

            file_list = file_list.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-file-item-{idx}"
                    ))))
                    .w_full()
                    .px_2p5()
                    .py_2()
                    .rounded(crate::ui::palette::corner(6.))
                    .bg(if is_selected { p.signal_soft } else { p.bg_0 })
                    .border_1()
                    .border_color(if is_selected { p.signal } else { p.line })
                    .cursor_pointer()
                    .when(!is_selected, |d| d.hover(|s| s.bg(p.hover)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            this.select_review_file(idx, window, cx);
                        }),
                    )
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(crate::ui::theme::ts(12.))
                                    .font_semibold()
                                    .text_color(if is_selected { selected_ink } else { p.ink_1 })
                                    .child(file_name),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "review-file-mark-{idx}"
                                    ))))
                                    .flex_shrink_0()
                                    .size(px(18.))
                                    .rounded(crate::ui::palette::corner(4.))
                                    .bg(if is_reviewed { p.diff_add_bg } else { p.bg_2 })
                                    .border_1()
                                    .border_color(if is_reviewed { p.diff_add_fg } else { p.line })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(p.hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.toggle_review_file_reviewed(idx, cx);
                                        }),
                                    )
                                    .child(
                                        svg()
                                            .path("icons/check.svg")
                                            .size(px(10.5))
                                            .text_color(if is_reviewed {
                                                p.diff_add_fg
                                            } else {
                                                p.ink_3
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(code_font.to_string())
                                    .text_size(crate::ui::theme::ts(10.5))
                                    .text_color(p.ink_3)
                                    .child(if dir.is_empty() {
                                        "./".to_string()
                                    } else {
                                        format!("{dir}/")
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .font_family(code_font.to_string())
                                    .text_size(crate::ui::theme::ts(10.5))
                                    .font_medium()
                                    .child(
                                        div()
                                            .text_color(p.diff_add_fg)
                                            .child(format!("+{added}")),
                                    )
                                    .child(
                                        div()
                                            .text_color(p.diff_del_fg)
                                            .child(format!("-{removed}")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .text_size(crate::ui::theme::ts(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .font_family(code_font.to_string())
                                            .font_semibold()
                                            .text_color(p.ink_2)
                                            .when(!shows_turn, |d| d.child(status_code)),
                                    )
                                    .child(
                                        div()
                                            .text_color(p.ink_3)
                                            .child(if entry.is_binary {
                                                "Binary".to_string()
                                            } else {
                                                format!(
                                                    "{hunks} {}",
                                                    if hunks == 1 { "hunk" } else { "hunks" }
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .when(!shows_turn, |d| d.child(stage_btn).child(discard_btn)),
                            ),
                    ),
            );
        }

        let left_pane = div()
            .w(left_width)
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .bg(p.bg_1)
            .border_r_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(11.5))
                            .font_semibold()
                            .text_color(p.ink_2)
                            .child(format!("Files ({total_files})")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .font_family(code_font.to_string())
                            .text_size(crate::ui::theme::ts(11.))
                            .font_medium()
                            .child(
                                div()
                                    .text_color(p.diff_add_fg)
                                    .child(format!("+{total_added}")),
                            )
                            .child(
                                div()
                                    .text_color(p.diff_del_fg)
                                    .child(format!("-{total_removed}")),
                            ),
                    ),
            )
            .child(file_list)
            .when(all_reviewed, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .mx_2()
                        .mb_2()
                        .px_2p5()
                        .py_2()
                        .rounded(crate::ui::palette::corner(6.))
                        .bg(p.diff_add_bg)
                        .border_1()
                        .border_color(p.line_strong)
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            svg()
                                .path("icons/check.svg")
                                .size(px(12.))
                                .text_color(p.diff_add_fg),
                        )
                        .child(
                            div()
                                .text_size(crate::ui::theme::ts(11.5))
                                .font_semibold()
                                .text_color(p.ink_1)
                                .child(format!("All {total_files} files reviewed")),
                        ),
                )
            });

        // Right dominant diff pane
        let selected_file = review
            .selected_file()
            .expect("non-empty review files has selected file");
        let selected_reviewed = review.is_entry_reviewed(selected_file);
        let selected_path = selected_file.display_label.clone();
        let selected_added = selected_file.added_count();
        let selected_removed = selected_file.removed_count();
        let selected_hunk_count = selected_file.hunk_count();
        let selected_is_binary = selected_file.is_binary;
        let active_hunk_idx = review.active_hunk_idx;

        let hunk_indicator = if selected_is_binary {
            "Binary".to_string()
        } else if selected_hunk_count == 0 {
            "0 hunks".to_string()
        } else {
            format!("Hunk {}/{}", active_hunk_idx + 1, selected_hunk_count)
        };

        let file_header_variant = review_file_header_variant(stage_w, split_available);
        let compact_split_label = file_header_variant != ReviewFileHeaderVariant::Full;
        let icon_only_reviewed = file_header_variant == ReviewFileHeaderVariant::CompactControls;
        let reviewed_tooltip = if selected_reviewed {
            "Reviewed (click to unmark)"
        } else {
            "Mark reviewed"
        };

        let file_header = div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .bg(p.bg_1)
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x_2()
            .gap_y_1p5()
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        svg()
                            .path("icons/files.svg")
                            .size(px(13.))
                            .flex_shrink_0()
                            .text_color(p.ink_3),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(80.))
                            .truncate()
                            .font_family(code_font.to_string())
                            .text_size(crate::ui::theme::ts(12.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .child(selected_path.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .flex()
                            .items_center()
                            .gap_1()
                            .font_family(code_font.to_string())
                            .text_size(crate::ui::theme::ts(11.))
                            .font_medium()
                            .child(
                                div()
                                    .text_color(p.diff_add_fg)
                                    .child(format!("+{selected_added}")),
                            )
                            .child(
                                div()
                                    .text_color(p.diff_del_fg)
                                    .child(format!("-{selected_removed}")),
                            ),
                    )
                    .when(
                        file_header_variant != ReviewFileHeaderVariant::CompactControls,
                        |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(code_font.to_string())
                                    .text_size(crate::ui::theme::ts(11.))
                                    .text_color(p.ink_3)
                                    .child(hunk_indicator),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.render_diff_mode_switch(
                        &p,
                        view_mode,
                        preferred_mode,
                        split_available,
                        compact_split_label,
                        selected_ink,
                        cx,
                    ))
                    .child(
                        div()
                            .id("review-toggle-reviewed-btn")
                            .flex_shrink_0()
                            .h(px(26.))
                            .when(icon_only_reviewed, |d| d.w(px(26.)).justify_center())
                            .when(!icon_only_reviewed, |d| d.px(px(9.)).gap_1p5())
                            .rounded(rad)
                            .bg(if selected_reviewed {
                                p.diff_add_bg
                            } else {
                                p.bg_2
                            })
                            .border_1()
                            .border_color(if selected_reviewed {
                                p.diff_add_fg
                            } else {
                                p.line_strong
                            })
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .active(|s| crate::ui::theme::press(s, 0.76))
                            .when(icon_only_reviewed, |d| {
                                d.tooltip(move |window, cx| {
                                    Tooltip::new(reviewed_tooltip).build(window, cx)
                                })
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.toggle_selected_review_file_reviewed(cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/check.svg")
                                    .size(px(12.))
                                    .flex_shrink_0()
                                    .text_color(if selected_reviewed {
                                        p.diff_add_fg
                                    } else {
                                        p.ink_3
                                    }),
                            )
                            .when(!icon_only_reviewed, |d| {
                                d.child(
                                    div()
                                        .whitespace_nowrap()
                                        .text_size(crate::ui::theme::ts(11.5))
                                        .font_medium()
                                        .text_color(if selected_reviewed {
                                            p.diff_add_fg
                                        } else {
                                            p.ink_1
                                        })
                                        .child(if selected_reviewed {
                                            "Reviewed"
                                        } else {
                                            "Mark reviewed"
                                        }),
                                )
                            }),
                    ),
            );

        let comment_bar = self.render_review_comment_bar(&p, false, cx);
        let marks = LineMarks {
            pick: self.review.live_pick(),
            comments: self
                .review
                .comments
                .get(&self.active_session().id)
                .map(|all| all.iter().filter(|c| c.path == selected_path).cloned().collect())
                .unwrap_or_default(),
        };
        let diff_body: AnyElement = if selected_is_binary || virtual_rows.is_empty() {
            let title = if selected_is_binary {
                "Binary file changed"
            } else {
                "No text hunks"
            };
            let detail = if selected_is_binary {
                format!("{selected_path} is a binary file; line-by-line diff is unavailable.")
            } else {
                format!("{selected_path} has no line changes (mode or empty-file change).")
            };
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_6()
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(13.))
                        .font_semibold()
                        .text_color(p.ink_1)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(11.5))
                        .text_color(p.ink_3)
                        .child(detail),
                )
                .into_any_element()
        } else if view_mode == DiffViewMode::Split {
            let row_count = virtual_rows.len();
            let left_rows = Arc::clone(&virtual_rows);
            let right_rows = virtual_rows;
            let left_marks = Arc::new(marks);
            let right_marks = left_marks.clone();
            let left_entity = cx.entity().clone();
            let right_entity = cx.entity().clone();
            let left_font = code_font.clone();
            let right_font = code_font.clone();
            let widest_left_idx = self.review.cached_split_widest_left_idx;
            let widest_right_idx = self.review.cached_split_widest_right_idx;

            let left_base = self
                .review
                .diff_split_left_scroll_handle
                .0
                .borrow()
                .base_handle
                .clone();
            let right_base = self
                .review
                .diff_split_right_scroll_handle
                .0
                .borrow()
                .base_handle
                .clone();

            // Keep both split columns vertically aligned while preserving independent horizontal scroll.
            let left_off = left_base.offset();
            let right_off = right_base.offset();
            if (left_off.y - right_off.y).abs() > px(0.5) {
                if (left_off.y - self.review.last_split_scroll_y).abs() > px(0.5) {
                    right_base.set_offset(Point::new(right_off.x, left_off.y));
                    self.review.last_split_scroll_y = left_off.y;
                } else {
                    left_base.set_offset(Point::new(left_off.x, right_off.y));
                    self.review.last_split_scroll_y = right_off.y;
                }
            } else {
                self.review.last_split_scroll_y = left_off.y;
            }

            let left_list =
                uniform_list("review-diff-split-left", row_count, move |range, _, _| {
                    let mut out = Vec::with_capacity(range.len());
                    for row_ix in range {
                        if let Some(row) = left_rows.get(row_ix) {
                            out.push(render_virtual_split_column_row(
                                row_ix,
                                row,
                                true,
                                active_hunk_idx,
                                &p,
                                selected_ink,
                                &left_font,
                                &left_marks,
                                &left_entity,
                            ));
                        }
                    }
                    out
                })
                .size_full()
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item(widest_left_idx)
                .track_scroll(&self.review.diff_split_left_scroll_handle);

            let right_list =
                uniform_list("review-diff-split-right", row_count, move |range, _, _| {
                    let mut out = Vec::with_capacity(range.len());
                    for row_ix in range {
                        if let Some(row) = right_rows.get(row_ix) {
                            out.push(render_virtual_split_column_row(
                                row_ix,
                                row,
                                false,
                                active_hunk_idx,
                                &p,
                                selected_ink,
                                &right_font,
                                &right_marks,
                                &right_entity,
                            ));
                        }
                    }
                    out
                })
                .size_full()
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item(widest_right_idx)
                .track_scroll(&self.review.diff_split_right_scroll_handle);

            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .px_3()
                .py_2()
                .flex()
                .items_stretch()
                .child(
                    div()
                        .id("review-diff-split-left-pane")
                        .relative()
                        .w_1_2()
                        .min_w_0()
                        .h_full()
                        .min_h_0()
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(p.line)
                        .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                        .child(left_list)
                        .horizontal_scrollbar(&left_base),
                )
                .child(
                    div()
                        .id("review-diff-split-right-pane")
                        .relative()
                        .w_1_2()
                        .min_w_0()
                        .h_full()
                        .min_h_0()
                        .overflow_hidden()
                        .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                        .child(right_list)
                        .vertical_scrollbar(&right_base)
                        .horizontal_scrollbar(&right_base),
                )
                .into_any_element()
        } else {
            let row_count = virtual_rows.len();
            let rows_arc = virtual_rows;
            let entity = cx.entity().clone();
            let font_clone = code_font.clone();
            let list = uniform_list("review-diff-virtual-list", row_count, move |range, _, _| {
                let mut out = Vec::with_capacity(range.len());
                for row_ix in range {
                    if let Some(row) = rows_arc.get(row_ix) {
                        out.push(render_virtual_diff_row(
                            row_ix,
                            row,
                            active_hunk_idx,
                            &p,
                            selected_ink,
                            &font_clone,
                            &marks,
                            &entity,
                        ));
                    }
                }
                out
            })
            .size_full()
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(widest_row_idx)
            .track_scroll(&self.review.diff_scroll_handle);

            let base_scroll_handle = self.review.diff_scroll_handle.0.borrow().base_handle.clone();

            div()
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .px_3()
                .py_2()
                .child(list)
                .vertical_scrollbar(&base_scroll_handle)
                .horizontal_scrollbar(&base_scroll_handle)
                .into_any_element()
        };

        let right_pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .bg(p.bg_0)
            .flex()
            .flex_col()
            .child(file_header)
            .child(diff_body)
            .child(comment_bar);

        div()
            .id("review-stage")
            .track_focus(&self.review.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.cancel_pending_review_discard(cx);
                }),
            )
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(p.bg_0)
            .when_some(attention_banner, |d, b| d.child(b))
            .child(toolbar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .child(left_pane)
                    .child(right_pane),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_diff_mode_switch(
        &self,
        p: &OledPalette,
        effective_mode: DiffViewMode,
        preferred_mode: DiffViewMode,
        split_available: bool,
        compact_split_label: bool,
        selected_ink: Rgba,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut group = div()
            .flex_shrink_0()
            .h(px(26.))
            .p(px(2.))
            .rounded(crate::ui::palette::corner(6.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap(px(2.));

        for mode in [DiffViewMode::Unified, DiffViewMode::Split] {
            let is_disabled = mode == DiffViewMode::Split && !split_available;
            let is_active = effective_mode == mode;
            let id = match mode {
                DiffViewMode::Unified => "review-mode-unified",
                DiffViewMode::Split => "review-mode-split",
            };
            let label =
                if is_disabled && preferred_mode == DiffViewMode::Split && !compact_split_label {
                    "Split (narrow)"
                } else {
                    mode.label()
                };

            group = group.child(
                div()
                    .id(id)
                    .flex_shrink_0()
                    .h_full()
                    .px(px(7.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(if is_active { p.signal_soft } else { p.bg_2 })
                    .border_1()
                    .border_color(if is_active { p.signal } else { p.bg_2 })
                    .flex()
                    .items_center()
                    .when(is_disabled, |d| {
                        d.opacity(0.45).tooltip(|window, cx| {
                            Tooltip::new("Split view requires a wider window").build(window, cx)
                        })
                    })
                    .when(!is_disabled, |d| {
                        d.cursor_pointer()
                            .when(!is_active, |d| d.hover(|s| s.bg(p.hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    this.set_review_view_mode(mode, window, cx);
                                }),
                            )
                    })
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(crate::ui::theme::ts(11.))
                            .font_medium()
                            .text_color(if is_active { selected_ink } else { p.ink_2 })
                            .child(label),
                    ),
            );
        }

        group
    }
}

/// Which lines are picked and which have a comment, in the shown file.
struct LineMarks {
    pick: Option<Pick>,
    comments: Vec<LineComment>,
}

impl LineMarks {
    /// Makes a line of code something to click or drag over, and shows its marks.
    fn on(&self, row: Div, row_ix: usize, left: bool, mode: DiffViewMode, line: &HunkLine, p: &OledPalette, entity: &gpui_kit::Entity<MuApp>) -> Div {
        let picked = self.pick.is_some_and(|k| k.left == left && k.rows().contains(&row_ix));
        let commented = self.comments.iter().any(|c| c.covers(line));
        let (down, drag) = (entity.clone(), entity.clone());
        let hover = p.hover;
        row.relative()
            .cursor_pointer()
            .when(!picked, |d| d.hover(move |s| s.bg(hover)))
            // Over the red or green, so that stays readable.
            .when(picked, |d| d.child(div().absolute().inset_0().bg(Rgba { a: 0.16, ..p.signal })))
            .when(picked || commented, |d| {
                let (width, color) = if picked { (4., p.signal) } else { (2., p.ink_3) };
                d.child(div().absolute().left_0().top_0().h_full().w(px(width)).bg(color))
            })
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                window.prevent_default();
                let extend = ev.modifiers.shift;
                down.update(cx, |this, cx| this.pick_review_line(row_ix, left, mode, extend, window, cx));
            })
            .on_mouse_move(move |ev, window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    drag.update(cx, |this, cx| {
                        if this.review.live_pick().is_some() {
                            this.pick_review_line(row_ix, left, mode, true, window, cx);
                        }
                    });
                }
            })
    }
}

#[allow(clippy::too_many_arguments)]
fn render_virtual_diff_row(
    row_ix: usize,
    row: &DiffVirtualRow,
    active_hunk_idx: usize,
    p: &OledPalette,
    selected_ink: Rgba,
    code_font: &str,
    marks: &LineMarks,
    entity: &gpui_kit::Entity<MuApp>,
) -> AnyElement {
    let row_h = px(REVIEW_VIRTUAL_ROW_H_PX);
    match row {
        DiffVirtualRow::HunkSpacer => div().w_full().h(row_h).into_any_element(),
        DiffVirtualRow::HunkHeader {
            hunk_idx,
            total_hunks,
            header,
        } => {
            let hunk_idx = *hunk_idx;
            let total_hunks = *total_hunks;
            let is_active = hunk_idx == active_hunk_idx;
            let entity = entity.clone();

            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "review-hunk-hdr-{row_ix}"
                ))))
                .min_w_full()
                .h(row_h)
                .px_2p5()
                .rounded_t(crate::ui::palette::corner(5.))
                .bg(if is_active { p.signal_soft } else { p.bg_2 })
                .border_1()
                .border_color(if is_active { p.signal } else { p.line_strong })
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    entity.update(cx, |this, cx| {
                        this.select_review_hunk(hunk_idx, window, cx);
                    });
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(code_font.to_string())
                        .text_size(crate::ui::theme::ts(11.))
                        .text_color(if is_active { p.ink_1 } else { p.ink_2 })
                        .child(SharedString::from(Arc::clone(header))),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::ui::theme::ts(10.5))
                        .font_medium()
                        .text_color(if is_active { selected_ink } else { p.ink_3 })
                        .child(if is_active {
                            format!("Active · Hunk {}/{total_hunks}", hunk_idx + 1)
                        } else {
                            format!("Hunk {}/{total_hunks}", hunk_idx + 1)
                        }),
                )
                .into_any_element()
        }
        DiffVirtualRow::UnifiedLine { hunk_idx, line } => {
            let is_active = *hunk_idx == active_hunk_idx;
            let (row_bg, marker, marker_fg, text_fg) = match line.kind {
                HunkLineKind::Context => (p.bg_1, " ", p.ink_3, p.ink_2),
                HunkLineKind::Added => (p.diff_add_bg, "+", p.diff_add_fg, p.ink_1),
                HunkLineKind::Removed => (p.diff_del_bg, "-", p.diff_del_fg, p.ink_1),
            };
            let old_str = line.old_line.map_or_else(String::new, |n| n.to_string());
            let new_str = line.new_line.map_or_else(String::new, |n| n.to_string());
            let text = if line.text.is_empty() {
                SharedString::new_static(" ")
            } else {
                SharedString::from(Arc::clone(&line.text))
            };

            marks.on(div().min_w_full().h(row_h).px_2().bg(row_bg), row_ix, false, DiffViewMode::Unified, line, p, entity)
                .border_l_1()
                .border_r_1()
                .border_color(if is_active { p.signal } else { p.line_strong })
                .font_family(code_font.to_string())
                .text_size(crate::ui::theme::ts(12.))
                .line_height(row_h)
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .w(px(36.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(crate::ui::theme::ts(10.5))
                        .text_color(p.ink_3)
                        .child(old_str),
                )
                .child(
                    div()
                        .w(px(36.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(crate::ui::theme::ts(10.5))
                        .text_color(p.ink_3)
                        .child(new_str),
                )
                .child(
                    div()
                        .w(px(12.))
                        .flex_shrink_0()
                        .text_center()
                        .font_semibold()
                        .text_color(marker_fg)
                        .child(marker),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .pr_6()
                        .text_color(text_fg)
                        .child(text),
                )
                .into_any_element()
        }
        DiffVirtualRow::SplitLine { .. } => div().w_full().h(row_h).into_any_element(),
    }
}

/// Returns the indices of the widest left and right `SplitLine` rows so each split
/// column's `uniform_list::with_width_from_item` measures horizontal overflow from
/// its widest code line rather than item 0 (a hunk header).
fn widest_split_column_indices(rows: &[DiffVirtualRow]) -> (Option<usize>, Option<usize>) {
    let left = rows
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| match row {
            DiffVirtualRow::SplitLine { row, .. } => Some((
                idx,
                row.left.as_ref().map_or(0, |x| x.text.chars().count() + 10),
            )),
            _ => None,
        })
        .max_by_key(|(_, width)| *width)
        .map(|(idx, _)| idx);

    let right = rows
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| match row {
            DiffVirtualRow::SplitLine { row, .. } => Some((
                idx,
                row.right
                    .as_ref()
                    .map_or(0, |x| x.text.chars().count() + 10),
            )),
            _ => None,
        })
        .max_by_key(|(_, width)| *width)
        .map(|(idx, _)| idx);

    (left, right)
}

#[allow(clippy::too_many_arguments)]
fn render_virtual_split_column_row(
    row_ix: usize,
    row: &DiffVirtualRow,
    is_left: bool,
    active_hunk_idx: usize,
    p: &OledPalette,
    selected_ink: Rgba,
    code_font: &str,
    marks: &LineMarks,
    entity: &gpui_kit::Entity<MuApp>,
) -> AnyElement {
    let row_h = px(REVIEW_VIRTUAL_ROW_H_PX);
    match row {
        DiffVirtualRow::HunkSpacer => div().min_w_full().h(row_h).into_any_element(),
        DiffVirtualRow::HunkHeader {
            hunk_idx,
            total_hunks,
            header,
        } => {
            let hunk_idx = *hunk_idx;
            let total_hunks = *total_hunks;
            let is_active = hunk_idx == active_hunk_idx;
            let entity = entity.clone();
            let side_tag = if is_left { "l" } else { "r" };

            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "review-split-hunk-hdr-{side_tag}-{row_ix}"
                ))))
                .min_w_full()
                .h(row_h)
                .px_2p5()
                .when(is_left, |d| {
                    d.rounded_tl(crate::ui::palette::corner(5.)).border_t_1().border_l_1().border_b_1()
                })
                .when(!is_left, |d| {
                    d.rounded_tr(crate::ui::palette::corner(5.)).border_t_1().border_r_1().border_b_1()
                })
                .bg(if is_active { p.signal_soft } else { p.bg_2 })
                .border_color(if is_active { p.signal } else { p.line_strong })
                .flex()
                .items_center()
                .when(!is_left, |d| d.justify_end())
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    entity.update(cx, |this, cx| {
                        this.select_review_hunk(hunk_idx, window, cx);
                    });
                })
                .child(if is_left {
                    div()
                        .whitespace_nowrap()
                        .font_family(code_font.to_string())
                        .text_size(crate::ui::theme::ts(11.))
                        .text_color(if is_active { p.ink_1 } else { p.ink_2 })
                        .child(SharedString::from(Arc::clone(header)))
                } else {
                    div()
                        .whitespace_nowrap()
                        .text_size(crate::ui::theme::ts(10.5))
                        .font_medium()
                        .text_color(if is_active { selected_ink } else { p.ink_3 })
                        .child(if is_active {
                            format!("Active · Hunk {}/{total_hunks}", hunk_idx + 1)
                        } else {
                            format!("Hunk {}/{total_hunks}", hunk_idx + 1)
                        })
                })
                .into_any_element()
        }
        DiffVirtualRow::SplitLine { hunk_idx, row } => {
            let is_active = *hunk_idx == active_hunk_idx;
            let line = if is_left {
                row.left.as_ref()
            } else {
                row.right.as_ref()
            };
            let cell = render_split_column_cell(line, is_left, is_active, p, code_font);
            match line {
                Some(line) => marks.on(cell, row_ix, is_left, DiffViewMode::Split, line, p, entity).into_any_element(),
                None => cell.into_any_element(),
            }
        }
        DiffVirtualRow::UnifiedLine { .. } => div().min_w_full().h(row_h).into_any_element(),
    }
}

fn render_split_column_cell(
    line: Option<&HunkLine>,
    is_left: bool,
    is_active: bool,
    p: &OledPalette,
    code_font: &str,
) -> Div {
    let row_h = px(REVIEW_VIRTUAL_ROW_H_PX);
    let base = div()
        .min_w_full()
        .h(row_h)
        .px_2()
        .bg(p.bg_1)
        .when(is_left, |d| d.border_l_1())
        .when(!is_left, |d| d.border_r_1())
        .border_color(if is_active { p.signal } else { p.line_strong })
        .font_family(code_font.to_string())
        .text_size(crate::ui::theme::ts(11.5))
        .line_height(row_h)
        .flex()
        .items_center()
        .gap_1p5();

    let Some(line) = line else {
        return base.bg(p.bg_2).child(div().text_color(p.ink_3).child(" "));
    };

    let (row_bg, line_no, marker, marker_fg, text_fg) = match line.kind {
        HunkLineKind::Context => {
            let num = if is_left { line.old_line } else { line.new_line };
            (None, num, " ", p.ink_3, p.ink_2)
        }
        HunkLineKind::Removed => (
            Some(p.diff_del_bg),
            line.old_line,
            "-",
            p.diff_del_fg,
            p.ink_1,
        ),
        HunkLineKind::Added => (
            Some(p.diff_add_bg),
            line.new_line,
            "+",
            p.diff_add_fg,
            p.ink_1,
        ),
    };
    let num_str = line_no.map_or_else(String::new, |n| n.to_string());
    let text = if line.text.is_empty() {
        SharedString::new_static(" ")
    } else {
        SharedString::from(Arc::clone(&line.text))
    };

    base.when_some(row_bg, |d, bg| d.bg(bg))
        .child(
            div()
                .w(px(32.))
                .flex_shrink_0()
                .text_right()
                .text_size(crate::ui::theme::ts(10.5))
                .text_color(p.ink_3)
                .child(num_str),
        )
        .child(
            div()
                .w(px(12.))
                .flex_shrink_0()
                .text_center()
                .font_semibold()
                .text_color(marker_fg)
                .child(marker),
        )
        .child(
            div()
                .whitespace_nowrap()
                .pr_6()
                .text_color(text_fg)
                .child(text),
        )
}

fn srgb_channel(c: f32) -> f32 {
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Rgba) -> f32 {
    0.2126 * srgb_channel(c.r) + 0.7152 * srgb_channel(c.g) + 0.0722 * srgb_channel(c.b)
}

fn blend_over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = fg.a.clamp(0.0, 1.0);
    Rgba {
        r: fg.r * a + bg.r * (1.0 - a),
        g: fg.g * a + bg.g * (1.0 - a),
        b: fg.b * a + bg.b * (1.0 - a),
        a: 1.0,
    }
}

fn wcag_contrast(a: Rgba, b: Rgba) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Returns a legible foreground ink (>= 4.5:1) for selected labels on accent-tinted
/// surfaces across all 4 Mu surface themes and all accent swatches.
fn accent_label_ink(p: &OledPalette) -> Rgba {
    let tinted_bg_0 = blend_over(p.signal_soft, p.bg_0);
    let tinted_bg_2 = blend_over(p.signal_soft, p.bg_2);
    if !p.is_light
        && wcag_contrast(p.signal, tinted_bg_0) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
        && wcag_contrast(p.signal, p.bg_2) >= 4.5
    {
        p.signal
    } else if p.is_light
        && wcag_contrast(p.signal, tinted_bg_0) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
    {
        p.signal
    } else {
        p.ink_1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReviewToolbarVariant {
    /// Wide stage (`>= 680px`): shows `Esc`, `K`, and `J` key hints on a single row.
    Full,
    /// Medium stage (`520..680px`): hides `K`/`J` key hints so the single row fits.
    Compact,
    /// Narrow stage (`< 520px`): hides `Esc`/`K`/`J` key hints and allows wrapping.
    Narrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReviewFileHeaderVariant {
    /// Wide diff pane (`>= 520px`): full `"Split (narrow)"` suffix and full `"Mark reviewed"` text.
    Full,
    /// Medium diff pane (`440..520px`): concise `"Split"` label with tooltip and full `"Mark reviewed"` text.
    CompactSplit,
    /// Narrow diff pane (`< 440px`): concise `"Split"` label and icon-only reviewed toggle with tooltip.
    CompactControls,
}

fn review_toolbar_variant(stage_w: f32) -> ReviewToolbarVariant {
    if stage_w >= 680.0 {
        ReviewToolbarVariant::Full
    } else if stage_w >= 520.0 {
        ReviewToolbarVariant::Compact
    } else {
        ReviewToolbarVariant::Narrow
    }
}

fn review_file_list_width_px(stage_w: f32, split_available: bool) -> f32 {
    if split_available {
        252.0
    } else if stage_w >= 640.0 {
        214.0
    } else if stage_w >= 500.0 {
        172.0
    } else {
        152.0
    }
}

fn review_file_header_variant(stage_w: f32, split_available: bool) -> ReviewFileHeaderVariant {
    let right_pane_w = (stage_w - review_file_list_width_px(stage_w, split_available)).max(0.0);
    if right_pane_w >= 520.0 {
        ReviewFileHeaderVariant::Full
    } else if right_pane_w >= 440.0 {
        ReviewFileHeaderVariant::CompactSplit
    } else {
        ReviewFileHeaderVariant::CompactControls
    }
}

/// Picks the widest `UnifiedLine` row so `uniform_list::with_width_from_item` measures
/// horizontal overflow from actual untruncated diff code rather than a truncated hunk header.
fn widest_unified_row_index(rows: &[DiffVirtualRow]) -> Option<usize> {
    rows.iter()
        .enumerate()
        .filter_map(|(idx, row)| match row {
            DiffVirtualRow::UnifiedLine { line, .. } => Some((idx, line.text.chars().count() + 12)),
            _ => None,
        })
        .max_by_key(|(_, width)| *width)
        .map(|(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_toolbar_variants_cover_narrow_to_wide_stage_widths() {
        assert_eq!(review_toolbar_variant(420.0), ReviewToolbarVariant::Narrow);
        assert_eq!(review_toolbar_variant(550.0), ReviewToolbarVariant::Compact);
        assert_eq!(review_toolbar_variant(700.0), ReviewToolbarVariant::Full);
        assert_eq!(review_toolbar_variant(1000.0), ReviewToolbarVariant::Full);
    }

    #[test]
    fn review_file_list_width_and_file_header_variants_leave_room_down_to_420px() {
        // 420px stage: left=152, right=268 -> compact icon-only reviewed + short Split
        assert_eq!(review_file_list_width_px(420.0, false), 152.0);
        assert_eq!(
            review_file_header_variant(420.0, false),
            ReviewFileHeaderVariant::CompactControls
        );
        assert!(420.0 - review_file_list_width_px(420.0, false) >= 260.0);

        // 550px stage (900px window with sessions pane open): left=172, right=378
        assert_eq!(review_file_list_width_px(550.0, false), 172.0);
        assert_eq!(
            review_file_header_variant(550.0, false),
            ReviewFileHeaderVariant::CompactControls
        );
        assert!(550.0 - review_file_list_width_px(550.0, false) >= 370.0);

        // 700px stage: left=214, right=486 -> short Split, full Mark reviewed text
        assert_eq!(review_file_list_width_px(700.0, false), 214.0);
        assert_eq!(
            review_file_header_variant(700.0, false),
            ReviewFileHeaderVariant::CompactSplit
        );

        // 1000px stage: full header controls whether unified or split
        assert_eq!(review_file_list_width_px(1000.0, false), 214.0);
        assert_eq!(
            review_file_header_variant(1000.0, false),
            ReviewFileHeaderVariant::Full
        );
        assert_eq!(review_file_list_width_px(1000.0, true), 252.0);
        assert_eq!(
            review_file_header_variant(1000.0, true),
            ReviewFileHeaderVariant::Full
        );
    }

    #[test]
    fn widest_unified_row_index_prefers_code_lines_over_hunk_headers() {
        use crate::git::{HunkLine, HunkLineKind};
        use std::sync::Arc;

        let rows = vec![
            DiffVirtualRow::HunkHeader {
                hunk_idx: 0,
                total_hunks: 1,
                header: Arc::from("@@ -1,2 +1,2 @@ a_very_very_very_long_function_signature_that_exceeds_line_width()"),
            },
            DiffVirtualRow::UnifiedLine {
                hunk_idx: 0,
                line: HunkLine {
                    kind: HunkLineKind::Added,
                    old_line: None,
                    new_line: Some(1),
                    text: Arc::from("let short = 1;"),
                },
            },
            DiffVirtualRow::UnifiedLine {
                hunk_idx: 0,
                line: HunkLine {
                    kind: HunkLineKind::Added,
                    old_line: None,
                    new_line: Some(2),
                    text: Arc::from("let longer_line = compute_something_important(alpha, beta);"),
                },
            },
        ];

        assert_eq!(widest_unified_row_index(&rows), Some(2));
    }
}
