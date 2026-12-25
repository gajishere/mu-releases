//! The "sessions-first" additions of `mobile/PROTOCOL.md`: the shown session, targeted commands,
//! `needs_you`, folders, diffs, the held queue and run actions.
//!
//! As in `remote_cmds`, the decisions are plain functions and `impl MuApp` is the glue.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use chrono::Local;
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::model::{DiffLineKind, FlightEntry, ImageAttachment, Session, SessionMode};

use super::remote_cmds::{self, err_reply, ok_reply};
use super::chat_view::make_chat;
use super::remote_wire::{ActionsWire, CheckWire, HeldWire, head_str, json_len};
use super::runtime_perf::{PendingQuestionWire, question_wire};
use super::{ComposerDraft, MuApp, PendingQuestion, QueuedPrompt};

/// `needs_you` size limits.
const NEEDS_YOU_MAX: usize = 20;
/// Longest approval command shown in `needs_you`, and so the longest one a phone may approve for a
/// session it is not showing.
pub(super) const NEEDS_YOU_COMMAND_CAP: usize = 4 * 1024;
/// A question is sent whole or not at all (a cut option would be answered with altered text).
const NEEDS_YOU_QUESTION_CAP: usize = 16 * 1024;
const NEEDS_YOU_QUESTIONS_TOTAL: usize = 128 * 1024;
const FOLDERS_MAX: usize = 40;
const DIFF_FILES_MAX: usize = 500;
const DIFF_FILE_CAP: usize = 200 * 1024;
const HELD_MAX: usize = 20;
const HELD_TEXT_CAP: usize = 2 * 1024;
const EXECUTE_PLAN_PROMPT: &str = "Execute the plan above step by step.";

// ---------------------------------------------------------------------------
// which session
// ---------------------------------------------------------------------------

/// The session `id`, else the draft. Takes fields, not `&MuApp`, so the push can keep borrowing.
pub(super) fn session_or_draft<'a>(
    sessions: &'a [Session],
    draft: &'a Session,
    id: &str,
) -> &'a Session {
    sessions.iter().find(|s| s.id == id).unwrap_or(draft)
}

/// The viewed session while it exists, else the desktop's.
fn shown_id<'a>(sessions: &[Session], view: Option<&'a str>, desktop_id: &'a str) -> &'a str {
    view.filter(|v| sessions.iter().any(|s| s.id == *v))
        .unwrap_or(desktop_id)
}

/// Where the desktop's selection goes back to after acting elsewhere: by id (the list may have
/// been reordered); the draft (one past the end) if it was showing the draft.
fn restored_idx(sessions: &[Session], desktop_id: &str, old_idx: usize, old_len: usize) -> usize {
    match sessions.iter().position(|s| s.id == desktop_id) {
        Some(i) => i,
        None if old_idx >= old_len => sessions.len(),
        None => old_idx.min(sessions.len().saturating_sub(1)),
    }
}

/// Commands that act on one session and accept `target:true`.
fn is_session_scoped(action: &str) -> bool {
    remote_cmds::GUARDED_ACTIONS.contains(&action)
        || matches!(action, "worker_output" | "entries_before" | "tool_details" | "media")
}

/// The session a command acts on (`None`: it is not about one session), or the refusal.
fn route(
    action: &str,
    params: &Value,
    sessions: &[Session],
    shown: &str,
) -> Result<Option<String>, Value> {
    if !is_session_scoped(action) {
        return Ok(None);
    }
    if params.get("target") == Some(&json!(true)) {
        return match params.get("session_id").and_then(Value::as_str) {
            Some(id) if id == shown || sessions.iter().any(|s| s.id == id) => {
                Ok(Some(id.to_string()))
            }
            _ => Err(err_reply("session_not_found")),
        };
    }
    match remote_cmds::session_guard(action, params, shown) {
        Some(reply) => Err(reply),
        None => Ok(Some(shown.to_string())),
    }
}

/// A targeted `approve` must say how much of the command that phone displayed (`command_bytes`).
/// Without it, only what `needs_you` sends whole can be approved: the shown session is shared by
/// all phones, so it does not tell what THIS phone saw. Denying is always allowed.
fn targeted_approve_check(params: &Value, command: &str) -> Option<Value> {
    let approved = params.get("approved").and_then(Value::as_bool).unwrap_or(false);
    let whole = match params.get("command_bytes") {
        None | Some(Value::Null) => command.len() <= NEEDS_YOU_COMMAND_CAP,
        Some(n) => n.as_u64() == Some(command.len() as u64),
    };
    (approved && !whole).then(|| err_reply("open_session_to_approve"))
}

/// `answer_question{question_id}` must name the pending question.
pub(super) fn question_id_check(params: &Value, pending: Option<&str>) -> Option<Value> {
    match params.get("question_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if Some(id.as_str()) == pending => None,
        Some(_) => Some(err_reply("stale_question")),
    }
}

// ---------------------------------------------------------------------------
// needs_you
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct NeedsApprovalWire<'a> {
    id: &'a str,
    title: &'a str,
    command: &'a str,
    dangerous: bool,
    origin: &'a str,
    command_truncated: bool,
}

#[derive(Serialize)]
struct NeedsYouWire<'a> {
    session_id: &'a str,
    title: &'a str,
    approval: Option<NeedsApprovalWire<'a>>,
    approval_queued: usize,
    question: Option<PendingQuestionWire<'a>>,
}

/// Every session waiting on the user, newest request first, as a JSON array.
pub(super) fn needs_you_json<'a>(
    sessions: &'a [Session],
    is_running: impl Fn(&str) -> bool,
    approvals_queued: impl Fn(&str) -> usize,
    question_of: impl Fn(&str) -> Option<&'a PendingQuestion>,
    approval_shown_at: impl Fn(&str) -> Option<Instant>,
) -> String {
    let mut waiting: Vec<(&Session, Option<&PendingQuestion>, Option<Instant>)> = sessions
        .iter()
        .filter(|s| !s.archived || is_running(&s.id))
        .filter_map(|s| {
            let question = question_of(&s.id);
            if s.pending_approval.is_none() && question.is_none() {
                return None;
            }
            let asked = s
                .pending_approval
                .as_ref()
                .and_then(|_| approval_shown_at(&s.id))
                .max(question.map(|q| q.asked_at));
            Some((s, question, asked))
        })
        .collect();
    waiting.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.updated_at.cmp(&a.0.updated_at)));
    let mut question_bytes = 0usize;
    let out: Vec<NeedsYouWire<'_>> = waiting
        .into_iter()
        .take(NEEDS_YOU_MAX)
        .map(|(s, question, _)| NeedsYouWire {
            session_id: &s.id,
            title: head_str(&s.title, 512),
            approval: s.pending_approval.as_ref().map(|a| NeedsApprovalWire {
                id: head_str(&a.id, 256),
                title: head_str(&a.title, 512),
                command: head_str(&a.command, NEEDS_YOU_COMMAND_CAP),
                dangerous: a.dangerous,
                origin: head_str(&a.origin, 512),
                command_truncated: a.command.len() > NEEDS_YOU_COMMAND_CAP,
            }),
            approval_queued: approvals_queued(&s.id),
            question: question.map(question_wire).map(|mut q| {
                // Explanations are the first thing to go when the question is too big.
                if json_len(&q) > NEEDS_YOU_QUESTION_CAP {
                    q.drop_descriptions();
                }
                q
            }).filter(|q| {
                let len = json_len(q);
                let fits = len <= NEEDS_YOU_QUESTION_CAP
                    && question_bytes + len <= NEEDS_YOU_QUESTIONS_TOTAL;
                if fits {
                    question_bytes += len;
                }
                fits
            }),
        })
        .collect();
    serde_json::to_string(&out).unwrap_or_else(|_| "[]".into())
}

// ---------------------------------------------------------------------------
// folders
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct Folder {
    path: String,
    name: String,
    branch: String,
}

/// Existing folders the sessions use, most recent first.
fn folder_list(sessions: &[Session]) -> Vec<Folder> {
    let mut by_recency: Vec<&Session> = sessions.iter().filter(|s| s.has_folder()).collect();
    by_recency.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
    let mut seen = HashSet::new();
    by_recency
        .into_iter()
        .filter(|s| seen.insert(super::dir_key(&s.working_dir)))
        .filter(|s| std::path::Path::new(&s.working_dir).is_dir())
        .take(FOLDERS_MAX)
        .map(|s| Folder {
            path: s.working_dir.clone(),
            name: s.project_name(),
            branch: if s.branch == "…" { String::new() } else { s.branch.clone() },
        })
        .collect()
}

/// `new_session.folder`: absent, `""` (no folder) or exactly a path `folders` returns.
fn folder_param(params: &Value, sessions: &[Session]) -> Result<Option<String>, Value> {
    match params.get("folder") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(f))
            if f.is_empty() || folder_list(sessions).iter().any(|x| x.path == *f) =>
        {
            Ok(Some(f.clone()))
        }
        Some(_) => Err(err_reply("folder_not_allowed")),
    }
}

// ---------------------------------------------------------------------------
// diffs
// ---------------------------------------------------------------------------

fn diff_files_reply(sess: &Session) -> Value {
    let files: Vec<Value> = sess
        .diffs
        .iter()
        .take(DIFF_FILES_MAX)
        .map(|d| {
            json!({
                "path": d.path,
                "added": d.added,
                "removed": d.removed,
                "binary": crate::git::is_binary_file_diff(d),
            })
        })
        .collect();
    json!({"ok": true, "files": files, "branch": sess.branch})
}

/// Only a path `diff_files` listed, never a protected one; the text comes from the diff already
/// held in memory, so no file is read.
fn diff_file_reply(sess: &Session, path: &str, globs: &[String]) -> Value {
    let listed = &sess.diffs[..sess.diffs.len().min(DIFF_FILES_MAX)];
    let matching: Vec<_> = listed.iter().filter(|d| d.path == path).collect();
    let Some(file) = matching.first() else {
        return err_reply("file_not_found");
    };
    // As listed and as a full path: a glob may name a folder above the repository.
    let full = |p: &str| format!("{}/{p}", sess.working_dir);
    let protected = |p: &str| {
        [p.to_string(), full(p)]
            .iter()
            .any(|p| crate::backend::policy::path_protected(p, globs, &[]).is_some())
    };
    // A rename or copy shows the old file's content too.
    let from_protected = matching.iter().flat_map(|d| &d.lines).any(|l| {
        l.text
            .strip_prefix("rename from ")
            .or_else(|| l.text.strip_prefix("copy from "))
            .is_some_and(|p| protected(p.trim().trim_matches('"')))
    });
    if protected(path) || from_protected {
        return err_reply("protected_file");
    }
    let mut lines = Vec::new();
    let mut left = DIFF_FILE_CAP;
    let mut truncated = false;
    for line in &file.lines {
        let text = head_str(&line.text, left);
        let kind = match line.kind {
            DiffLineKind::Header => "h",
            DiffLineKind::Context => "c",
            DiffLineKind::Added => "a",
            DiffLineKind::Removed => "r",
        };
        lines.push(json!({"k": kind, "t": text}));
        // 20: the JSON around each line, so many short lines stay bounded too.
        left = left.saturating_sub(text.len() + 20);
        if text.len() < line.text.len() || left == 0 {
            truncated = text.len() < line.text.len() || lines.len() < file.lines.len();
            break;
        }
    }
    json!({"ok": true, "path": path, "lines": lines, "truncated": truncated})
}

// ---------------------------------------------------------------------------
// held queue
// ---------------------------------------------------------------------------

fn held_wire(held: &[QueuedPrompt]) -> Vec<HeldWire> {
    held.iter()
        .take(HELD_MAX)
        .map(|q| HeldWire {
            id: q.entry_id.clone(),
            text: head_str(&q.composer.text, HELD_TEXT_CAP).to_string(),
            truncated: q.composer.text.len() > HELD_TEXT_CAP,
            attachments: q.composer.images.len() + q.composer.files.len(),
        })
        .collect()
}

/// A phone follow-up held like the desktop's Queue mode: `text` is what the user typed, which
/// Edit restores.
fn queued_prompt(
    entry_id: String,
    text: String,
    agent_prompt: String,
    display_text: String,
    images: Vec<ImageAttachment>,
    files: Vec<PathBuf>,
) -> QueuedPrompt {
    QueuedPrompt {
        entry_id,
        agent_prompt,
        display_text,
        composer: ComposerDraft {
            text,
            images,
            files,
            reply_quote: None,
        },
    }
}

/// Replaces the typed text of a held message. `expanded` is `text` after skill expansion; the
/// reply quote and attached files are put back the way `submit_prompt` adds them.
fn edit_queued(q: &mut QueuedPrompt, text: &str, expanded: String) {
    let mut prompt = expanded;
    if let Some(quote) = &q.composer.reply_quote {
        let quoted: Vec<String> = quote.lines().map(|l| format!("> {l}")).collect();
        prompt = format!(
            "[Replying to quoted excerpt from previous AI response:]\n{}\n\n{prompt}",
            quoted.join("\n")
        );
    }
    if !q.composer.files.is_empty() {
        let lines: Vec<String> = q
            .composer
            .files
            .iter()
            .map(|p| format!("- Attached file: {}", p.display()))
            .collect();
        prompt = if prompt.is_empty() {
            format!("Inspect these attached files:\n{}", lines.join("\n"))
        } else {
            format!("{prompt}\n\nAttached files:\n{}", lines.join("\n"))
        };
    } else if prompt.is_empty() {
        prompt = "Please inspect the attached file(s) from my phone.".into();
    }
    // What follows the typed text in the transcript is the attachment label.
    let label = q
        .display_text
        .strip_prefix(q.composer.text.as_str())
        .unwrap_or("")
        .trim_start_matches('\n');
    let label = if q.composer.text.is_empty() { q.display_text.as_str() } else { label };
    q.display_text = match (text.is_empty(), label.is_empty()) {
        (true, _) => label.to_string(),
        (false, true) => text.to_string(),
        (false, false) => format!("{text}\n{label}"),
    };
    q.composer.text = text.to_string();
    q.agent_prompt = prompt;
}

// ---------------------------------------------------------------------------
// run actions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct RunState {
    running: bool,
    reviewing: bool,
    /// A revert / discard / apply is rewriting the folder.
    fs_busy: bool,
    plan_mode: bool,
    /// Plan mode and the last thing is a finished answer (the desktop's "Execute Plan" bar).
    plan_ready: bool,
    has_prompt: bool,
    has_folder: bool,
    /// A check of the work is running.
    checking: bool,
}

/// `chat_to_project{folder}`: only for an idle chat, and only to a folder `folders` returns.
fn chat_to_project_check(sess: &Session, running: bool, params: &Value, sessions: &[Session]) -> Result<PathBuf, Value> {
    if !sess.chat {
        return Err(err_reply("not_a_chat"));
    }
    let folder = folder_param(params, sessions)?
        .filter(|f| !f.is_empty())
        .ok_or_else(|| err_reply("folder_not_allowed"))?;
    if running {
        return Err(err_reply("run_active"));
    }
    Ok(folder.into())
}

/// The reply suggestion the phone shows: none while something else waits for the user or runs.
fn shown_suggestion(suggestion: Option<&String>, approval: bool, question: bool, running: bool) -> Option<String> {
    suggestion.filter(|_| !approval && !question && !running).cloned()
}

fn run_action_check(kind: &str, st: RunState) -> Result<(), &'static str> {
    match kind {
        "review" if st.running => Err("run_active"),
        "review" if st.reviewing => Err("review_active"),
        "retry" | "execute_plan" if st.running => Err("run_active"),
        // Only Plan mode: this never lifts Research.
        "execute_plan" if !st.plan_mode || !st.plan_ready => Err("no_plan"),
        "retry" if !st.has_prompt => Err("nothing_to_retry"),
        "review" | "retry" | "execute_plan" if st.fs_busy => Err("busy"),
        "review" | "retry" | "execute_plan" => Ok(()),
        "check" if !st.has_folder => Err("no_folder"),
        "check" if st.checking || st.fs_busy => Err("busy"),
        "check" => Ok(()),
        _ => Err("unknown_kind"),
    }
}

fn retry_text(entries: &[FlightEntry]) -> Option<String> {
    // A held message is in the list too, but has not run yet: it goes out on its own.
    let text = entries.iter().rev().find_map(|e| match e {
        FlightEntry::Prompt { text, badge, .. } if badge.as_deref() != Some("Queued") => {
            Some(super::chat_actions::strip_attached_suffix(text))
        }
        _ => None,
    })?;
    (!text.trim().is_empty()).then_some(text)
}

fn plan_ready(sess: &Session) -> bool {
    sess.mode() == SessionMode::Plan
        && matches!(
            super::last_meaningful_entry(&sess.entries),
            Some(FlightEntry::AgentTurn { streaming: false, .. })
        )
}

// ---------------------------------------------------------------------------
// glue on MuApp
// ---------------------------------------------------------------------------

/// What the snapshot needs beyond the sessions themselves, owned so the push tracker can be
/// borrowed mutably while it is used.
pub(super) struct SnapshotData {
    pub shown_id: String,
    pub desktop_id: String,
    pub needs_you: String,
    pub held: Vec<HeldWire>,
    pub actions: ActionsWire,
    pub queued: usize,
    pub suggestion: Option<String>,
    pub check: Option<CheckWire>,
}

impl MuApp {
    fn remote_shown_id(&self) -> String {
        let desktop = &self.active_session().id;
        shown_id(&self.sessions, self.remote_view.as_deref(), desktop).to_string()
    }

    fn run_state(&self, sid: &str) -> RunState {
        let Some(sess) = self.session_by_id(sid) else {
            return RunState::default();
        };
        RunState {
            running: self.active_runs.contains_key(sid),
            reviewing: self.bg_reviews.contains_key(sid),
            fs_busy: self.fs_ops_in_flight.contains(sid) || self.dir_has_fs_op(&sess.working_dir),
            plan_mode: sess.mode() == SessionMode::Plan,
            plan_ready: plan_ready(sess),
            has_prompt: retry_text(&sess.entries).is_some(),
            has_folder: sess.has_folder(),
            checking: self.proofs.status(sid).1,
        }
    }

    pub(super) fn remote_snapshot_data(&self) -> SnapshotData {
        let desktop_id = self.active_session().id.clone();
        let shown_id = self.remote_shown_id();
        let st = self.run_state(&shown_id);
        let held = self.held_queue.get(&shown_id).map(Vec::as_slice).unwrap_or_default();
        let queued = held.len()
            + self.active_runs.get(&shown_id).map_or(0, |r| r.queued_count);
        let shown = self.session_by_id(&shown_id);
        // The button also wants something to look at: changes, or an earlier check.
        let has_work = self.proofs.status(&shown_id).0 || shown.is_some_and(|s| !s.diffs.is_empty());
        SnapshotData {
            needs_you: needs_you_json(
                &self.sessions,
                |id| self.active_runs.contains_key(id),
                |id| self.approval_backlog.get(id).map_or(0, |q| q.len()),
                |id| self.pending_questions.get(id),
                |id| self.approval_shown_at.get(id).copied(),
            ),
            held: held_wire(held),
            actions: ActionsWire {
                review: run_action_check("review", st).is_ok(),
                retry: run_action_check("retry", st).is_ok(),
                execute_plan: run_action_check("execute_plan", st).is_ok(),
                check: has_work && run_action_check("check", st).is_ok(),
            },
            queued,
            suggestion: shown_suggestion(
                self.reply_suggestions.get(&shown_id),
                shown.is_some_and(|s| s.pending_approval.is_some()),
                self.pending_questions.contains_key(&shown_id),
                st.running,
            ),
            check: self.proofs.wire(&shown_id),
            shown_id,
            desktop_id,
        }
    }

    /// Records attention events while no phone is connected, so it can catch up later.
    pub(super) fn observe_remote_attention(&mut self) {
        let active_runs = &self.active_runs;
        let question_of = remote_cmds::question_text_fn(&self.pending_questions);
        self.remote_tracker.observe_attention(
            &self.sessions,
            &|id| active_runs.contains_key(id),
            &question_of,
        );
    }

    /// Picks the session a command is about and runs it there.
    pub(super) fn route_remote_command(
        &mut self,
        action: &str,
        params: &Value,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Value {
        let shown = self.remote_shown_id();
        let target = match route(action, params, &self.sessions, &shown) {
            Ok(Some(t)) => t,
            Ok(None) => return self.run_remote_action(action, params, cx),
            Err(reply) => return reply,
        };
        if action == "approve" && params.get("target") == Some(&json!(true)) {
            let command = self
                .session_by_id(&target)
                .and_then(|s| s.pending_approval.as_ref())
                .map_or("", |a| a.command.as_str());
            if let Some(reply) = targeted_approve_check(params, command) {
                return reply;
            }
        }
        self.on_session(&target, |this| this.run_remote_action(action, params, cx))
    }

    /// Runs `f` with `sid` as the active session, leaving what the desktop shows alone. Nothing
    /// `f` starts may read `active_session()` later.
    fn on_session(&mut self, sid: &str, f: impl FnOnce(&mut Self) -> Value) -> Value {
        let desktop_id = self.active_session().id.clone();
        if sid == desktop_id {
            return f(self);
        }
        let Some(idx) = self.sessions.iter().position(|s| s.id == sid) else {
            return err_reply("session_not_found");
        };
        let (old_idx, old_len) = (self.active_session_idx, self.sessions.len());
        let scroll = self.pending_scroll_bottom;
        let show_done = self.run_dock.show_done;
        let other_dirty = self.question_other_dirty;
        let node = self.selected_node_id.clone();
        self.active_session_idx = idx;
        self.remote_acting = true;
        let reply = f(self);
        self.remote_acting = false;
        self.active_session_idx =
            restored_idx(&self.sessions, &desktop_id, old_idx, old_len);
        self.pending_scroll_bottom = scroll;
        self.run_dock.show_done = show_done;
        self.question_other_dirty = other_dirty;
        self.selected_node_id = node;
        reply
    }

    fn set_remote_view(&mut self, view: Option<String>) {
        self.remote_view = view;
        // The shown session is always kept in the capped session list.
        self.remote_tracker.mark_sessions_summary_dirty();
    }

    /// The sessions-first commands. `None` means "not one of mine". The session-scoped ones run
    /// with their session already active (see `route_remote_command`).
    pub(super) fn remote_session_command(
        &mut self,
        action: &str,
        params: &Value,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Option<Value> {
        let str_param = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or("");
        Some(match action {
            "view_session" => {
                let view = match params.get("session_id") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(id)) if self.sessions.iter().any(|s| s.id == *id) => {
                        Some(id.clone())
                    }
                    Some(_) => return Some(err_reply("session_not_found")),
                };
                self.set_remote_view(view);
                json!({"ok": true, "state": self.remote_state_value()})
            }
            "new_chat" => {
                self.disarm_confirmations();
                self.set_remote_view(None);
                self.new_chat(cx);
                json!({"ok": true, "state": self.remote_state_value()})
            }
            "folders" => json!({"ok": true, "folders": folder_list(&self.sessions)}),
            "diff_files" | "diff_file" => {
                let sid = str_param("session_id").to_string();
                let Some(sess) = self.session_by_id(&sid) else {
                    return Some(err_reply("session_not_found"));
                };
                if action == "diff_files" {
                    let reply = diff_files_reply(sess);
                    self.refresh_diff_for_session(sid, cx);
                    reply
                } else {
                    let globs = crate::backend::pi::parse_protected_globs(
                        &self.config.safety.protected_globs,
                    );
                    diff_file_reply(sess, str_param("path"), &globs)
                }
            }
            "queue_edit" => self.queue_edit(str_param("id"), str_param("text"), cx),
            "queue_remove" => {
                let id = str_param("id");
                let sid = &self.active_session().id;
                if self.held_queue.get(sid).is_some_and(|l| l.iter().any(|q| q.entry_id == id)) {
                    self.remove_held(id, cx);
                    ok_reply()
                } else {
                    err_reply("queue_item_not_found")
                }
            }
            "queue_send_now" => {
                let sid = self.active_session().id.clone();
                if self.active_runs.contains_key(&sid) {
                    err_reply("run_active")
                } else if !self.held_queue.contains_key(&sid) {
                    err_reply("queue_item_not_found")
                } else if self.run_state(&sid).fs_busy {
                    err_reply("busy")
                } else {
                    self.send_held_now(cx);
                    ok_reply()
                }
            }
            "run_action" => self.run_action(str_param("kind"), cx),
            "chat_to_project" => {
                let sid = self.active_session().id.clone();
                let folder = match chat_to_project_check(
                    self.active_session(),
                    self.active_runs.contains_key(&sid),
                    params,
                    &self.sessions,
                ) {
                    Ok(f) => f,
                    Err(reply) => return Some(reply),
                };
                self.apply_workspace_folder(sid, folder, cx);
                // Refused: a file operation is running in that folder.
                if self.active_session().chat {
                    err_reply("busy")
                } else {
                    ok_reply()
                }
            }
            "start_task" => match self.start_side_task(str_param("task_id"), cx) {
                Ok(sid) => json!({"ok": true, "session_id": sid}),
                Err(code) => err_reply(code),
            },
            "dismiss_task" => {
                let id = str_param("task_id");
                if self.active_session().side_tasks.iter().any(|t| t.id == id) {
                    self.dismiss_side_task(id, cx);
                    ok_reply()
                } else {
                    err_reply("task_not_found")
                }
            }
            _ => return None,
        })
    }

    fn queue_edit(&mut self, id: &str, text: &str, cx: &mut gpui_kit::Context<Self>) -> Value {
        let sid = self.active_session().id.clone();
        let text = text.trim();
        self.rebuild_skills_cache_if_dirty();
        let expanded = crate::config::MuConfig::expand_universal_skill_prompt(
            text,
            &self.active_session_skills(),
        )
        .map_or_else(|| text.to_string(), |(_, expanded)| expanded);
        let Some(item) = self
            .held_queue
            .get_mut(&sid)
            .and_then(|l| l.iter_mut().find(|q| q.entry_id == id))
        else {
            return err_reply("queue_item_not_found");
        };
        if text.is_empty() && item.composer.images.is_empty() && item.composer.files.is_empty() {
            return err_reply("Empty prompt");
        }
        edit_queued(item, text, expanded);
        let display = item.display_text.clone();
        if let Some(FlightEntry::Prompt { text, .. }) = self
            .active_session_mut()
            .entries
            .iter_mut()
            .rev()
            .find(|e| matches!(e, FlightEntry::Prompt { id: eid, .. } if eid == id))
        {
            *text = display;
        }
        self.event_cache.invalidate_session_entries(&sid);
        self.persist_session(&sid, cx);
        cx.notify();
        ok_reply()
    }

    /// Holds a phone follow-up sent during a run (see `held_queue`).
    pub(super) fn hold_remote_followup(
        &mut self,
        text: String,
        agent_prompt: String,
        display_text: String,
        images: Vec<ImageAttachment>,
        files: Vec<PathBuf>,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        let sid = self.active_session().id.clone();
        let entry_id = Uuid::new_v4().to_string();
        self.held_queue.entry(sid.clone()).or_default().push(queued_prompt(
            entry_id.clone(),
            text,
            agent_prompt,
            display_text.clone(),
            images,
            files,
        ));
        self.active_session_mut().entries.push(FlightEntry::Prompt {
            id: entry_id,
            text: display_text,
            timestamp: Local::now(),
            checkpoint: None,
            badge: Some("Queued".into()),
        });
        self.bump_active_session_to_top();
        self.persist_session(&sid, cx);
        cx.notify();
    }

    /// What the desktop's Review / Retry / Execute Plan buttons do, without the composer.
    fn run_action(&mut self, kind: &str, cx: &mut gpui_kit::Context<Self>) -> Value {
        let sid = self.active_session().id.clone();
        if let Err(code) = run_action_check(kind, self.run_state(&sid)) {
            return err_reply(code);
        }
        match kind {
            "check" => match self.start_check(&sid, cx) {
                Ok(()) => ok_reply(),
                Err(_) => err_reply("busy"),
            },
            "review" => {
                self.trigger_diff_review(cx);
                ok_reply()
            }
            "retry" => {
                let text = retry_text(&self.active_session().entries).unwrap_or_default();
                self.submit_remote_prompt(text, false, Vec::new(), cx)
            }
            _ => {
                self.active_session_mut().set_mode(SessionMode::Build);
                let reply = self.submit_remote_prompt(
                    EXECUTE_PLAN_PROMPT.into(),
                    false,
                    Vec::new(),
                    cx,
                );
                if reply.get("ok") != Some(&json!(true)) {
                    self.active_session_mut().set_mode(SessionMode::Plan);
                }
                self.persist_session(&sid, cx);
                reply
            }
        }
    }

    /// `new_session{folder?, background?}`; `new_session{}` behaves as before.
    pub(super) fn remote_new_session(
        &mut self,
        params: &Value,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Value {
        let chat = params.get("chat") == Some(&json!(true));
        // A chat has no folder, whatever was sent.
        let folder = match folder_param(params, &self.sessions) {
            _ if chat => Ok(Some(String::new())),
            other => other,
        };
        let folder = match folder {
            Ok(f) => f,
            Err(reply) => return reply,
        };
        if params.get("background") != Some(&json!(true)) {
            self.set_remote_view(None);
            match folder {
                _ if chat => {
                    self.disarm_confirmations();
                    self.new_chat(cx);
                }
                None => self.create_session(cx),
                Some(f) => {
                    self.disarm_confirmations();
                    self.create_session_with_folder((!f.is_empty()).then(|| f.into()), cx);
                }
            }
            // Someone may be typing at the desktop.
            self.focus_new_session = false;
            return json!({"ok": true, "state": self.remote_state_value()});
        }
        let dir = folder.unwrap_or_else(|| self.active_session().working_dir.clone());
        let sid = self.new_background_session(dir, cx);
        if chat {
            if let Some(sess) = self.session_by_id_mut(&sid) {
                make_chat(sess);
            }
            self.persist_session(&sid, cx);
        }
        self.set_remote_view(Some(sid.clone()));
        json!({"ok": true, "session_id": sid})
    }

    /// Adds a session without changing what the desktop shows. Returns its id.
    pub(super) fn new_background_session(&mut self, dir: String, cx: &mut gpui_kit::Context<Self>) -> String {
        self.disarm_confirmations();
        let desktop_id = self.active_session().id.clone();
        let (old_idx, old_len) = (self.active_session_idx, self.sessions.len());
        let branch = if dir.trim().is_empty() { "no folder" } else { "…" };
        let sess = Session::new_blank(
            dir.clone(),
            branch.into(),
            self.default_new_session_nodes(),
            old_len + 1,
        );
        let sid = sess.id.clone();
        self.sessions.insert(0, sess);
        if old_len == 0 {
            // The draft cannot stay selected next to a real session (a send would go into the
            // draft), so the new one becomes the desktop's; typed text goes with it.
            self.active_session_idx = 0;
            if self.composer_session_id == desktop_id {
                self.composer_session_id = sid.clone();
            }
        } else {
            self.active_session_idx =
                restored_idx(&self.sessions, &desktop_id, old_idx, old_len);
        }
        self.persist_session(&sid, cx);
        if !dir.trim().is_empty() {
            self.refresh_diff_for_session(sid.clone(), cx);
        }
        cx.notify();
        sid
    }
}

#[cfg(test)]
mod tests;
