//! Phone-remote command layer (proto 2, see `mobile/PROTOCOL.md`).
//!
//! The validation and the state changes live in plain functions over `Session`s so they can be
//! unit-tested without a GPUI context; the `impl MuApp` block at the bottom is thin glue that
//! `handle_remote_command` in `app.rs` calls into.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use crate::media::{self, Piece, Source};
use crate::model::{
    EffortLevel, FlightEntry, ModelSpec, Session, SessionMode, is_delegated_worker_id,
    remote_visible_entries,
};
use crate::ui::session_tools::sanitize_title;

use super::MuApp;
use super::remote_wire::{REMOTE_COMMAND_CAP, RemoteSnapshotCtx, head_str, tail_str};
use super::runtime_perf::{entry_wire, mode_str, serialize_remote_state_snapshot_json_ctx};

/// Session titles set from the phone are cut to this many characters.
const TITLE_MAX_CHARS: usize = 80;
/// `worker_output.text` cap (the tail is kept).
const WORKER_OUTPUT_CAP: usize = 48 * 1024;
/// `tool_details` caps: the target, and all lines together.
const TOOL_DETAIL_TARGET_CAP: usize = 8 * 1024;
const TOOL_DETAIL_LINES_CAP: usize = 64 * 1024;
/// Longest side of a picture sent by `media`.
const MEDIA_MAX_SIDE: u32 = 1600;
/// `entries_before` page size cap.
const ENTRIES_PAGE_MAX: usize = 40;
/// Total decoded attachment bytes accepted in one prompt.
pub(super) const MAX_ATTACHMENTS_TOTAL: usize = 25 * 1024 * 1024;
/// `mobile-uploads/` is pruned to this many bytes ...
pub(super) const UPLOADS_MAX_BYTES: u64 = 500 * 1024 * 1024;
/// ... and to files younger than this.
pub(super) const UPLOADS_MAX_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const UPLOADS_DIR_NAME: &str = "mobile-uploads";

/// Whether a phone may switch on "bypass permissions" through `approve{bypass:true}`.
///
/// Owner decision: yes, but only with `bypass_confirmed: true` (the phone shows a confirm
/// dialog first). Returning `false` here makes every `bypass:true` request be ignored (the
/// approve still applies to that one request) with `bypass_ignored: true` in the reply.
pub(super) fn remote_bypass_allowed() -> bool {
    true
}

/// `set_bypass{on}`: the phone can only turn bypass OFF; turning it on goes through
/// `approve{bypass:true, bypass_confirmed:true}`.
pub(super) fn set_bypass_check(params: &Value) -> Result<(), Value> {
    match params.get("on").and_then(|v| v.as_bool()) {
        Some(false) => Ok(()),
        _ => Err(json!({"ok": false, "error": "use_approve_with_confirm"})),
    }
}

/// Every action the remote accepts. `mu_control` is deliberately absent: the phone never used it
/// and it can reconfigure the desktop, so it gets the same reply as any unknown action.
const KNOWN_ACTIONS: &[&str] = &[
    "state",
    "select_session",
    "new_session",
    "new_chat",
    "send_prompt",
    "upload_file",
    "stop",
    "cancel_worker",
    "continue",
    "approve",
    "answer_question",
    "rename_session",
    "pin_session",
    "archive_session",
    "compact",
    "set_plan_mode",
    "worker_output",
    "entries_before",
    "models",
    "set_stage_model",
    "set_bypass",
    "view_session",
    "folders",
    "diff_files",
    "diff_file",
    "queue_edit",
    "queue_remove",
    "queue_send_now",
    "run_action",
    "chat_to_project",
    "set_mode",
    "start_task",
    "dismiss_task",
    "tool_details",
    "media",
];

/// Commands that act on the active session and honour the optional `session_id` guard.
/// (`rename_session`/`pin_session`/`archive_session` take `session_id` as their target instead,
/// `new_session`/`select_session`/`upload_file` are exempt.)
pub(super) const GUARDED_ACTIONS: &[&str] = &[
    "send_prompt",
    "stop",
    "continue",
    "approve",
    "answer_question",
    "cancel_worker",
    "compact",
    "set_plan_mode",
    "set_stage_model",
    "queue_edit",
    "queue_remove",
    "queue_send_now",
    "run_action",
    "chat_to_project",
    "set_mode",
    "start_task",
    "dismiss_task",
];

pub(super) fn ok_reply() -> Value {
    json!({"ok": true})
}

pub(super) fn err_reply(code: &str) -> Value {
    json!({"ok": false, "error": code})
}

pub(super) fn rename_reply(title: &str) -> Value {
    json!({"ok": true, "title": title})
}

pub(super) fn pin_reply(pinned: bool) -> Value {
    json!({"ok": true, "pinned": pinned})
}

pub(super) fn archive_reply(archived: bool) -> Value {
    json!({"ok": true, "archived": archived})
}

/// The phone only knows Plan on/off: switching Plan "off" must not lift Research.
fn apply_plan_toggle(sess: &mut Session, on: bool) {
    if on {
        sess.set_mode(SessionMode::Plan);
    } else if sess.mode() == SessionMode::Plan {
        sess.set_mode(SessionMode::Build);
    }
}

/// `set_mode{mode}`: a chat has no modes.
fn mode_param(chat: bool, params: &Value) -> Result<SessionMode, &'static str> {
    if chat {
        return Err("not_in_chat");
    }
    match params.get("mode").and_then(Value::as_str) {
        Some("build") => Ok(SessionMode::Build),
        Some("plan") => Ok(SessionMode::Plan),
        Some("research") => Ok(SessionMode::Research),
        _ => Err("unknown_mode"),
    }
}

pub(super) fn plan_reply(on: bool) -> Value {
    json!({"ok": true, "plan_mode": on})
}

pub(super) fn bypass_off_reply() -> Value {
    json!({"ok": true, "bypass": false})
}

/// The success reply of an `approve`.
pub(super) fn approve_reply(req: &ApproveReq) -> Value {
    let mut reply = ok_reply();
    if req.apply_bypass {
        reply["bypass"] = json!(true);
    }
    if req.bypass_ignored {
        reply["bypass_ignored"] = json!(true);
    }
    reply
}

pub(super) fn is_known_action(action: &str) -> bool {
    KNOWN_ACTIONS.contains(&action)
}

pub(super) fn unknown_action_reply(action: &str) -> Value {
    json!({"ok": false, "error": format!("Unknown remote action: {action}")})
}

/// `Some(reply)` when the command carries a `session_id` that is not the active session.
pub(super) fn session_guard(action: &str, params: &Value, active_id: &str) -> Option<Value> {
    if !GUARDED_ACTIONS.contains(&action) {
        return None;
    }
    match params.get("session_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s == active_id => None,
        Some(_) => Some(json!({"ok": false, "error": "session_mismatch"})),
    }
}

// ---------------------------------------------------------------------------
// approve
// ---------------------------------------------------------------------------

/// The remote `approve` never auto-approves other queued requests, even with bypass: the phone
/// only ever showed the one request it confirmed.
pub(super) const REMOTE_APPROVES_QUEUED: bool = false;

/// A validated `approve` command.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ApproveReq {
    pub approved: bool,
    /// The phone asked for bypass and the owner policy allows it.
    pub apply_bypass: bool,
    /// The phone asked for bypass and it was refused.
    pub bypass_ignored: bool,
}

/// Validates an `approve` against the pending approval id. Pure: the caller applies the result.
pub(super) fn approve_precheck(params: &Value, pending_id: Option<&str>) -> Result<ApproveReq, Value> {
    approve_precheck_with(params, pending_id, remote_bypass_allowed())
}

fn approve_precheck_with(
    params: &Value,
    pending_id: Option<&str>,
    bypass_allowed: bool,
) -> Result<ApproveReq, Value> {
    let want = params
        .get("request_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(want) = want else {
        return Err(json!({"ok": false, "error": "request_id_required"}));
    };
    let Some(current) = pending_id else {
        return Err(json!({"ok": false, "error": "No pending approval"}));
    };
    if current != want {
        return Err(json!({"ok": false, "error": "stale_approval"}));
    }
    let approved = params
        .get("approved")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let bypass = params
        .get("bypass")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let allowed = bypass && bypass_allowed;
    let confirmed = params
        .get("bypass_confirmed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if approved && allowed && !confirmed {
        // Nothing changes, not even the approval: the phone re-sends after its confirm dialog.
        return Err(json!({"ok": false, "error": "bypass_needs_confirm"}));
    }
    Ok(ApproveReq {
        approved,
        apply_bypass: approved && allowed,
        bypass_ignored: bypass && !allowed,
    })
}

/// The backends already shorten a long command for the approval card, with `[truncated N chars]` as its last line
/// (`truncate_for_approval`, `wire_card_text`). A command that really ends like that is only refused here.
fn cut_by_backend(command: &str) -> bool {
    command
        .rsplit_once("\n[truncated ")
        .and_then(|(_, end)| end.strip_suffix(" chars]"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// `Some(reply)` when approving would accept a command the phone was not shown whole. Denying is
/// always allowed. The error is a sentence because older phones show it verbatim.
pub(super) fn unseen_command_reply(approved: bool, command: &str) -> Option<Value> {
    (approved && (command.len() > REMOTE_COMMAND_CAP || cut_by_backend(command)))
        .then(|| err_reply("This command is too long to show on the phone. Approve it on the desktop."))
}

// ---------------------------------------------------------------------------
// session management
// ---------------------------------------------------------------------------

fn session_id_param(params: &Value) -> &str {
    params
        .get("session_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

/// Renames a session; the title is whitespace-collapsed and cut to 80 chars, and the name is
/// locked against the AI auto-namer (as a rename on the desktop does).
pub(super) fn apply_rename(
    sessions: &mut [Session],
    sid: &str,
    raw_title: &str,
) -> Result<String, &'static str> {
    let Some(s) = sessions.iter_mut().find(|s| s.id == sid) else {
        return Err("session_not_found");
    };
    let Some(title) = sanitize_title(raw_title, TITLE_MAX_CHARS) else {
        return Err("empty_title");
    };
    s.title = title.clone();
    s.title_locked = true;
    Ok(title)
}

/// Sets the pinned flag; `Ok(true)` when it changed.
pub(super) fn apply_pin(sessions: &mut [Session], sid: &str, pinned: bool) -> Result<bool, &'static str> {
    let Some(s) = sessions.iter_mut().find(|s| s.id == sid) else {
        return Err("session_not_found");
    };
    let changed = s.pinned != pinned;
    s.pinned = pinned;
    Ok(changed)
}

fn effort_from_str(raw: &str) -> Option<EffortLevel> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" => Some(EffortLevel::Low),
        "med" | "medium" => Some(EffortLevel::Medium),
        "high" => Some(EffortLevel::High),
        "xhigh" => Some(EffortLevel::XHigh),
        "max" => Some(EffortLevel::Max),
        _ => None,
    }
}

fn model_json(m: &ModelSpec) -> Value {
    json!({
        "id": m.cli_model_id,
        "name": m.display_name,
        "provider": m.provider.cli_label(),
    })
}

/// `models{}`: the read-only catalog the stage pickers offer.
pub(super) fn models_reply(catalog: &[ModelSpec]) -> Value {
    json!({
        "ok": true,
        "models": catalog.iter().map(model_json).collect::<Vec<_>>(),
        "efforts": EffortLevel::all().iter().map(|e| e.cli_value()).collect::<Vec<_>>(),
    })
}

/// `set_stage_model`: changes only the model and effort of one stage, never while a run is
/// active, and only to a catalog model and a known effort.
pub(super) fn apply_stage_model(
    sess: &mut Session,
    catalog: &[ModelSpec],
    run_active: bool,
    params: &Value,
) -> Value {
    if run_active {
        return json!({"ok": false, "error": "run_active"});
    }
    let Some(stage) = params
        .get("stage")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .filter(|&i| i < sess.nodes.len())
    else {
        return json!({"ok": false, "error": "stage_not_found"});
    };
    let model_id = params.get("model_id").and_then(|v| v.as_str()).unwrap_or("");
    let Some(model) = ModelSpec::resolve_from_catalog(model_id, catalog) else {
        return json!({"ok": false, "error": "unknown_model"});
    };
    let effort_raw = params.get("effort").and_then(|v| v.as_str()).unwrap_or("");
    let Some(effort) = effort_from_str(effort_raw) else {
        return json!({"ok": false, "error": "unknown_effort"});
    };
    let node = &mut sess.nodes[stage];
    node.model = model;
    node.effort = effort;
    json!({
        "ok": true,
        "stage": stage,
        "model": model_json(&node.model),
        "effort": node.effort.cli_value(),
    })
}

// ---------------------------------------------------------------------------
// read-only queries
// ---------------------------------------------------------------------------

/// `worker_output{worker_id}`: the full output of a Subagents row, or the body of a delegated
/// bubble. At most 48 KB, the tail kept.
pub(super) fn worker_output_reply(sess: &Session, worker_id: &str) -> Value {
    let id = worker_id.trim();
    if id.is_empty() {
        return json!({"ok": false, "error": "worker_not_found"});
    }
    let text: Option<&str> = sess
        .active_workers
        .iter()
        .find(|w| w.id == id)
        .map(|w| w.full_output.as_str())
        .or_else(|| {
            sess.entries.iter().find_map(|e| match e {
                FlightEntry::AgentTurn { id: tid, body, .. }
                    if tid == id && is_delegated_worker_id(tid) =>
                {
                    Some(body.as_str())
                }
                _ => None,
            })
        });
    let Some(text) = text else {
        return json!({"ok": false, "error": "worker_not_found"});
    };
    json!({
        "ok": true,
        "text": tail_str(text, WORKER_OUTPUT_CAP),
        "truncated": text.len() > WORKER_OUTPUT_CAP,
    })
}

fn entry_id(e: &FlightEntry) -> Option<&str> {
    match e {
        FlightEntry::Prompt { id, .. } | FlightEntry::AgentTurn { id, .. } if !id.is_empty() => {
            Some(id)
        }
        _ => None,
    }
}

/// `entries_before{id,limit}`: the (at most 40) remote-visible entries just before entry `id` (its last
/// occurrence: a lead reuses one turn id for every reply, only prompt ids are unique).
pub(super) fn entries_before_reply(sess: &Session, params: &Value) -> Value {
    let id = params.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let limit = params
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|v| (v as usize).clamp(1, ENTRIES_PAGE_MAX))
        .unwrap_or(ENTRIES_PAGE_MAX);
    let visible: Vec<&FlightEntry> = remote_visible_entries(&sess.entries).collect();
    let Some(pos) = visible.iter().rposition(|e| !id.is_empty() && entry_id(e) == Some(id)) else {
        return json!({"ok": false, "error": "entry_not_found"});
    };
    let start = pos.saturating_sub(limit);
    let entries: Vec<Value> = visible[start..pos]
        .iter()
        .map(|e| serde_json::to_value(entry_wire(e)).unwrap_or(Value::Null))
        .collect();
    json!({"ok": true, "entries": entries, "has_more": start > 0})
}

// ---------------------------------------------------------------------------
// tool details
// ---------------------------------------------------------------------------

/// Whether the protected globs cover `path`, as written or inside the session's folder.
fn protected(path: &str, working_dir: &str, globs: &[String]) -> bool {
    [path.to_string(), format!("{working_dir}/{path}")]
        .iter()
        .any(|p| crate::backend::policy::path_protected(p, globs, &[]).is_some())
}

/// `tool_details{tool_id}`: what is stored of one tool call. Never one that touches a protected
/// file: its stored input or output can hold the file's text.
pub(super) fn tool_details_reply(sess: &Session, tool_id: &str, globs: &[String]) -> Value {
    let tool = sess.entries.iter().rev().find_map(|e| match e {
        FlightEntry::AgentTurn { tools, .. } => tools.iter().find(|t| t.id == tool_id),
        _ => None,
    });
    let Some(tool) = tool else {
        return err_reply("tool_not_found");
    };
    // The target is a path or a command line: each word of a command is looked at too. A list of
    // changed files is one path per line.
    // Whole commands and inputs that are too long to be one path are not taken for one.
    let whole = std::iter::once(tool.target.as_str())
        .chain(tool.lines.iter().map(String::as_str))
        .filter(|p| p.len() < 1024);
    let words = tool.target.split(|c: char| c.is_whitespace() || "\"'=<>|;&()".contains(c));
    if whole.chain(words).filter(|p| !p.is_empty()).any(|p| protected(p, &sess.working_dir, globs)) {
        return err_reply("protected_file");
    }
    let target = head_str(&tool.target, TOOL_DETAIL_TARGET_CAP);
    let mut truncated = target.len() < tool.target.len();
    let mut left = TOOL_DETAIL_LINES_CAP;
    let mut lines = Vec::new();
    for line in &tool.lines {
        if left == 0 {
            truncated = true;
            break;
        }
        let text = head_str(line, left);
        truncated |= text.len() < line.len();
        lines.push(text);
        left = left.saturating_sub(text.len() + 1);
    }
    json!({
        "ok": true,
        "verb": head_str(&tool.verb, 256),
        "target": target,
        "added": tool.added,
        "removed": tool.removed,
        "lines": lines,
        "truncated": truncated,
    })
}

// ---------------------------------------------------------------------------
// media
// ---------------------------------------------------------------------------

/// Whether `src` is a picture the session's transcript shows: in an answer, a `show_media` note or
/// a prompt's attachments.
fn shows_picture(sess: &Session, src: &str) -> bool {
    sess.entries.iter().any(|e| match e {
        FlightEntry::AgentTurn { body, .. } => {
            body.contains("![")
                && crate::model::split_markdown_code_blocks(body).iter().any(|seg| match seg {
                    crate::model::MarkdownSegment::Prose(text) => crate::media::split_prose(text)
                        .into_iter()
                        .flatten()
                        .any(|p| matches!(p, Piece::Media(shown) if shown.iter().any(|s| s.src == src))),
                    _ => false,
                })
        }
        FlightEntry::SystemNote { text, is_error: false } => {
            crate::media::parse_note(text).is_some_and(|(files, _)| files.iter().any(|f| f == src))
        }
        FlightEntry::Prompt { text, .. } => crate::media::prompt_media(text).1.iter().any(|m| m.1 == src),
        _ => false,
    })
}

/// An allowed picture, ready to be read off the UI thread.
#[derive(Debug)]
pub(super) struct MediaJob {
    path: PathBuf,
    globs: Vec<String>,
}

/// `media{src}`: only a picture the transcript or an open question (`asked`) really shows is ever
/// opened. Touches no file.
pub(super) fn media_job(sess: &Session, asked: &[&str], src: &str, globs: &[String]) -> Result<MediaJob, Value> {
    if matches!(media::resolve(src, None), Source::Web(_)) {
        return Err(err_reply("not_local"));
    }
    // A Markdown parser on the phone may hand back `%20` for a space.
    let decoded = media::percent_decode(src);
    let listed = [src, decoded.as_str()].into_iter().find(|s| asked.contains(s) || shows_picture(sess, s));
    let wd = sess.has_folder().then_some(sess.working_dir.as_str());
    match listed.map(|s| media::resolve(s, wd)) {
        Some(Source::File(path))
            if media::kind_of(&path) == Some(media::Kind::Picture)
                && !protected(&path.to_string_lossy(), &sess.working_dir, globs) =>
        {
            Ok(MediaJob { path, globs: globs.to_vec() })
        }
        Some(Source::Web(_)) => Err(err_reply("not_local")),
        _ => Err(err_reply("media_not_found")),
    }
}

impl MediaJob {
    pub(super) fn reply(&self) -> Value {
        self.encode().unwrap_or_else(|| err_reply("media_not_found"))
    }

    fn encode(&self) -> Option<Value> {
        // A link may lead into a protected folder.
        let real = std::fs::canonicalize(&self.path).ok()?;
        if crate::backend::policy::path_protected(&real.to_string_lossy(), &self.globs, &[]).is_some() {
            return None;
        }
        let decoded = media::decode(&self.path, MEDIA_MAX_SIDE, MEDIA_MAX_SIDE).ok()?;
        let mut rgba = decoded.frames.into_iter().next()?.into_buffer();
        rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let mut img = image::DynamicImage::ImageRgba8(rgba);
        // An SVG may be rendered at up to twice its size.
        if img.width() > MEDIA_MAX_SIDE || img.height() > MEDIA_MAX_SIDE {
            img = img.thumbnail(MEDIA_MAX_SIDE, MEDIA_MAX_SIDE);
        }
        let (width, height) = (img.width(), img.height());
        let see_through = img.as_rgba8().is_some_and(|i| i.pixels().any(|p| p.0[3] != 255));
        let mut bytes = std::io::Cursor::new(Vec::new());
        let mime = if see_through {
            img.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
            "image/png"
        } else {
            let jpeg = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85);
            img.into_rgb8().write_with_encoder(jpeg).ok()?;
            "image/jpeg"
        };
        Some(json!({
            "ok": true,
            "mime": mime,
            "base64": crate::notify::encode_base64(&bytes.into_inner()),
            "width": width,
            "height": height,
        }))
    }
}

// ---------------------------------------------------------------------------
// uploads
// ---------------------------------------------------------------------------

/// Decoded size of a standard base64 string, without decoding it.
pub(super) fn b64_decoded_len(s: &str) -> usize {
    let s = s.trim_end();
    let pad = s.bytes().rev().take(2).filter(|&b| b == b'=').count();
    (s.len() / 4 * 3 + (s.len() % 4) * 3 / 4).saturating_sub(pad)
}

/// Rejects a prompt whose attachments add up to more than 25 MB decoded (before anything is
/// written to disk).
pub(super) fn check_attachments_total(attachments: &[Value]) -> Result<(), String> {
    let total: usize = attachments
        .iter()
        .filter_map(|a| a.get("base64_data").and_then(|v| v.as_str()))
        .map(b64_decoded_len)
        .sum();
    if total > MAX_ATTACHMENTS_TOTAL {
        return Err("Attachments exceed the 25 MB total limit".into());
    }
    Ok(())
}

/// Prunes `mobile-uploads/` to [`UPLOADS_MAX_BYTES`] and [`UPLOADS_MAX_AGE`].
pub(super) fn prune_uploads(dir: &Path) -> usize {
    prune_uploads_at(dir, UPLOADS_MAX_BYTES, UPLOADS_MAX_AGE, SystemTime::now())
}

/// Deletes regular files directly inside `dir` that are older than `max_age`, then the oldest
/// ones until the folder is within `max_bytes`. Returns how many files were deleted.
///
/// Safety: only a folder literally named `mobile-uploads` is touched, only its direct children
/// are looked at (no recursion, so no `..` or nested paths), and symlinks and sub-folders are
/// skipped (decided with `symlink_metadata`, which never follows a link).
pub(super) fn prune_uploads_at(
    dir: &Path,
    max_bytes: u64,
    max_age: Duration,
    now: SystemTime,
) -> usize {
    prune_uploads_keeping(dir, max_bytes, max_age, now, None)
}

/// Prune after a write: like [`prune_uploads`] but never deletes `keep` (the file just written).
pub(super) fn prune_uploads_after_write(dir: &Path, keep: &Path) -> usize {
    prune_uploads_keeping(dir, UPLOADS_MAX_BYTES, UPLOADS_MAX_AGE, SystemTime::now(), Some(keep))
}

fn prune_uploads_keeping(
    dir: &Path,
    max_bytes: u64,
    max_age: Duration,
    now: SystemTime,
    keep: Option<&Path>,
) -> usize {
    if dir.file_name().and_then(|n| n.to_str()) != Some(UPLOADS_DIR_NAME) {
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(SystemTime, u64, std::path::PathBuf)> = Vec::new();
    for ent in rd.flatten() {
        let path = ent.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(now);
        files.push((modified, meta.len(), path));
    }
    files.sort_by_key(|f| f.0);
    let mut deleted = 0usize;
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (modified, len, path) in &files {
        if keep == Some(path.as_path()) {
            continue;
        }
        let too_old = now.duration_since(*modified).is_ok_and(|age| age > max_age);
        if !(too_old || total > max_bytes) {
            // Oldest first: once one file is young enough and the size fits, so is the rest.
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            deleted += 1;
            total = total.saturating_sub(*len);
        }
    }
    deleted
}

pub(super) fn now_epoch_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// `session id -> text of its pending question` (the active item's question), for the snapshot's
/// `needs_input` flags and `attention` events.
pub(super) fn question_text_fn(
    pending: &std::collections::HashMap<String, super::PendingQuestion>,
) -> impl Fn(&str) -> Option<String> + '_ {
    move |id: &str| {
        pending.get(id).map(|pq| {
            pq.items
                .get(pq.active_idx)
                .map(|it| it.question.clone())
                .unwrap_or_default()
        })
    }
}

// ---------------------------------------------------------------------------
// glue on MuApp
// ---------------------------------------------------------------------------

impl MuApp {
    /// The `state` snapshot as a `Value`: the very JSON the push ticker sends, parsed, so the two
    /// can never drift apart.
    pub(super) fn remote_state_value(&self) -> Value {
        let data = self.remote_snapshot_data();
        let active = super::remote_sessions::session_or_draft(
            &self.sessions,
            &self.draft_session,
            &data.shown_id,
        );
        let sid = active.id.as_str();
        let question_of = question_text_fn(&self.pending_questions);
        let ctx = RemoteSnapshotCtx {
            queued: data.queued,
            desktop_id: Some(&data.desktop_id),
            needs_you: &data.needs_you,
            held: &data.held,
            actions: data.actions,
            suggestion: data.suggestion.as_deref(),
            check: data.check.as_ref(),
            activity: self.activity.log(sid),
            question_of: &question_of,
            now: Instant::now(),
            now_ms: now_epoch_ms(),
            bypass: self.config.safety.bypass_permissions,
            attention: Some(self.remote_tracker.attention()),
        };
        let mut cache = None;
        let json = serialize_remote_state_snapshot_json_ctx(
            &self.sessions,
            active,
            |id| self.active_runs.contains_key(id),
            self.bg_reviews.contains_key(sid),
            self.approval_backlog
                .get(sid)
                .map(std::collections::VecDeque::len)
                .unwrap_or(0),
            self.pending_questions.get(sid),
            &self.provider_quotas,
            self.config.providers.gemini_on_ultra(),
            &mut cache,
            true,
            &ctx,
        );
        serde_json::from_str(&json).unwrap_or_else(|_| json!({}))
    }

    /// `approve`: `request_id` required, bypass governed by [`remote_bypass_allowed`].
    pub(super) fn remote_approve(
        &mut self,
        params: &Value,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Value {
        let pending = self
            .active_session()
            .pending_approval
            .as_ref()
            .map(|r| r.id.clone());
        let req = match approve_precheck(params, pending.as_deref()) {
            Ok(r) => r,
            Err(reply) => return reply,
        };
        let command = self.active_session().pending_approval.as_ref().map(|r| r.command.as_str());
        if let Some(reply) = unseen_command_reply(req.approved, command.unwrap_or("")) {
            return reply;
        }
        let sid = self.active_session().id.clone();
        if req.approved && self.approval_too_fresh(&sid) {
            return json!({"ok": false, "error": "approval_too_fresh"});
        }
        if req.apply_bypass {
            self.config.safety.bypass_permissions = true;
            let _ = self.save_config();
        }
        // Remote approve + bypass: approve only the confirmed request. Bypass applies to
        // requests that arrive later; already-queued ones the phone never showed stay pending
        // (`approve_all_queued` is deliberately false here; see PROTOCOL.md).
        self.resolve_approval_inner(pending.as_deref(), req.approved, REMOTE_APPROVES_QUEUED, cx);
        if req.apply_bypass {
            self.remote_tracker.mark_dirty();
        }
        approve_reply(&req)
    }

    /// The proto-2 commands. `None` means "not one of mine".
    pub(super) fn remote_extra_command(
        &mut self,
        action: &str,
        params: &Value,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Option<Value> {
        let reply = match action {
            "rename_session" => {
                let sid = session_id_param(params).to_string();
                let raw = params.get("title").and_then(|v| v.as_str()).unwrap_or("");
                match apply_rename(&mut self.sessions, &sid, raw) {
                    Ok(title) => {
                        self.persist_session(&sid, cx);
                        cx.notify();
                        rename_reply(&title)
                    }
                    Err(e) => err_reply(e),
                }
            }
            "pin_session" => {
                let sid = session_id_param(params).to_string();
                let pinned = params.get("pinned").and_then(|v| v.as_bool()).unwrap_or(true);
                match apply_pin(&mut self.sessions, &sid, pinned) {
                    Ok(changed) => {
                        if changed {
                            self.persist_session(&sid, cx);
                            cx.notify();
                        }
                        pin_reply(pinned)
                    }
                    Err(e) => err_reply(e),
                }
            }
            "archive_session" => {
                let sid = session_id_param(params).to_string();
                let want = params
                    .get("archived")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                match self.sessions.iter().find(|s| s.id == sid).map(|s| s.archived) {
                    None => err_reply("session_not_found"),
                    Some(now) if now == want => archive_reply(want),
                    Some(_) => {
                        // Reuses the desktop handler (it moves the selection off an archived
                        // active session, and refuses to archive the only visible one).
                        self.toggle_session_archive(&sid, cx);
                        let now = self.sessions.iter().find(|s| s.id == sid).map(|s| s.archived);
                        if now == Some(want) {
                            archive_reply(want)
                        } else {
                            err_reply("cannot_archive_only_visible_session")
                        }
                    }
                }
            }
            "compact" => {
                let sid = self.active_session().id.clone();
                if self.active_runs.contains_key(&sid) {
                    err_reply("run_active")
                } else {
                    self.compact_session_context(cx);
                    ok_reply()
                }
            }
            "set_plan_mode" if self.active_session().chat => err_reply("not_in_chat"),
            "set_plan_mode" => {
                let on = params.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
                let sess = self.active_session_mut();
                apply_plan_toggle(sess, on);
                let on = sess.mode() == SessionMode::Plan;
                self.persist_sessions(cx);
                cx.notify();
                plan_reply(on)
            }
            "set_mode" => match mode_param(self.active_session().chat, params) {
                Err(code) => err_reply(code),
                Ok(mode) => {
                    // Like the composer's mode button, this works during a run too.
                    self.set_session_mode(mode, cx);
                    json!({"ok": true, "mode": mode_str(self.active_session().mode())})
                }
            },
            "tool_details" => {
                let tool_id = params.get("tool_id").and_then(Value::as_str).unwrap_or("");
                let globs = crate::backend::pi::parse_protected_globs(&self.config.safety.protected_globs);
                tool_details_reply(self.active_session(), tool_id, &globs)
            }
            "media" => {
                let src = params.get("src").and_then(Value::as_str).unwrap_or("");
                let globs = crate::backend::pi::parse_protected_globs(&self.config.safety.protected_globs);
                let asked = self.pending_questions.get(&self.active_session().id);
                let asked: Vec<&str> = asked.iter().flat_map(|q| &q.items).flat_map(|i| &i.pictures).map(String::as_str).filter(|s| !s.is_empty()).collect();
                match media_job(self.active_session(), &asked, src, &globs) {
                    Err(reply) => reply,
                    Ok(job) => {
                        // The reply is made where this command's answer is sent.
                        self.remote_media_job = Some(job);
                        ok_reply()
                    }
                }
            }
            "worker_output" => {
                let wid = params.get("worker_id").and_then(|v| v.as_str()).unwrap_or("");
                worker_output_reply(self.active_session(), wid)
            }
            "entries_before" => entries_before_reply(self.active_session(), params),
            "models" => models_reply(&self.provider_catalog.models),
            "set_bypass" => match set_bypass_check(params) {
                Err(reply) => reply,
                Ok(()) => {
                    if self.config.safety.bypass_permissions {
                        self.toggle_bypass_permissions(cx);
                    }
                    self.remote_tracker.mark_dirty();
                    bypass_off_reply()
                }
            },
            "set_stage_model" => {
                let sid = self.active_session().id.clone();
                let busy = self.active_runs.contains_key(&sid) || self.bg_reviews.contains_key(&sid);
                let catalog = self.provider_catalog.models.clone();
                let reply = apply_stage_model(self.active_session_mut(), &catalog, busy, params);
                if reply.get("ok") == Some(&json!(true)) {
                    self.persist_session(&sid, cx);
                    cx.notify();
                }
                reply
            }
            _ => return self.remote_session_command(action, params, cx),
        };
        Some(reply)
    }
}

#[cfg(test)]
mod fixtures;

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::model::{
        ActiveWorkerSnapshot, AgentNode, AgentRoleKind, EffortLevel, FlightEntry, Provider,
        SandboxMode, TokenUsage, WorkerActivity, WorkerRunStatus,
    };

    fn session(id: &str) -> Session {
        let mut s = Session::new_blank(
            "C:/repo/demo".into(),
            "main".into(),
            AgentNode::default_chain(),
            1,
        );
        s.id = id.into();
        s
    }

    pub(crate) fn turn(id: &str, body: &str) -> FlightEntry {
        FlightEntry::AgentTurn {
            id: id.into(),
            role: "Lead".into(),
            kind: AgentRoleKind::Lead,
            model: ModelSpec::opus(),
            effort: EffortLevel::Medium,
            ultracode: false,
            worker_badge: None,
            body: body.into(),
            duration_label: "1.0s".into(),
            tokens: TokenUsage::default(),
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

    fn prompt(id: &str, text: &str) -> FlightEntry {
        FlightEntry::Prompt {
            id: id.into(),
            text: text.into(),
            timestamp: chrono::Local::now(),
            checkpoint: None,
            badge: None,
        }
    }

    #[test]
    fn mu_control_is_rejected_like_any_unknown_action() {
        assert!(!is_known_action("mu_control"));
        assert!(!is_known_action("definitely_not_a_command"));
        assert_eq!(
            unknown_action_reply("mu_control"),
            json!({"ok": false, "error": "Unknown remote action: mu_control"})
        );
        for a in GUARDED_ACTIONS {
            assert!(is_known_action(a), "{a} must be a known action");
        }
        for a in [
            "rename_session",
            "pin_session",
            "archive_session",
            "compact",
            "set_plan_mode",
            "worker_output",
            "entries_before",
            "models",
            "set_stage_model",
            "set_bypass",
        ] {
            assert!(is_known_action(a), "{a} must be a known action");
        }
    }

    #[test]
    fn session_id_guard_blocks_a_mismatch_and_nothing_else() {
        let other = json!({"session_id": "s-other"});
        let same = json!({"session_id": "s-active"});
        for a in GUARDED_ACTIONS {
            assert_eq!(
                session_guard(a, &other, "s-active"),
                Some(json!({"ok": false, "error": "session_mismatch"})),
                "{a}"
            );
            assert_eq!(session_guard(a, &same, "s-active"), None, "{a}");
            assert_eq!(session_guard(a, &json!({}), "s-active"), None, "{a}");
            assert_eq!(session_guard(a, &json!({"session_id": null}), "s-active"), None);
            // A non-string id can never match.
            assert!(session_guard(a, &json!({"session_id": 7}), "s-active").is_some());
        }
        // Exempt: session_id is a target (or irrelevant) there, not a guard.
        for a in ["new_session", "select_session", "rename_session", "pin_session", "archive_session", "upload_file", "state"] {
            assert_eq!(session_guard(a, &other, "s-active"), None, "{a}");
        }
    }

    #[test]
    fn a_command_too_long_to_show_cannot_be_approved_from_the_phone() {
        let fits = "a".repeat(REMOTE_COMMAND_CAP);
        let long = "a".repeat(REMOTE_COMMAND_CAP + 1);
        assert_eq!(unseen_command_reply(true, &fits), None);
        assert!(unseen_command_reply(true, &long).is_some());
        assert_eq!(unseen_command_reply(false, &long), None, "deny always works");
        // Shortened for the card before it got here: the phone saw only the start of it.
        let cut = crate::backend::truncate_for_approval(&"a".repeat(9000), 8000);
        assert!(unseen_command_reply(true, &cut).is_some());
        assert_eq!(unseen_command_reply(false, &cut), None);
        assert_eq!(unseen_command_reply(true, "echo '[truncated 5 chars]' && ls"), None);
    }

    #[test]
    fn approve_requires_a_request_id() {
        let pending = Some("req-1");
        for p in [
            json!({"approved": true}),
            json!({"approved": true, "request_id": ""}),
            json!({"approved": true, "request_id": "  "}),
            json!({"approved": true, "request_id": 5}),
        ] {
            assert_eq!(
                approve_precheck(&p, pending).unwrap_err(),
                json!({"ok": false, "error": "request_id_required"})
            );
        }
        // Required even when nothing is pending: the id check comes first.
        assert_eq!(
            approve_precheck(&json!({"approved": true}), None).unwrap_err()["error"],
            "request_id_required"
        );
        assert_eq!(
            approve_precheck(&json!({"approved": true, "request_id": "req-1"}), None).unwrap_err()["error"],
            "No pending approval"
        );
        assert_eq!(
            approve_precheck(&json!({"approved": true, "request_id": "old"}), pending).unwrap_err()["error"],
            "stale_approval"
        );
        let ok = approve_precheck(&json!({"approved": true, "request_id": "req-1"}), pending).unwrap();
        assert_eq!(
            ok,
            ApproveReq {
                approved: true,
                apply_bypass: false,
                bypass_ignored: false
            }
        );
        assert_eq!(approve_reply(&ok), json!({"ok": true}));
    }

    #[test]
    fn bypass_needs_an_explicit_confirmation() {
        let pending = Some("req-1");
        let ask = json!({"approved": true, "request_id": "req-1", "bypass": true});
        // Without `bypass_confirmed` nothing changes and the request is not approved either.
        assert_eq!(
            approve_precheck(&ask, pending).unwrap_err(),
            json!({"ok": false, "error": "bypass_needs_confirm"})
        );
        let mut confirmed = ask.clone();
        confirmed["bypass_confirmed"] = json!(true);
        let req = approve_precheck(&confirmed, pending).unwrap();
        assert!(req.approved && req.apply_bypass && !req.bypass_ignored);
        assert_eq!(approve_reply(&req), json!({"ok": true, "bypass": true}));
        // A denial never turns bypass on, confirmed or not.
        let deny = json!({"approved": false, "request_id": "req-1", "bypass": true, "bypass_confirmed": true});
        let req = approve_precheck(&deny, pending).unwrap();
        assert!(!req.approved && !req.apply_bypass);
        // A stale request id wins over the bypass check.
        let stale = json!({"approved": true, "request_id": "x", "bypass": true});
        assert_eq!(approve_precheck(&stale, pending).unwrap_err()["error"], "stale_approval");
    }

    #[test]
    fn bypass_is_ignored_and_config_untouched_when_the_policy_is_off() {
        // Policy off: the approve still applies, bypass is not applied (so the caller never
        // touches `config.safety`), and the reply says so.
        let p = json!({"approved": true, "request_id": "req-1", "bypass": true, "bypass_confirmed": true});
        let req = approve_precheck_with(&p, Some("req-1"), false).unwrap();
        assert!(req.approved);
        assert!(!req.apply_bypass);
        assert!(req.bypass_ignored);
        assert_eq!(approve_reply(&req), json!({"ok": true, "bypass_ignored": true}));
        // The shipped policy.
        assert!(remote_bypass_allowed());
    }

    #[test]
    fn set_bypass_can_only_turn_it_off() {
        assert!(set_bypass_check(&json!({"on": false})).is_ok());
        for p in [json!({"on": true}), json!({}), json!({"on": "no"})] {
            assert_eq!(
                set_bypass_check(&p).unwrap_err(),
                json!({"ok": false, "error": "use_approve_with_confirm"})
            );
        }
        assert_eq!(bypass_off_reply(), json!({"ok": true, "bypass": false}));
    }

    #[test]
    fn rename_trims_caps_and_locks_the_title() {
        let mut v = vec![session("a"), session("b")];
        let t = apply_rename(&mut v, "b", "  hello \n  world  ").unwrap();
        assert_eq!(t, "hello world");
        assert_eq!(v[1].title, "hello world");
        assert!(v[1].title_locked);
        assert!(!v[0].title_locked);
        let long = "x".repeat(200);
        assert_eq!(apply_rename(&mut v, "a", &long).unwrap().chars().count(), 80);
        assert_eq!(apply_rename(&mut v, "a", "   ").unwrap_err(), "empty_title");
        assert_eq!(apply_rename(&mut v, "zzz", "t").unwrap_err(), "session_not_found");
        assert_eq!(rename_reply("t"), json!({"ok": true, "title": "t"}));
    }

    #[test]
    fn pin_sets_the_flag_and_reports_changes() {
        let mut v = vec![session("a")];
        assert_eq!(apply_pin(&mut v, "a", true), Ok(true));
        assert!(v[0].pinned);
        assert_eq!(apply_pin(&mut v, "a", true), Ok(false));
        assert_eq!(apply_pin(&mut v, "a", false), Ok(true));
        assert!(!v[0].pinned);
        assert_eq!(apply_pin(&mut v, "nope", true), Err("session_not_found"));
        assert_eq!(pin_reply(true), json!({"ok": true, "pinned": true}));
        assert_eq!(archive_reply(false), json!({"ok": true, "archived": false}));
        assert_eq!(plan_reply(true), json!({"ok": true, "plan_mode": true}));
        assert_eq!(err_reply("run_active"), json!({"ok": false, "error": "run_active"}));
    }

    #[test]
    fn models_lists_the_catalog_and_efforts() {
        let r = models_reply(&ModelSpec::catalog());
        assert_eq!(r["ok"], true);
        let models = r["models"].as_array().unwrap();
        assert_eq!(models.len(), ModelSpec::catalog().len());
        for m in models {
            assert!(m["id"].is_string() && m["name"].is_string() && m["provider"].is_string());
        }
        assert_eq!(r["efforts"], json!(["low", "medium", "high", "xhigh", "max"]));
    }

    #[test]
    fn set_stage_model_changes_only_model_and_effort() {
        let mut s = session("a");
        let (sandbox, trigger, role) = (s.nodes[0].sandbox, s.nodes[0].trigger, s.nodes[0].role.clone());
        let ok = apply_stage_model(
            &mut s,
            &ModelSpec::catalog(),
            false,
            &json!({"stage": 0, "model_id": "haiku", "effort": "high"}),
        );
        assert_eq!(ok["ok"], true, "{ok}");
        assert_eq!(s.nodes[0].model.cli_model_id, "haiku");
        assert_eq!(s.nodes[0].effort, EffortLevel::High);
        assert_eq!(s.nodes[0].sandbox, sandbox);
        assert_eq!(s.nodes[0].trigger, trigger);
        assert_eq!(s.nodes[0].role, role);
        assert_eq!(ok["effort"], "high");
        assert_eq!(ok["model"]["id"], "haiku");

        let before = s.nodes[0].model.clone();
        let bad = |s: &mut Session, running: bool, p: Value| apply_stage_model(s, &ModelSpec::catalog(), running, &p);
        let good = json!({"stage": 0, "model_id": "sonnet", "effort": "low"});
        assert_eq!(bad(&mut s, true, good)["error"], "run_active");
        assert_eq!(s.nodes[0].model, before, "refused while a run is active");
        assert_eq!(
            bad(&mut s, false, json!({"stage": 0, "model_id": "gpt-nope-9", "effort": "low"}))["error"],
            "unknown_model"
        );
        assert_eq!(
            bad(&mut s, false, json!({"stage": 0, "model_id": "sonnet", "effort": "extreme"}))["error"],
            "unknown_effort"
        );
        assert_eq!(
            bad(&mut s, false, json!({"stage": 99, "model_id": "sonnet", "effort": "low"}))["error"],
            "stage_not_found"
        );
        assert_eq!(
            bad(&mut s, false, json!({"model_id": "sonnet", "effort": "low"}))["error"],
            "stage_not_found"
        );
        assert_eq!(s.nodes[0].model, before, "errors change nothing");
        let _ = SandboxMode::ReadOnly;
    }

    fn worker(id: &str, out: &str) -> ActiveWorkerSnapshot {
        ActiveWorkerSnapshot {
            task_id: None,
            waits_for: None,
            id: id.into(),
            index: 0,
            role: "Coder".into(),
            model_name: "Claude Sonnet 5.5".into(),
            provider: Provider::Anthropic,
            effort_label: "Med".into(),
            sandbox: "main".into(),
            task: "do it".into(),
            status: WorkerRunStatus::Running,
            preview: "p".into(),
            full_output: out.into(),
            tokens: TokenUsage::default(),
            duration_ms: 1,
            worktree_path: None,
            folder: None,
            changed_files: Vec::new(),
            expanded: false,
            activity: WorkerActivity::default(),
        }
    }

    #[test]
    fn worker_output_reads_rows_and_delegated_bubbles_with_a_cap() {
        let mut s = session("a");
        s.active_workers.push(worker("w1", "row output"));
        s.active_workers.push(worker("w2", &"z".repeat(WORKER_OUTPUT_CAP + 100)));
        s.entries.push(turn("lead-1~dw1-0", "bubble body"));
        s.entries.push(turn("lead-1", "lead body"));
        assert_eq!(
            worker_output_reply(&s, "w1"),
            json!({"ok": true, "text": "row output", "truncated": false})
        );
        let big = worker_output_reply(&s, "w2");
        assert_eq!(big["truncated"], true);
        assert_eq!(big["text"].as_str().unwrap().len(), WORKER_OUTPUT_CAP);
        assert_eq!(worker_output_reply(&s, "lead-1~dw1-0")["text"], "bubble body");
        // A normal lead turn is not a worker.
        assert_eq!(worker_output_reply(&s, "lead-1")["error"], "worker_not_found");
        assert_eq!(worker_output_reply(&s, "")["error"], "worker_not_found");
        assert_eq!(worker_output_reply(&s, "nope")["error"], "worker_not_found");
    }

    #[test]
    fn entries_before_a_reused_turn_id_means_the_latest_reply() {
        let mut s = session("a");
        for i in 0..3 {
            s.entries.push(prompt(&format!("p{i}"), "q"));
            s.entries.push(turn("lead", &format!("a{i}")));
            s.entries.push(turn("lead~dw1-0", "worker"));
        }
        let r = entries_before_reply(&s, &json!({"id": "lead"}));
        assert_eq!(r["entries"].as_array().unwrap().len(), 5);
        let d = serde_json::to_value(crate::ui::app::remote_wire::build_delegated(&s.entries)).unwrap();
        let prompts: Vec<_> = d.as_array().unwrap().iter().map(|d| d["prompt_id"].clone()).collect();
        assert_eq!(prompts, ["p0", "p1", "p2"]);
    }

    #[test]
    fn entries_before_pages_older_visible_entries() {
        let mut s = session("a");
        for i in 0..100 {
            s.entries.push(prompt(&format!("p{i}"), &format!("q{i}")));
            s.entries.push(turn(&format!("t{i}"), &format!("a{i}")));
            if i == 50 {
                // A worker bubble sits in the middle: never part of a page.
                s.entries.push(turn("t50~dw1-0", "worker"));
            }
        }
        let r = entries_before_reply(&s, &json!({"id": "p60", "limit": 40}));
        assert_eq!(r["ok"], true);
        let es = r["entries"].as_array().unwrap();
        assert_eq!(es.len(), 40);
        assert_eq!(es[39]["id"], "t59", "the page ends right before the anchor");
        assert_eq!(r["has_more"], true);
        assert!(es.iter().all(|e| e["id"] != "t50~dw1-0"));
        // Default and clamped limits.
        assert_eq!(entries_before_reply(&s, &json!({"id": "p60"}))["entries"].as_array().unwrap().len(), 40);
        assert_eq!(entries_before_reply(&s, &json!({"id": "p60", "limit": 3}))["entries"].as_array().unwrap().len(), 3);
        assert_eq!(entries_before_reply(&s, &json!({"id": "p60", "limit": 500}))["entries"].as_array().unwrap().len(), 40);
        // Reaching the start.
        let r = entries_before_reply(&s, &json!({"id": "t1", "limit": 40}));
        assert_eq!(r["entries"].as_array().unwrap().len(), 3);
        assert_eq!(r["has_more"], false);
        let r = entries_before_reply(&s, &json!({"id": "p0"}));
        assert_eq!(r["entries"], json!([]));
        assert_eq!(r["has_more"], false);
        for p in [json!({"id": "nope"}), json!({}), json!({"id": ""}), json!({"id": "t50~dw1-0"})] {
            assert_eq!(entries_before_reply(&s, &p)["error"], "entry_not_found");
        }
    }

    #[test]
    fn base64_length_is_computed_without_decoding() {
        use base64_helper::encode;
        for n in [0usize, 1, 2, 3, 4, 5, 100, 1000, 4097] {
            let raw = vec![7u8; n];
            let enc = encode(&raw);
            assert_eq!(b64_decoded_len(&enc), n, "n={n}");
        }
    }

    /// Tiny standard base64 encoder (the crate only ships a decoder).
    mod base64_helper {
        pub fn encode(data: &[u8]) -> String {
            const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::new();
            for c in data.chunks(3) {
                let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
                let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
                out.push(T[(n >> 18) as usize & 63] as char);
                out.push(T[(n >> 12) as usize & 63] as char);
                out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
                out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
            }
            out
        }
    }

    #[test]
    fn attachments_total_is_capped_before_anything_is_written() {
        // ~20 MB decoded each (base64 text of 26_000_000 chars ≈ 19.5 MB).
        let one = "A".repeat(26_000_000);
        let att = |s: &str| json!({"name": "f", "base64_data": s});
        assert!(check_attachments_total(&[att(&one)]).is_ok());
        let err = check_attachments_total(&[att(&one), att(&one)]).unwrap_err();
        assert!(err.contains("25 MB"), "{err}");
        // Entries without data count for nothing.
        assert!(check_attachments_total(&[json!({"name": "x"}), att("QUJD")]).is_ok());
        // Just over the cap in one attachment.
        let over = "A".repeat(MAX_ATTACHMENTS_TOTAL / 3 * 4 + 8);
        assert!(check_attachments_total(&[att(&over)]).is_err());
    }

    fn temp_uploads(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("mu-prune-{tag}-{}", uuid::Uuid::new_v4()));
        let dir = root.join(UPLOADS_DIR_NAME);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(dir: &Path, name: &str, len: usize, age: Duration, now: SystemTime) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, vec![b'x'; len]).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.set_modified(now - age).unwrap();
        p
    }

    #[test]
    fn prune_deletes_old_files_first_by_age() {
        let dir = temp_uploads("age");
        let now = SystemTime::now();
        let day = Duration::from_secs(86_400);
        let old = put(&dir, "old.bin", 10, day * 20, now);
        let edge = put(&dir, "edge.bin", 10, day * 13, now);
        let fresh = put(&dir, "fresh.bin", 10, Duration::from_secs(5), now);
        assert_eq!(prune_uploads_at(&dir, u64::MAX, UPLOADS_MAX_AGE, now), 1);
        assert!(!old.exists());
        assert!(edge.exists() && fresh.exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn prune_deletes_oldest_first_down_to_the_size_cap() {
        let dir = temp_uploads("size");
        let now = SystemTime::now();
        let a = put(&dir, "a.bin", 10, Duration::from_secs(300), now);
        let b = put(&dir, "b.bin", 10, Duration::from_secs(200), now);
        let c = put(&dir, "c.bin", 10, Duration::from_secs(100), now);
        assert_eq!(prune_uploads_at(&dir, 15, UPLOADS_MAX_AGE, now), 2);
        assert!(!a.exists() && !b.exists() && c.exists());
        assert_eq!(prune_uploads_at(&dir, 15, UPLOADS_MAX_AGE, now), 0);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn prune_after_write_fits_the_cap_and_keeps_the_new_file() {
        let dir = temp_uploads("keep");
        let now = SystemTime::now();
        let a = put(&dir, "a.bin", 10, Duration::from_secs(300), now);
        let b = put(&dir, "b.bin", 10, Duration::from_secs(200), now);
        let new = put(&dir, "new.bin", 10, Duration::from_secs(0), now);
        assert_eq!(prune_uploads_keeping(&dir, 15, UPLOADS_MAX_AGE, now, Some(&new)), 2);
        assert!(!a.exists() && !b.exists() && new.exists());
        // Even when the new file alone is over the cap, it survives.
        assert_eq!(prune_uploads_keeping(&dir, 5, UPLOADS_MAX_AGE, now, Some(&new)), 0);
        assert!(new.exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn prune_never_leaves_its_folder() {
        let now = SystemTime::now();
        // A folder that is not called mobile-uploads is never touched.
        let root = std::env::temp_dir().join(format!("mu-prune-other-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let victim = put(&root, "keep.bin", 10, Duration::from_secs(86_400 * 90), now);
        assert_eq!(prune_uploads_at(&root, 0, Duration::ZERO, now), 0);
        assert!(victim.exists());
        // Inside the real folder: sub-folders and their contents are left alone, and so is
        // anything next to the folder.
        let dir = temp_uploads("scope");
        let sub = dir.join("nested");
        std::fs::create_dir_all(&sub).unwrap();
        let inner = put(&sub, "inner.bin", 10, Duration::from_secs(86_400 * 90), now);
        let sibling = put(dir.parent().unwrap(), "sibling.bin", 10, Duration::from_secs(86_400 * 90), now);
        let gone = put(&dir, "gone.bin", 10, Duration::from_secs(86_400 * 90), now);
        assert_eq!(prune_uploads_at(&dir, 0, Duration::ZERO, now), 1);
        assert!(!gone.exists());
        assert!(inner.exists() && sibling.exists() && sub.exists());
        // A path with a `..` hop is not a folder named mobile-uploads.
        let sneaky = dir.join("nested").join("..");
        assert_eq!(prune_uploads_at(&sneaky, 0, Duration::ZERO, now), 0);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn prune_skips_symlinks() {
        let dir = temp_uploads("link");
        let now = SystemTime::now();
        let outside = std::env::temp_dir().join(format!("mu-outside-{}.bin", uuid::Uuid::new_v4()));
        std::fs::write(&outside, b"data").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("link.bin")).unwrap();
        assert_eq!(prune_uploads_at(&dir, 0, Duration::ZERO, now), 0);
        assert!(outside.exists());
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
    #[test]
    fn set_mode_takes_the_three_modes_and_no_chat() {
        for (word, mode) in [("build", SessionMode::Build), ("plan", SessionMode::Plan), ("research", SessionMode::Research)] {
            assert_eq!(mode_param(false, &json!({"mode": word})), Ok(mode));
            assert_eq!(mode_str(mode), word);
            assert_eq!(mode_param(true, &json!({"mode": word})), Err("not_in_chat"));
        }
        for p in [json!({}), json!({"mode": "chat"}), json!({"mode": "Plan"}), json!({"mode": 1})] {
            assert_eq!(mode_param(false, &p), Err("unknown_mode"), "{p}");
        }
    }

    fn call(id: &str, target: &str, lines: Vec<String>) -> crate::model::ToolCallEntry {
        crate::model::ToolCallEntry { id: id.into(), verb: "Write".into(), target: target.into(), added: 2, removed: 1, lines, expanded: false }
    }

    fn with_tools(tools: Vec<crate::model::ToolCallEntry>) -> Session {
        let mut s = session("a");
        let mut t = turn("lead", "done");
        if let FlightEntry::AgentTurn { tools: list, .. } = &mut t {
            *list = tools;
        }
        s.entries.push(t);
        s
    }

    #[test]
    fn tool_details_are_capped_and_never_show_a_protected_file() {
        let globs = vec![".env*".to_string()];
        let s = with_tools(vec![
            call("ok", "src/a.rs", vec!["+x".into()]),
            call("big", &"t ".repeat(TOOL_DETAIL_TARGET_CAP), vec!["l".repeat(TOOL_DETAIL_LINES_CAP + 5), "more".into()]),
            call("path", "cfg/.env", vec!["SECRET".into()]),
            call("shell", "cat .env.local | head", vec!["SECRET".into()]),
            call("many", "src/a.rs", vec!["src/a.rs".into(), ".env".into()]),
        ]);
        let get = |id: &str| tool_details_reply(&s, id, &globs);
        assert_eq!(
            get("ok"),
            json!({"ok": true, "verb": "Write", "target": "src/a.rs", "added": 2, "removed": 1, "lines": ["+x"], "truncated": false})
        );
        let big = get("big");
        assert_eq!(big["target"].as_str().unwrap().len(), TOOL_DETAIL_TARGET_CAP);
        assert_eq!(big["lines"].as_array().unwrap().len(), 1);
        assert_eq!(big["lines"][0].as_str().unwrap().len(), TOOL_DETAIL_LINES_CAP);
        assert_eq!(big["truncated"], true);
        for id in ["path", "shell", "many"] {
            assert_eq!(get(id), err_reply("protected_file"), "{id}");
        }
        assert_eq!(get("nope"), err_reply("tool_not_found"));
        let wire = serde_json::to_value(entry_wire(&s.entries[0])).unwrap();
        assert_eq!(wire["tools"][0], json!({"verb": "Write", "target": "src/a.rs", "id": "ok", "added": 2, "removed": 1, "details": true}));
    }

    #[test]
    fn media_opens_only_pictures_the_transcript_shows() {
        let dir = std::env::temp_dir().join(format!("mu-media-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(3200, 800).save(dir.join("wide shot.png")).unwrap();
        image::RgbaImage::new(4, 4).save(dir.join("clear.png")).unwrap();
        image::RgbImage::new(4, 4).save(dir.join("hidden.png")).unwrap();
        let note = crate::media::note_text(&["clear.png".into(), "clip.mp4".into()], None);
        let mut s = session("a");
        s.working_dir = dir.to_string_lossy().into_owned();
        s.entries.push(turn(
            "t",
            "![a](<wide shot.png>) ![w](https://x.test/a.png) ![n](//server/share/a.png) ![k](.env.png)\n\n```\n![c](hidden.png)\n```",
        ));
        s.entries.push(FlightEntry::SystemNote { text: note.clone(), is_error: false });
        s.entries.push(prompt("p", "look\n[Attached: <C:/shots/b.jpg>, a.txt]"));
        let globs = vec![".env*".to_string()];
        let get = |src: &str| media_job(&s, &["C:/asked/look.png"], src, &globs);
        assert!(get("C:/asked/look.png").is_ok(), "a picture in an open question");
        let why = |src: &str| get(src).unwrap_err()["error"].clone();

        // Listed: an answer (also percent-encoded), a note, an attachment.
        for src in ["wide shot.png", "wide%20shot.png", "clear.png", "C:/shots/b.jpg"] {
            assert!(get(src).is_ok(), "{src}");
        }
        // Not shown: on disk but unlisted, in a code block, a video, another path to a listed file.
        for src in ["hidden.png", "clip.mp4", "./clear.png", "C:/Windows/win.png", "//server/share/a.png", ".env.png", ""] {
            assert_eq!(why(src), "media_not_found", "{src}");
        }
        assert_eq!(why("https://x.test/a.png"), "not_local");

        let wide = get("wide shot.png").unwrap().reply();
        assert_eq!((wide["mime"].as_str(), wide["width"].as_u64(), wide["height"].as_u64()), (Some("image/jpeg"), Some(1600), Some(400)));
        assert!(!wide["base64"].as_str().unwrap().is_empty());
        assert_eq!(get("clear.png").unwrap().reply()["mime"], "image/png");
        assert_eq!(get("C:/shots/b.jpg").unwrap().reply(), err_reply("media_not_found"), "gone");

        let prompt_wire = serde_json::to_value(entry_wire(&s.entries[2])).unwrap();
        assert_eq!(prompt_wire["media"], json!(["C:/shots/b.jpg"]));
        assert_eq!(prompt_wire["text"], "look\n[Attached: b.jpg, a.txt]");
        assert_eq!(serde_json::to_value(entry_wire(&s.entries[1])).unwrap()["media"], json!(["clear.png"]));
        assert!(serde_json::to_value(entry_wire(&s.entries[0])).unwrap().get("media").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phone_plan_off_never_lifts_research() {
        let mut s = session("a");
        s.set_mode(SessionMode::Research);
        apply_plan_toggle(&mut s, false);
        assert_eq!(s.mode(), SessionMode::Research);
        apply_plan_toggle(&mut s, true);
        assert_eq!(s.mode(), SessionMode::Plan);
        apply_plan_toggle(&mut s, false);
        assert_eq!(s.mode(), SessionMode::Build);
    }
}
