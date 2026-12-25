//! Persistent session and config file storage.
//!
//! # Session persistence architecture (`sessions.json`)
//! - **Load path**: Reads UTF-8 text with retry and attempts single-pass typed object
//!   deserialization (`serde_json::from_str::<SessionsFile>`) with zero `serde_json::Value` AST
//!   allocation or cloning. Only malformed/partial-corrupt files fall back to per-session `Value`
//!   salvage (moving items by value without cloning) and `.corrupt-<ts>` backup; unreadable or
//!   non-UTF-8 files block saving so history cannot be clobbered. `normalize_loaded` refreshes
//!   stale status/approvals/model names with O(1) catalog lookup and leaves derived
//!   `parsed_segments` lazy for the UI.
//! - **Save path**: Every session is known by fingerprints of what the files hold: one for its own
//!   fields, one for `research` and one per entry (`chunk_cache`). A save appends only what differs
//!   as one checksummed record to `sessions.journal` (`journal`) and syncs it. Loading fingerprints
//!   what it read, so this also holds for the first save after a start.
//! - **Compaction**: `sessions.json` keeps its format and stays the base. It is rewritten through
//!   `atomic_write_with` (`.tmp` + flush + `sync_all` + retry `rename`) once the journal is large,
//!   on every quit (an older mu, which knows no journal, then finds everything), and whenever it is
//!   not certain what the files hold.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::config::MuConfig;
use crate::model::{FlightEntry, Session, SessionStatus};

mod chunk_cache;
mod journal;
pub use journal::Snapshot;
use journal::OnDisk;

const WRITE_BUF_CAPACITY: usize = 1024 * 1024;

/// True for transient rename / open failures that are worth retrying (AV scanners / indexers briefly holding the target on Windows).
fn is_transient_error(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5) | Some(32))
}

/// Atomically writes to `path` by streaming into a sibling `.tmp` file via `write_fn`, then
/// `sync_all` + retry `rename`. Serialized per target path so concurrent writes to the same file
/// never race on its `.tmp`, while a multi-MB sessions write does not block unrelated saves.
/// Any error from `write_fn`, `sync_all`, or `rename` removes the sibling `.tmp` and leaves
/// `path` untouched.
fn atomic_write_with(
    path: &Path,
    write_fn: impl FnOnce(&mut fs::File) -> Result<()>,
) -> Result<()> {
    atomic_write_with_sync(path, write_fn, fs::File::sync_all)
}

fn atomic_write_with_sync(
    path: &Path,
    write_fn: impl FnOnce(&mut fs::File) -> Result<()>,
    sync_fn: impl FnOnce(&fs::File) -> std::io::Result<()>,
) -> Result<()> {
    static PATH_LOCKS: Mutex<BTreeMap<PathBuf, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());
    let path_lock = {
        let mut map = PATH_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(path.to_path_buf()).or_default().clone()
    };
    let _guard = path_lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("mu")
    ));
    {
        let mut f = fs::File::create(&tmp)?;
        let written = write_fn(&mut f);
        #[cfg(test)]
        bench::slow_disk(f.metadata().map_or(0, |m| m.len()));
        if let Err(e) = written.and_then(|()| sync_fn(&f).map_err(Into::into)) {
            drop(f);
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }
    retry_transient(|| fs::rename(&tmp, path)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.into()
    })
}

fn retry_transient<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    const BACKOFF_MS: [u64; 5] = [20, 50, 100, 200, 400];
    let mut attempt = 0usize;
    loop {
        match op() {
            Err(e) if attempt < BACKOFF_MS.len() && is_transient_error(&e) => {
                std::thread::sleep(Duration::from_millis(BACKOFF_MS[attempt]));
                attempt += 1;
            }
            done => return done,
        }
    }
}

/// Atomically writes `bytes` to `path` via a sibling `.tmp` file + `sync_all` + `rename`.
/// Serialized per target path so concurrent writes to the same file never race on its `.tmp`, while a
/// multi-MB sessions write does not block an unrelated config save.
/// The rename is retried a few times on transient permission / sharing violations.
pub fn atomic_write(path: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    let slice = bytes.as_ref();
    atomic_write_with(path, |f| {
        f.write_all(slice)?;
        Ok(())
    })
}

/// Copies an unreadable / partially-unparseable config file to `<name>.corrupt-<timestamp>` (with a
/// counter suffix if that name exists) so the next save cannot silently destroy it.
/// Returns the backup path, or `None` if there was nothing to copy or the copy failed.
pub fn backup_corrupt(path: &Path) -> Option<PathBuf> {
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    backup_tagged(path, "corrupt", &ts)
}

/// Copies a file that changed behind mu's back to `<name>.tampered-<unix ts>` (counter suffix if
/// that name exists) so restoring mu's in-memory copy cannot destroy the only copy of a hand edit.
/// Returns the backup path, or `None` if there was nothing to copy or the copy failed.
pub fn backup_tampered(path: &Path) -> Option<PathBuf> {
    let ts = chrono::Utc::now().timestamp().to_string();
    backup_tagged(path, "tampered", &ts)
}

fn backup_tagged(path: &Path, tag: &str, stamp: &str) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.to_string();
    let mut backup = path.with_file_name(format!("{name}.{tag}-{stamp}"));
    let mut n = 1u32;
    while backup.exists() {
        backup = path.with_file_name(format!("{name}.{tag}-{stamp}-{n}"));
        n += 1;
        if n > 1000 {
            return None;
        }
    }
    fs::copy(path, &backup).ok()?;
    Some(backup)
}

/// Reads and parses a TOML store. A missing file yields `None` silently; an unreadable or unparseable
/// file is copied to `<name>.corrupt-<ts>` first so callers can fall back to defaults without the next
/// save destroying the only copy of the user's data.
pub fn read_toml_or_backup<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    match fs::read_to_string(path) {
        Ok(raw) => match toml::from_str::<T>(&raw) {
            Ok(v) => Some(v),
            Err(_) => {
                let _ = backup_corrupt(path);
                None
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            let _ = backup_corrupt(path);
            None
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
struct SessionsFile {
    sessions: Vec<Session>,
}

impl<'de> Deserialize<'de> for SessionsFile {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        enum Field {
            Sessions,
            Ignore,
        }

        impl<'de> Deserialize<'de> for Field {
            fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct FieldVisitor;

                impl<'de> serde::de::Visitor<'de> for FieldVisitor {
                    type Value = Field;

                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        f.write_str("a field name")
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
                    where
                        E: serde::de::Error,
                    {
                        Ok(match value {
                            "sessions" => Field::Sessions,
                            _ => Field::Ignore,
                        })
                    }
                }

                deserializer.deserialize_identifier(FieldVisitor)
            }
        }

        struct SessionsFileVisitor;

        impl<'de> serde::de::Visitor<'de> for SessionsFileVisitor {
            type Value = SessionsFile;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object with a \"sessions\" array")
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut sessions: Option<Vec<Session>> = None;
                while let Some(key) = map.next_key::<Field>()? {
                    match key {
                        Field::Sessions => {
                            if sessions.is_some() {
                                return Err(serde::de::Error::duplicate_field("sessions"));
                            }
                            sessions = Some(map.next_value()?);
                        }
                        Field::Ignore => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                let sessions =
                    sessions.ok_or_else(|| serde::de::Error::missing_field("sessions"))?;
                Ok(SessionsFile { sessions })
            }
        }

        // Require a JSON object (`deserialize_map` rather than derived `deserialize_struct`) so
        // non-object arrays like `[[]]` cannot match as a positional struct sequence.
        deserializer.deserialize_map(SessionsFileVisitor)
    }
}

#[derive(Serialize)]
struct SessionsFileRef<'a, S> {
    sessions: &'a [S],
}

/// Result of loading `sessions.json`.
#[derive(Debug, Default)]
pub struct LoadedSessions {
    pub sessions: Vec<Session>,
    /// User-facing message when something was skipped, backed up or unreadable.
    pub notice: Option<String>,
    /// True when the on-disk file could not be read at all: saving must stay disabled to avoid clobbering it.
    pub save_blocked: bool,
}

static SAVE_BLOCKED: AtomicBool = AtomicBool::new(false);
static NEXT_SAVE_GEN: AtomicU64 = AtomicU64::new(0);
static SESSIONS_LAST_GEN: Mutex<u64> = Mutex::new(0);

/// What the files hold, as this process last read or wrote them. Left empty when loading had to
/// salvage anything (a session that failed to load must never be resurrected or silently dropped),
/// so the first save after that is a full one. Only replaced while the generation lock is held and
/// after the write succeeded.
type SessionCache = Mutex<Arc<OnDisk>>;
static ON_DISK: std::sync::LazyLock<SessionCache> = std::sync::LazyLock::new(Default::default);

/// Builds a copy of `s` suitable for persistence: identical serialized form, but every
/// `#[serde(skip)]` field is left empty so the clone does not copy live diffs, worker snapshots,
/// terminal lines or parsed markdown segments. Exhaustive literals (no `..`) are deliberate: adding a
/// field to `Session` or `FlightEntry` fails to compile here until a decision is made.
pub fn snapshot_for_save(s: &Session) -> Session {
    snapshot_with(s, s.entries.iter().map(snapshot_entry).collect())
}

/// [`snapshot_for_save`] with these entries instead of its own.
fn snapshot_with(s: &Session, entries: Vec<FlightEntry>) -> Session {
    let Session {
        id,
        title,
        working_dir,
        branch,
        status,
        nodes,
        entries: _,
        pending_approval,
        diffs: _,
        total_tokens,
        last_turn_context_tokens,
        memory,
        updated_at,
        plan_mode,
        research_mode,
        chat,
        research,
        stopped_by_user,
        pending_compact_handoff,
        terminal_lines: _,
        checklist,
        active_workers: _,
        automation_job_id,
        pinned,
        archived,
        title_locked,
        interrupted,
        unfinished_workers,
        parent_id,
        children_folded,
        side_tasks,
    } = s;
    Session {
        id: id.clone(),
        title: title.clone(),
        working_dir: working_dir.clone(),
        branch: branch.clone(),
        status: *status,
        nodes: nodes.clone(),
        entries,
        pending_approval: pending_approval.clone(),
        diffs: Vec::new(),
        total_tokens: total_tokens.clone(),
        last_turn_context_tokens: *last_turn_context_tokens,
        memory: memory.clone(),
        updated_at: *updated_at,
        plan_mode: *plan_mode,
        research_mode: *research_mode,
        chat: *chat,
        research: research.clone(),
        stopped_by_user: *stopped_by_user,
        pending_compact_handoff: pending_compact_handoff.clone(),
        terminal_lines: Vec::new(),
        checklist: checklist.clone(),
        active_workers: Vec::new(),
        automation_job_id: automation_job_id.clone(),
        pinned: *pinned,
        archived: *archived,
        title_locked: *title_locked,
        interrupted: *interrupted,
        unfinished_workers: unfinished_workers.clone(),
        parent_id: parent_id.clone(),
        children_folded: *children_folded,
        side_tasks: side_tasks.clone(),
    }
}

fn snapshot_entry(e: &FlightEntry) -> FlightEntry {
    match e {
        FlightEntry::Prompt {
            id,
            text,
            timestamp,
            checkpoint,
            badge,
        } => FlightEntry::Prompt {
            id: id.clone(),
            text: text.clone(),
            timestamp: *timestamp,
            checkpoint: checkpoint.clone(),
            badge: badge.clone(),
        },
        FlightEntry::AgentTurn {
            id,
            role,
            kind,
            model,
            effort,
            ultracode,
            worker_badge,
            body,
            duration_label,
            tokens,
            tokens_per_sec,
            tools,
            streaming,
            thinking: _,
            thinking_ms,
            thinking_started_at: _,
            thought_text,
            details_expanded: _,
            parsed_segments: _,
            parsed_body_len: _,
        } => FlightEntry::AgentTurn {
            id: id.clone(),
            role: role.clone(),
            kind: *kind,
            model: model.clone(),
            effort: *effort,
            ultracode: *ultracode,
            worker_badge: worker_badge.clone(),
            body: body.clone(),
            duration_label: duration_label.clone(),
            tokens: tokens.clone(),
            tokens_per_sec: *tokens_per_sec,
            tools: tools.clone(),
            streaming: *streaming,
            thinking: false,
            thinking_ms: *thinking_ms,
            thinking_started_at: None,
            thought_text: thought_text.clone(),
            details_expanded: false,
            parsed_segments: Vec::new(),
            parsed_body_len: 0,
        },
        FlightEntry::SystemNote { text, is_error } => FlightEntry::SystemNote {
            text: text.clone(),
            is_error: *is_error,
        },
    }
}

/// True when a delta save can be built: it is known what the files hold for every session in `order`
/// that is not in `dirty`.
pub fn delta_possible(order: &[String], dirty: &HashSet<String>) -> bool {
    let cache = ON_DISK.lock().unwrap_or_else(|e| e.into_inner());
    delta_possible_in(&cache, order, dirty)
}

fn delta_possible_in(
    cache: &OnDisk,
    order: &[String],
    dirty: &HashSet<String>,
) -> bool {
    let mut seen = HashSet::with_capacity(order.len());
    if !order.iter().all(|id| seen.insert(id.as_str())) {
        return false;
    }
    cache.file.is_some()
        && order
            .iter()
            .all(|id| dirty.contains(id) || cache.sessions.contains_key(id))
}

/// Copies what changed in the `dirty` sessions since the last save, for [`save_sessions_changes`];
/// every other session in `order` stays as it is on disk. Loads the same as a full save of the same
/// final state. `None` when it is not known what the files hold: copy all sessions
/// ([`snapshot_for_save`]) and do a full save.
pub fn snapshot_changes(order: Vec<String>, dirty: &[&Session]) -> Option<Snapshot> {
    snapshot_changes_of(&ON_DISK, order, dirty)
}

fn snapshot_changes_of(cache: &SessionCache, order: Vec<String>, dirty: &[&Session]) -> Option<Snapshot> {
    let base = on_disk(cache);
    let ids = dirty.iter().map(|s| s.id.clone()).collect();
    delta_possible_in(&base, &order, &ids).then(|| Snapshot::take(base, order, dirty))
}

/// `Ok(false)` when stale or blocked. After an `Err` the next save has to be a full one, and
/// [`snapshot_changes`] says so.
pub fn save_sessions_changes(snap: &Snapshot, generation: u64) -> Result<bool> {
    if sessions_save_blocked() {
        return Ok(false);
    }
    save_sessions_changes_to(&sessions_path(), snap, generation, &SESSIONS_LAST_GEN, &ON_DISK)
}

pub fn sessions_path() -> PathBuf {
    MuConfig::config_dir().join("sessions.json")
}

/// Whether saving `sessions.json` is disabled for this run (the file existed but could not be read).
pub fn sessions_save_blocked() -> bool {
    SAVE_BLOCKED.load(Ordering::SeqCst)
}

/// Monotonic save generation. Allocate on the thread that snapshots the sessions so that a slower,
/// older background save can never overwrite a newer one.
pub fn next_save_generation() -> u64 {
    NEXT_SAVE_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

#[allow(dead_code)]
pub fn load_sessions() -> Vec<Session> {
    load_sessions_from(&sessions_path())
}

/// Loads the default sessions file and records whether saving must be blocked for this run.
pub fn load_sessions_report() -> LoadedSessions {
    let (loaded, on_disk) = load_sessions_with_state(&sessions_path());
    *ON_DISK.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(on_disk);
    SAVE_BLOCKED.store(loaded.save_blocked, Ordering::SeqCst);
    loaded
}

/// Saves everything into `sessions.json` itself, without a journal, with a fresh generation
/// (supersedes any in-flight older save). Used on quit. Returns Err when saving is blocked.
pub fn save_sessions(sessions: &[Session]) -> Result<()> {
    if sessions_save_blocked() {
        anyhow::bail!("Saving is disabled this run because sessions.json could not be read");
    }
    save_sessions_all_to(
        &sessions_path(),
        sessions,
        next_save_generation(),
        &SESSIONS_LAST_GEN,
        &ON_DISK,
        true,
    )
    .map(|_| ())
}

/// Saves to the default path using a caller-allocated generation.
/// `Ok(false)` means the save was skipped because it was stale or saving is blocked.
pub fn save_sessions_gen(sessions: &[Session], generation: u64) -> Result<bool> {
    if sessions_save_blocked() {
        return Ok(false);
    }
    save_sessions_full_to(
        &sessions_path(),
        sessions,
        generation,
        &SESSIONS_LAST_GEN,
        Some(&ON_DISK),
    )
}

pub fn load_sessions_from(path: &Path) -> Vec<Session> {
    load_sessions_report_from(path).sessions
}

fn read_with_retry(path: &Path) -> std::io::Result<Option<String>> {
    retry_read(|| fs::read_to_string(path))
}

fn read_bytes_with_retry(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    retry_read(|| fs::read(path))
}

fn retry_read<T>(read: impl Fn() -> std::io::Result<T>) -> std::io::Result<Option<T>> {
    let mut last_err = None;
    for attempt in 0..3 {
        match read() {
            Ok(raw) => return Ok(Some(raw)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                last_err = Some(e);
                if attempt < 2 {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
    Err(last_err.expect("loop ran at least once"))
}

pub fn load_sessions_report_from(path: &Path) -> LoadedSessions {
    load_sessions_with_state(path).0
}

/// Loads `sessions.json` plus its journal, and says what the files hold for the next save.
fn load_sessions_with_state(path: &Path) -> (LoadedSessions, OnDisk) {
    // Before reading: a file replaced in between must not look untouched.
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok();
    let journal_path = journal::journal_path(path);
    let blocked = |sessions, what: &str, e: std::io::Error| LoadedSessions {
        sessions,
        notice: Some(format!(
            "Could not read {what} ({e}). Saving is disabled this run to protect your history."
        )),
        save_blocked: true,
    };
    let raw = match read_with_retry(path) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            set_journal_aside(&journal_path);
            return Default::default();
        }
        Err(e) => return (blocked(Vec::new(), "sessions.json", e), OnDisk::default()),
    };

    // Fast path: deserialize directly into `SessionsFile` without allocating or cloning a
    // `serde_json::Value` tree. Malformed or partially corrupt files fall back to salvage below.
    let (parsed, hash) = std::thread::scope(|scope| {
        let hash = scope.spawn(|| blake3::hash(raw.as_bytes()));
        (serde_json::from_str::<SessionsFile>(&raw), hash.join().expect("hashing does not panic"))
    });
    let clean = parsed.is_ok();
    let mut file = Some(journal::BaseFile::new(raw.len() as u64, hash, modified));
    let mut loaded = match parsed {
        Ok(base) => LoadedSessions { sessions: base.sessions, ..Default::default() },
        Err(_) => {
            let salvaged = salvage_sessions_report_from(path, &raw);
            if salvaged.notice.is_some() && !salvaged.save_blocked {
                keep_corrupt_journal(&journal_path, salvaged)
            } else {
                salvaged
            }
        }
    };
    drop(raw);
    let salvaged = loaded.notice.is_some();

    match read_bytes_with_retry(&journal_path) {
        Ok(None) => {}
        Ok(Some(bytes)) => {
            let base = file.as_mut().expect("set above");
            if !journal::names_base(&bytes, base) {
                if !salvaged {
                    set_journal_aside(&journal_path);
                }
            } else {
                let r = journal::replay(std::mem::take(&mut loaded.sessions), &bytes);
                loaded.sessions = r.sessions;
                base.journal_len = r.good_len;
                if (r.bad || r.skipped > 0) && !salvaged {
                    loaded = keep_corrupt_journal(&journal_path, loaded);
                }
                if r.skipped > 0 {
                    file = None;
                }
            }
        }
        Err(e) => {
            loaded = blocked(loaded.sessions, "sessions.journal", e);
            file = None;
        }
    }

    // Before `normalize_loaded`: this is about what the files say, not what mu makes of it.
    let on_disk = match file {
        Some(file) if clean && !loaded.save_blocked => journal::on_disk(&loaded.sessions, file),
        _ => OnDisk::default(),
    };
    normalize_loaded(&mut loaded.sessions);
    (loaded, on_disk)
}

/// Copies a journal that cannot be (fully) used, and says so. Without the copy saving is blocked,
/// because the next save replaces the journal.
fn keep_corrupt_journal(journal_path: &Path, mut loaded: LoadedSessions) -> LoadedSessions {
    if !fs::metadata(journal_path).is_ok_and(|m| m.len() > 0) {
        return loaded;
    }
    let text = match backup_corrupt(journal_path) {
        Some(backup) => format!(
            "Some of the latest changes could not be read, sessions.journal saved to {}",
            backup.display()
        ),
        None => {
            loaded.save_blocked = true;
            "sessions.journal could not be read and could not be backed up. Saving is disabled this run to protect your history.".into()
        }
    };
    loaded.notice = Some(match loaded.notice {
        Some(first) => format!("{first}. {text}"),
        None => text,
    });
    loaded
}

/// Moves a journal that belongs to another base out of the way. Mostly the base already has it all,
/// but an older mu or a hand edit can also have replaced the base after a crash.
fn set_journal_aside(journal_path: &Path) {
    if fs::read(journal_path).is_ok_and(|b| journal::has_records(&b))
        && backup_tagged(journal_path, "stale", &chrono::Utc::now().timestamp().to_string()).is_some()
    {
        let _ = fs::remove_file(journal_path);
    }
}

fn salvage_sessions_report_from(path: &Path, raw: &str) -> LoadedSessions {
    let mut value = match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(v) => v,
        Err(e) => return corrupt_top_level(path, &e.to_string()),
    };
    let Some(serde_json::Value::Array(items)) =
        value.as_object_mut().and_then(|obj| obj.remove("sessions"))
    else {
        return corrupt_top_level(path, "missing \"sessions\" array");
    };

    let mut sessions = Vec::with_capacity(items.len());
    let mut skipped = 0usize;
    for item in items {
        match serde_json::from_value::<Session>(item) {
            Ok(s) => sessions.push(s),
            Err(_) => skipped += 1,
        }
    }

    let mut notice = None;
    let mut save_blocked = false;
    if skipped > 0 {
        match backup_corrupt(path) {
            Some(backup) => {
                notice = Some(format!(
                    "{skipped} session(s) skipped, original saved to {}",
                    backup.display()
                ));
            }
            None => {
                // Without a backup, the next save would permanently drop the unreadable sessions.
                save_blocked = true;
                notice = Some(format!(
                    "{skipped} session(s) could not be read and a backup could not be written. Saving is disabled this run to protect your history."
                ));
            }
        }
    }

    LoadedSessions {
        sessions,
        notice,
        save_blocked,
    }
}

fn corrupt_top_level(path: &Path, why: &str) -> LoadedSessions {
    // Back up the corrupt sessions file so the next save doesn't silently destroy history.
    match backup_corrupt(path) {
        Some(backup) => LoadedSessions {
            sessions: Vec::new(),
            notice: Some(format!(
                "sessions.json was unreadable ({why}); original saved to {}",
                backup.display()
            )),
            save_blocked: false,
        },
        None => LoadedSessions {
            sessions: Vec::new(),
            notice: Some(format!(
                "sessions.json was unreadable ({why}) and could not be backed up. Saving is disabled this run to protect your history."
            )),
            save_blocked: true,
        },
    }
}

fn normalize_loaded(sessions: &mut [Session]) {
    if sessions.is_empty() {
        return;
    }
    let catalog = crate::model::ModelSpec::catalog();
    let mut exact_catalog: HashMap<&str, &crate::model::ModelSpec> =
        HashMap::with_capacity(catalog.len());
    let mut lower_catalog: HashMap<String, &crate::model::ModelSpec> =
        HashMap::with_capacity(catalog.len());
    for spec in &catalog {
        exact_catalog.entry(spec.cli_model_id.as_str()).or_insert(spec);
        lower_catalog
            .entry(spec.cli_model_id.to_ascii_lowercase())
            .or_insert(spec);
    }

    // Any session that was mid-stream or awaiting approval when the app exited settles cleanly back to Idle,
    // stale interactive approvals are cleared, and known catalog models refresh their display names.
    // Derived `parsed_segments` remain lazy (empty, `parsed_body_len = 0`) and are computed on demand
    // by the UI for the active session, avoiding eager whole-history markdown parsing on load.
    for sess in sessions {
        if matches!(sess.status, SessionStatus::Running | SessionStatus::NeedsApproval) {
            sess.status = SessionStatus::Idle;
            // Research goes back to its plan instead.
            if !sess.research_mode {
                sess.interrupted = crate::model::Interrupted::Ask;
                sess.stopped_by_user = true;
                sess.entries.push(FlightEntry::SystemNote {
                    text: "mu closed while this was running. Press Continue to pick it up where it stopped.".into(),
                    is_error: false,
                });
            }
        }
        sess.pending_approval = None;
        crate::model::settle_checklist(&mut sess.checklist);
        for node in &mut sess.nodes {
            let spec = exact_catalog
                .get(node.model.cli_model_id.as_str())
                .copied()
                .or_else(|| {
                    lower_catalog
                        .get(&node.model.cli_model_id.to_ascii_lowercase())
                        .copied()
                });
            if let Some(spec) = spec {
                if node.model.display_name != spec.display_name {
                    node.model.display_name.clone_from(&spec.display_name);
                }
                if node.model.pi_model_id != spec.pi_model_id {
                    node.model.pi_model_id.clone_from(&spec.pi_model_id);
                }
                node.model.provider = spec.provider;
            }
        }
        for entry in &mut sess.entries {
            if let FlightEntry::AgentTurn {
                streaming,
                model,
                duration_label,
                ..
            } = entry
            {
                *streaming = false;
                if duration_label == "live" {
                    *duration_label = "stopped".into();
                }
                if let Some(spec) = exact_catalog.get(model.cli_model_id.as_str()) {
                    if model.display_name != spec.display_name {
                        model.display_name.clone_from(&spec.display_name);
                    }
                }
            }
        }
    }
}

/// Unconditional write (used by tests and callers that manage their own ordering).
#[allow(dead_code)]
pub fn save_sessions_to(path: &Path, sessions: &[Session]) -> Result<()> {
    journal::write_base(path, &sessions.iter().collect::<Vec<_>>()).map(|_| ())
}

/// Generation-gated save. `last` is held across serialise + write so concurrent saves serialise and
/// a stale generation (<= last written) is dropped with `Ok(false)`.
pub fn save_sessions_to_gen(
    path: &Path,
    sessions: &[Session],
    generation: u64,
    last: &Mutex<u64>,
) -> Result<bool> {
    save_sessions_full_to(path, sessions, generation, last, None)
}

/// Full generation-gated save. With `cache`, only what differs from the files is appended to the
/// journal, and the cache advances only after the write succeeded.
fn save_sessions_full_to(
    path: &Path,
    sessions: &[Session],
    generation: u64,
    last: &Mutex<u64>,
    cache: Option<&SessionCache>,
) -> Result<bool> {
    let nothing_known = SessionCache::default();
    save_sessions_all_to(path, sessions, generation, last, cache.unwrap_or(&nothing_known), false)
}

/// [`save_sessions_full_to`]; `rewrite` leaves everything in `sessions.json` itself.
fn save_sessions_all_to(
    path: &Path,
    sessions: &[Session],
    generation: u64,
    last: &Mutex<u64>,
    cache: &SessionCache,
    rewrite: bool,
) -> Result<bool> {
    let all: Vec<&Session> = sessions.iter().collect();
    commit(generation, last, cache, |prev| {
        let mut seen = HashSet::with_capacity(all.len());
        if !all.iter().all(|s| seen.insert(s.id.as_str())) {
            // Ambiguous ids cannot be told apart in a journal: write them all, and again next time.
            journal::write_base(path, &all)?;
            return Ok(OnDisk::default());
        }
        let order: Vec<String> = all.iter().map(|s| s.id.clone()).collect();
        journal::save(path, prev, &order, journal::changed(&all, prev), Some(&all), rewrite)
    })
}

/// Generation gate shared by all saves. `last` is held across serialization and I/O, `cache` never
/// is, so `delta_possible` on the UI thread is never blocked. Both advance only after `write` is
/// done.
fn commit(
    generation: u64,
    last: &Mutex<u64>,
    cache: &SessionCache,
    write: impl FnOnce(&Arc<OnDisk>) -> Result<OnDisk>,
) -> Result<bool> {
    let mut guard = last.lock().unwrap_or_else(|e| e.into_inner());
    if generation <= *guard {
        return Ok(false);
    }
    let now = write(&on_disk(cache))?;
    *guard = generation;
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(now);
    Ok(true)
}

fn on_disk(cache: &SessionCache) -> Arc<OnDisk> {
    cache.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Delta counterpart of [`save_sessions_full_to`].
fn save_sessions_changes_to(
    path: &Path,
    snap: &Snapshot,
    generation: u64,
    last: &Mutex<u64>,
    cache: &SessionCache,
) -> Result<bool> {
    let saved = commit(generation, last, cache, |prev| {
        anyhow::ensure!(Arc::ptr_eq(prev, &snap.base), "another save came in between");
        journal::save(path, prev, &snap.order, snap.changed(), None, false)
    });
    if saved.is_err() {
        // Nothing else is at hand here, so let the retry write it all without the journal.
        let mut now = cache.lock().unwrap_or_else(|e| e.into_inner());
        if Arc::ptr_eq(&now, &snap.base) {
            *now = Arc::new(now.with_unknown_files());
        }
    }
    saved
}

#[cfg(test)]
mod bench;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentNode;

    pub(super) fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mu-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(super) fn corrupt_files(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains(".corrupt-"))
            })
            .collect()
    }

    pub(super) fn blank(title: &str) -> Session {
        let mut s = Session::new_blank(".".into(), "main".into(), AgentNode::default_chain(), 1);
        s.title = title.into();
        s
    }

    #[test]
    fn session_persistence_round_trips_and_clears_stale_running_state() {
        let dir = std::env::temp_dir().join(format!("mu-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("sessions.json");

        let mut sess = Session::new_blank(".".into(), "main".into(), AgentNode::default_chain(), 1);
        sess.title = "Persist check".into();
        sess.status = SessionStatus::Running;
        sess.pending_approval = Some(crate::model::ApprovalRequest {
            id: "req-1".into(),
            title: "Test".into(),
            command: "echo hi".into(),
            dangerous: false, origin: String::new(),
        });

        save_sessions_to(&path, &[sess]).expect("save should succeed");
        let loaded = load_sessions_from(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "Persist check");
        assert_eq!(loaded[0].status, SessionStatus::Idle);
        assert!(loaded[0].pending_approval.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn needs_approval_resets_to_idle() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let mut s = blank("approval");
        s.status = SessionStatus::NeedsApproval;
        save_sessions_to(&path, &[s]).unwrap();
        let loaded = load_sessions_report_from(&path);
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].status, SessionStatus::Idle);
        assert!(loaded.notice.is_none());
        assert!(!loaded.save_blocked);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_session_is_skipped_and_original_backed_up() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let good = serde_json::to_value(blank("good one")).unwrap();
        let raw = serde_json::json!({ "sessions": [good, { "id": 5, "title": [] }] }).to_string();
        fs::write(&path, &raw).unwrap();

        let loaded = load_sessions_report_from(&path);
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].title, "good one");
        assert!(!loaded.save_blocked);
        let notice = loaded.notice.expect("notice expected");
        assert!(notice.contains("1 session(s) skipped"), "{notice}");

        let backups = corrupt_files(&dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), raw);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_top_level_is_backed_up_and_not_blocked() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        fs::write(&path, "{ this is not json").unwrap();

        let loaded = load_sessions_report_from(&path);
        assert!(loaded.sessions.is_empty());
        assert!(!loaded.save_blocked);
        assert!(loaded.notice.is_some());
        let backups = corrupt_files(&dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), "{ this is not json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_loads_empty_without_notice() {
        let dir = temp_dir();
        let loaded = load_sessions_report_from(&dir.join("sessions.json"));
        assert!(loaded.sessions.is_empty());
        assert!(loaded.notice.is_none());
        assert!(!loaded.save_blocked);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_path_blocks_saving() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        // A directory where the file should be: read fails with something other than NotFound.
        fs::create_dir_all(&path).unwrap();
        let loaded = load_sessions_report_from(&path);
        assert!(loaded.sessions.is_empty());
        assert!(loaded.save_blocked);
        assert!(loaded.notice.unwrap().contains("Saving is disabled"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_generation_is_skipped() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let last = Mutex::new(0u64);

        assert!(save_sessions_to_gen(&path, &[blank("newer")], 5, &last).unwrap());
        assert!(!save_sessions_to_gen(&path, &[blank("older")], 3, &last).unwrap());
        assert!(!save_sessions_to_gen(&path, &[blank("same")], 5, &last).unwrap());
        let loaded = load_sessions_from(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "newer");
        assert!(save_sessions_to_gen(&path, &[blank("latest")], 6, &last).unwrap());
        assert_eq!(load_sessions_from(&path)[0].title, "latest");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_json_without_automation_job_id_still_loads() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let mut v = serde_json::to_value(blank("legacy")).unwrap();
        v.as_object_mut().unwrap().remove("automation_job_id");
        fs::write(&path, serde_json::json!({ "sessions": [v] }).to_string()).unwrap();
        let loaded = load_sessions_report_from(&path);
        assert_eq!(loaded.sessions.len(), 1);
        assert!(loaded.sessions[0].automation_job_id.is_none());
        assert!(loaded.notice.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_corrupt_adds_counter_when_name_exists() {
        let dir = temp_dir();
        let path = dir.join("x.toml");
        fs::write(&path, "a").unwrap();
        let b1 = backup_corrupt(&path).unwrap();
        let b2 = backup_corrupt(&path).unwrap();
        assert_ne!(b1, b2);
        assert!(b1.exists() && b2.exists());
        assert!(backup_corrupt(&dir.join("missing.toml")).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_tampered_keeps_the_changed_copy() {
        let dir = temp_dir();
        let path = dir.join("config.toml");
        fs::write(&path, "edited").unwrap();
        let b1 = backup_tampered(&path).unwrap();
        let b2 = backup_tampered(&path).unwrap();
        assert_ne!(b1, b2);
        let name = b1.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("config.toml.tampered-"), "{name}");
        assert_eq!(fs::read(&b1).unwrap(), b"edited");
        assert!(backup_tampered(&dir.join("missing.toml")).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    // ---- delta persistence / cache / snapshot ----

    fn full(path: &Path, sessions: &[Session], gen_: u64, last: &Mutex<u64>, cache: &SessionCache) -> bool {
        save_sessions_full_to(path, sessions, gen_, last, Some(cache)).unwrap()
    }

    /// Diffs under the generation lock, so that saves of any thread fit together.
    pub(super) fn save_sessions_delta_to(
        path: &Path,
        order: &[String],
        dirty: &[Session],
        generation: u64,
        last: &Mutex<u64>,
        cache: &SessionCache,
    ) -> Result<bool> {
        let dirty: Vec<&Session> = dirty.iter().collect();
        let all: Option<Vec<&Session>> =
            order.iter().map(|id| dirty.iter().copied().find(|s| s.id == *id)).collect();
        commit(generation, last, cache, |prev| {
            journal::save(path, prev, order, journal::changed(&dirty, prev), all.as_deref(), false)
        })
    }

    fn delta(
        path: &Path,
        order: &[&Session],
        dirty: &[&Session],
        gen_: u64,
        last: &Mutex<u64>,
        cache: &SessionCache,
    ) -> Result<bool> {
        let order: Vec<String> = order.iter().map(|s| s.id.clone()).collect();
        let dirty: Vec<Session> = dirty.iter().map(|s| snapshot_for_save(s)).collect();
        save_sessions_delta_to(path, &order, &dirty, gen_, last, cache)
    }

    fn new_state() -> (Mutex<u64>, SessionCache) {
        (Mutex::new(0), Default::default())
    }

    /// `sessions.json` as it would be with the journal folded in.
    pub(super) fn disk_bytes(path: &Path) -> Vec<u8> {
        let raw = fs::read(path).unwrap();
        let mut file: SessionsFile = serde_json::from_slice(&raw).unwrap();
        if let Ok(journal) = fs::read(journal::journal_path(path)) {
            let base = journal::BaseFile::new(raw.len() as u64, blake3::hash(&raw), None);
            assert!(journal::names_base(&journal, &base));
            let r = journal::replay(file.sessions, &journal);
            assert!(!r.bad && r.skipped == 0 && r.good_len == journal.len() as u64);
            file.sessions = r.sessions;
        }
        serde_json::to_vec(&file).unwrap()
    }

    pub(super) fn rich_session(title: &str) -> Session {
        let mut s = blank(title);
        s.entries.push(FlightEntry::Prompt {
            id: "p1".into(),
            text: "hello".into(),
            timestamp: chrono::Local::now(),
            checkpoint: Some("abc".into()),
            badge: None,
        });
        s.entries.push(FlightEntry::AgentTurn {
            id: "t1".into(),
            role: "Lead".into(),
            kind: crate::model::AgentRoleKind::Lead,
            model: crate::model::ModelSpec::opus_5_5(),
            effort: crate::model::EffortLevel::High,
            ultracode: false,
            worker_badge: Some("w1".into()),
            body: "text\n```rs\nfn x() {}\n```\n".into(),
            duration_label: "3s".into(),
            tokens: Default::default(),
            tokens_per_sec: Some(12.5),
            tools: vec![crate::model::ToolCallEntry {
                id: "c1".into(),
                verb: "Edit".into(),
                target: "a.rs".into(),
                added: 1,
                removed: 2,
                lines: vec!["+x".into()],
                expanded: true,
            }],
            streaming: true,
            thinking: true,
            thinking_ms: 40,
            thinking_started_at: Some(std::time::Instant::now()),
            thought_text: "hmm".into(),
            details_expanded: true,
            parsed_segments: crate::model::split_markdown_code_blocks("a\n```x\ny\n```\n"),
            parsed_body_len: 7,
        });
        s.entries.push(FlightEntry::SystemNote {
            text: "note".into(),
            is_error: true,
        });
        s.diffs.push(crate::model::FileDiff {
            path: "a.rs".into(),
            added: 1,
            removed: 0,
            lines: Vec::new(),
        });
        s.terminal_lines.push("ls".into());
        s.pending_approval = Some(crate::model::ApprovalRequest {
            id: "r".into(),
            title: "t".into(),
            command: "c".into(),
            dangerous: true, origin: String::new(),
        });
        s
    }

    #[test]
    fn snapshot_for_save_serializes_identically_and_drops_skipped_state() {
        let s = rich_session("snap");
        let snap = snapshot_for_save(&s);
        assert_eq!(
            serde_json::to_value(&snap).unwrap(),
            serde_json::to_value(&s).unwrap()
        );
        assert!(snap.diffs.is_empty());
        assert!(snap.terminal_lines.is_empty());
        assert!(snap.active_workers.is_empty());
        match &snap.entries[1] {
            FlightEntry::AgentTurn {
                thinking,
                thinking_started_at,
                details_expanded,
                parsed_segments,
                parsed_body_len,
                streaming,
                body,
                ..
            } => {
                assert!(!*thinking && !*details_expanded);
                assert!(thinking_started_at.is_none());
                assert!(parsed_segments.is_empty());
                assert_eq!(*parsed_body_len, 0);
                assert!(*streaming);
                assert!(body.contains("fn x()"));
            }
            _ => panic!("expected agent turn"),
        }
        // Round-trips through the existing loader.
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        save_sessions_to(&path, &[snap]).unwrap();
        let loaded = load_sessions_from(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "snap");
        assert_eq!(loaded[0].entries.len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_carries_pin_archive_title_lock_flags() {
        let mut s = blank("flags");
        s.pinned = true;
        s.archived = true;
        s.title_locked = true;
        let snap = snapshot_for_save(&s);
        assert!(snap.pinned && snap.archived && snap.title_locked);
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        save_sessions_to(&path, &[snap]).unwrap();
        let loaded = load_sessions_from(&path);
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].pinned && loaded[0].archived && loaded[0].title_locked);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_json_without_flags_loads_all_false() {
        let mut v = serde_json::to_value(blank("legacy")).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("pinned");
        obj.remove("archived");
        obj.remove("title_locked");
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        fs::write(&path, serde_json::to_string(&serde_json::json!({ "sessions": [v] })).unwrap()).unwrap();
        let loaded = load_sessions_from(&path);
        assert_eq!(loaded.len(), 1);
        assert!(!loaded[0].pinned && !loaded[0].archived && !loaded[0].title_locked);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_save_bytes_match_legacy_format() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let (last, cache) = new_state();
        let sessions = vec![rich_session("one"), blank("two"), blank("three")];
        assert!(full(&path, &sessions, 1, &last, &cache));

        let legacy = serde_json::to_vec(&SessionsFile {
            sessions: sessions.clone(),
        })
        .unwrap();
        let written = fs::read(&path).unwrap();
        assert_eq!(written, legacy);
        let a: SessionsFile = serde_json::from_slice(&written).unwrap();
        let b: SessionsFile = serde_json::from_slice(&legacy).unwrap();
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            serde_json::to_value(&b).unwrap()
        );
        // Old loader reads the new file; empty list also matches the legacy shape.
        assert_eq!(load_sessions_from(&path).len(), 3);
        assert!(full(&path, &[], 2, &last, &cache));
        assert_eq!(
            disk_bytes(&path),
            serde_json::to_vec(&SessionsFile::default()).unwrap()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delta_save_equals_full_save_of_same_state() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let other = dir.join("full.json");
        let (last, cache) = new_state();
        let a = blank("a");
        let b = blank("b");
        let c = blank("c");
        assert!(full(&path, &[a.clone(), b.clone(), c.clone()], 1, &last, &cache));

        let mut b2 = b.clone();
        b2.title = "b changed".into();
        assert!(delta(&path, &[&a, &b2, &c], &[&b2], 2, &last, &cache).unwrap());

        let (l2, c2) = new_state();
        assert!(full(&other, &[a.clone(), b2.clone(), c.clone()], 1, &l2, &c2));
        assert_eq!(disk_bytes(&path), fs::read(&other).unwrap());
        // Loader sees the change.
        let loaded = load_sessions_from(&path);
        assert_eq!(loaded[1].title, "b changed");
        // A further delta keeps working off the committed cache.
        let mut c2s = c.clone();
        c2s.title = "c changed".into();
        assert!(delta(&path, &[&a, &b2, &c2s], &[&c2s], 3, &last, &cache).unwrap());
        assert_eq!(load_sessions_from(&path)[2].title, "c changed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delta_cache_miss_errors_without_touching_file_or_generation() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let (last, cache) = new_state();
        let a = blank("a");
        let b = blank("b");
        // Nothing cached yet (as after startup): a delta must fail, not guess.
        assert!(!delta_possible_in(
            &cache.lock().unwrap(),
            &[a.id.clone(), b.id.clone()],
            &HashSet::from([a.id.clone()])
        ));
        let err = delta(&path, &[&a, &b], &[&a], 1, &last, &cache);
        assert!(err.is_err());
        assert!(!path.exists());
        assert_eq!(*last.lock().unwrap(), 0);
        assert!(cache.lock().unwrap().sessions.is_empty());
        // Same generation is still usable by a full save afterwards.
        assert!(full(&path, &[a.clone(), b.clone()], 1, &last, &cache));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delta_possible_requires_cache_for_clean_sessions_only() {
        let (last, cache) = new_state();
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let a = blank("a");
        let b = blank("b");
        assert!(full(&path, &[a.clone(), b.clone()], 1, &last, &cache));
        let order = vec![a.id.clone(), b.id.clone(), "new".to_string()];
        let c = cache.lock().unwrap();
        assert!(!delta_possible_in(&c, &order, &HashSet::new()));
        assert!(delta_possible_in(&c, &order, &HashSet::from(["new".to_string()])));
        assert!(delta_possible_in(&c, &order[..2], &HashSet::new()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delta_possible_rejects_duplicate_ids() {
        let (last, cache) = new_state();
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let a = blank("a");
        assert!(full(&path, &[a.clone()], 1, &last, &cache));
        let c = cache.lock().unwrap();
        let order = vec![a.id.clone(), a.id.clone()];
        assert!(!delta_possible_in(&c, &order, &HashSet::new()));
        assert!(delta_possible_in(&c, &order[..1], &HashSet::new()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delta_drops_deleted_sessions_and_honours_order() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let (last, cache) = new_state();
        let a = blank("a");
        let b = blank("b");
        let c = blank("c");
        assert!(full(&path, &[a.clone(), b.clone(), c.clone()], 1, &last, &cache));

        // Delete b.
        assert!(delta(&path, &[&a, &c], &[], 2, &last, &cache).unwrap());
        let titles: Vec<String> = load_sessions_from(&path).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["a", "c"]);
        assert_eq!(cache.lock().unwrap().sessions.len(), 2);
        assert!(!cache.lock().unwrap().sessions.contains_key(&b.id));
        // The deleted session is no longer resurrectable from the cache.
        assert!(delta(&path, &[&a, &b, &c], &[], 3, &last, &cache).is_err());

        // Reorder.
        assert!(delta(&path, &[&c, &a], &[], 3, &last, &cache).unwrap());
        let titles: Vec<String> = load_sessions_from(&path).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["c", "a"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delta_stale_generation_is_skipped() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let (last, cache) = new_state();
        let a = blank("a");
        assert!(full(&path, &[a.clone()], 5, &last, &cache));
        let mut newer = a.clone();
        newer.title = "stale".into();
        assert!(!delta(&path, &[&a], &[&newer], 5, &last, &cache).unwrap());
        assert!(!delta(&path, &[&a], &[&newer], 4, &last, &cache).unwrap());
        assert_eq!(load_sessions_from(&path)[0].title, "a");
        assert!(delta(&path, &[&a], &[&newer], 6, &last, &cache).unwrap());
        assert_eq!(load_sessions_from(&path)[0].title, "stale");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_write_does_not_advance_generation_or_cache() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let (last, cache) = new_state();
        let a = blank("a");
        assert!(full(&path, &[a.clone()], 1, &last, &cache));
        let before: Vec<String> = cache.lock().unwrap().sessions.keys().cloned().collect();

        // Make the target unwritable: a directory sits where the file should be.
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(&path).unwrap();
        let b = blank("b");
        assert!(save_sessions_full_to(&path, &[b.clone()], 2, &last, Some(&cache)).is_err());
        assert_eq!(*last.lock().unwrap(), 1);
        assert_eq!(cache.lock().unwrap().sessions.keys().cloned().collect::<Vec<_>>(), before);
        let mut a2 = a.clone();
        a2.title = "a2".into();
        assert!(delta(&path, &[&a], &[&a2], 2, &last, &cache).is_err());
        assert_eq!(*last.lock().unwrap(), 1);
        assert_eq!(cache.lock().unwrap().sessions.keys().cloned().collect::<Vec<_>>(), before);
        // Same generation can be retried once the target is writable again.
        fs::remove_dir_all(&path).unwrap();
        assert!(delta(&path, &[&a], &[&a2], 2, &last, &cache).unwrap());
        assert_eq!(load_sessions_from(&path)[0].title, "a2");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_ids_are_not_cached() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let (last, cache) = new_state();
        let a = blank("a");
        let mut dup = blank("dup");
        dup.id = a.id.clone();
        assert!(full(&path, &[a.clone(), dup], 1, &last, &cache));
        assert_eq!(load_sessions_from(&path).len(), 2);
        assert!(cache.lock().unwrap().sessions.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_to_different_files_do_not_block_each_other() {
        let dir = temp_dir();
        let (tx, rx) = std::sync::mpsc::channel();
        for i in 0..4 {
            let tx = tx.clone();
            let path = dir.join(format!("f{i}.json"));
            std::thread::spawn(move || {
                for n in 0..25 {
                    atomic_write(&path, format!("{{\"n\":{n}}}")).unwrap();
                }
                tx.send(i).unwrap();
            });
        }
        for _ in 0..4 {
            rx.recv_timeout(Duration::from_secs(30)).expect("writer thread finished");
        }
        for i in 0..4 {
            assert_eq!(fs::read_to_string(dir.join(format!("f{i}.json"))).unwrap(), "{\"n\":24}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    // ---- fast load, salvage, chunked cache & atomicity regressions ----

    #[test]
    fn valid_load_handles_extra_top_level_keys_and_empty_sessions() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        fs::write(&path, r#"{"version":2,"sessions":[],"note":"ok"}"#).unwrap();
        let loaded = load_sessions_report_from(&path);
        assert!(loaded.sessions.is_empty());
        assert!(loaded.notice.is_none());
        assert!(!loaded.save_blocked);
        assert!(corrupt_files(&dir).is_empty());

        let s = rich_session("extra-keys");
        let payload = serde_json::json!({
            "schema": "legacy",
            "sessions": [serde_json::to_value(&s).unwrap()],
            "trailing_meta": true
        })
        .to_string();
        fs::write(&path, payload).unwrap();
        let loaded = load_sessions_report_from(&path);
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].title, "extra-keys");
        assert!(loaded.notice.is_none());
        assert!(!loaded.save_blocked);
        assert!(corrupt_files(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_refreshes_catalog_models_and_leaves_markdown_segments_lazy() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let mut s = rich_session("norm");
        // Uppercase model id on node -> should refresh case-insensitively.
        s.nodes[0].model.cli_model_id = "OPUS".into();
        s.nodes[0].model.display_name = "Stale Node Name".into();
        s.nodes[0].model.pi_model_id = "stale-pi".into();
        s.nodes[0].model.provider = crate::model::Provider::OpenAI;
        // Stale display name on known AgentTurn model, plus a custom unknown model.
        if let FlightEntry::AgentTurn { model, streaming, .. } = &mut s.entries[1] {
            model.cli_model_id = "opus".into();
            model.display_name = "Old Opus Name".into();
            *streaming = true;
        }
        s.entries.push(FlightEntry::AgentTurn {
            id: "custom-turn".into(),
            role: "Worker".into(),
            kind: crate::model::AgentRoleKind::Worker,
            model: crate::model::ModelSpec::custom("my-custom-model".into(), crate::model::Provider::Google),
            effort: crate::model::EffortLevel::Low,
            ultracode: false,
            worker_badge: None,
            body: "hello ```rs\nlet x = 1;\n```".into(),
            duration_label: "1s".into(),
            tokens: Default::default(),
            tokens_per_sec: None,
            tools: Vec::new(),
            streaming: true,
            thinking: false,
            thinking_ms: 0,
            thinking_started_at: None,
            thought_text: String::new(),
            details_expanded: false,
            parsed_segments: Vec::new(),
            parsed_body_len: 0,
        });

        save_sessions_to(&path, &[s]).unwrap();
        let loaded = load_sessions_report_from(&path);
        assert!(loaded.notice.is_none());
        assert_eq!(loaded.sessions.len(), 1);
        let got = &loaded.sessions[0];
        let opus = crate::model::ModelSpec::opus_5_5();
        assert_eq!(got.nodes[0].model.display_name, opus.display_name);
        assert_eq!(got.nodes[0].model.pi_model_id, opus.pi_model_id);
        assert_eq!(got.nodes[0].model.provider, opus.provider);

        match &got.entries[1] {
            FlightEntry::AgentTurn {
                streaming,
                model,
                parsed_segments,
                parsed_body_len,
                ..
            } => {
                assert!(!*streaming);
                assert_eq!(model.display_name, opus.display_name);
                assert!(parsed_segments.is_empty());
                assert_eq!(*parsed_body_len, 0);
            }
            _ => panic!("expected AgentTurn"),
        }
        match &got.entries[3] {
            FlightEntry::AgentTurn {
                streaming,
                model,
                parsed_segments,
                parsed_body_len,
                ..
            } => {
                assert!(!*streaming);
                assert_eq!(model.display_name, "my-custom-model");
                assert!(parsed_segments.is_empty());
                assert_eq!(*parsed_body_len, 0);
            }
            _ => panic!("expected custom AgentTurn"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn salvage_preserves_valid_sessions_around_corrupt_items_and_backs_up() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let mut s1 = blank("first");
        s1.status = SessionStatus::Running;
        let s2 = rich_session("middle");
        let s3 = blank("last");
        let raw = serde_json::json!({
            "sessions": [
                serde_json::to_value(&s1).unwrap(),
                { "id": 123, "broken": true },
                serde_json::to_value(&s2).unwrap(),
                "not-an-object",
                serde_json::to_value(&s3).unwrap()
            ]
        })
        .to_string();
        fs::write(&path, &raw).unwrap();

        let loaded = load_sessions_report_from(&path);
        assert!(!loaded.save_blocked);
        let titles: Vec<&str> = loaded.sessions.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["first", "middle", "last"]);
        assert_eq!(loaded.sessions[0].status, SessionStatus::Idle);
        let notice = loaded.notice.expect("salvage notice");
        assert!(notice.contains("2 session(s) skipped"), "{notice}");

        let backups = corrupt_files(&dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), raw);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_missing_non_object_non_array_or_trailing_backs_up() {
        let positional_with_session = format!(
            "[[{}]]",
            serde_json::to_string(&blank("positional")).unwrap()
        );
        assert!(serde_json::from_str::<SessionsFile>("[[]]").is_err());
        assert!(serde_json::from_str::<SessionsFile>(&positional_with_session).is_err());

        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("missing_key", br#"{}"#.to_vec()),
            ("top_array", br#"[]"#.to_vec()),
            ("positional_empty_array", br#"[[]]"#.to_vec()),
            ("positional_session_array", positional_with_session.into_bytes()),
            ("top_null", br#"null"#.to_vec()),
            ("top_string", br#""sessions""#.to_vec()),
            ("top_number", br#"42"#.to_vec()),
            ("null_sessions", br#"{"sessions":null}"#.to_vec()),
            ("obj_sessions", br#"{"sessions":{}}"#.to_vec()),
            ("trailing_garbage", br#"{"sessions":[]} trailing"#.to_vec()),
        ];
        for (name, bytes) in cases {
            let dir = temp_dir();
            let path = dir.join("sessions.json");
            fs::write(&path, &bytes).unwrap();
            let loaded = load_sessions_report_from(&path);
            assert!(loaded.sessions.is_empty(), "case {name}");
            assert!(!loaded.save_blocked, "case {name}");
            assert!(loaded.notice.is_some(), "case {name}");
            let backups = corrupt_files(&dir);
            assert_eq!(backups.len(), 1, "case {name}");
            assert_eq!(fs::read(&backups[0]).unwrap(), bytes, "case {name}");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn invalid_utf8_blocks_saving_without_backing_up() {
        let cases: &[(&str, &[u8])] = &[
            ("invalid_utf8_inside_json", b"{\"sessions\":[\xff\xfe]}"),
            ("raw_invalid_utf8", b"\xff\xfe\xfd"),
        ];
        for (name, bytes) in cases {
            let dir = temp_dir();
            let path = dir.join("sessions.json");
            fs::write(&path, bytes).unwrap();
            let loaded = load_sessions_report_from(&path);
            assert!(loaded.sessions.is_empty(), "case {name}");
            assert!(loaded.save_blocked, "case {name}");
            let notice = loaded.notice.expect("notice expected");
            assert!(
                notice.contains("Could not read sessions.json")
                    && notice.contains("Saving is disabled"),
                "case {name}: {notice}"
            );
            assert!(corrupt_files(&dir).is_empty(), "case {name}");
            assert_eq!(fs::read(&path).unwrap(), *bytes, "case {name}");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn duplicate_json_key_in_hand_edited_file_recovers_without_false_backup() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let s = blank("orig");
        let s_json = serde_json::to_string(&s).unwrap();
        // Inject a duplicate `"title"` key (rejected by strict serde struct deserializer,
        // accepted with last-key-wins by `serde_json::Value` salvage).
        let hand_edited = s_json.replacen(
            r#""title":"orig""#,
            r#""title":"orig","title":"edited""#,
            1,
        );
        let raw = format!(r#"{{"sessions":[{hand_edited}]}}"#);
        fs::write(&path, &raw).unwrap();

        let loaded = load_sessions_report_from(&path);
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].title, "edited");
        assert!(loaded.notice.is_none());
        assert!(!loaded.save_blocked);
        assert!(corrupt_files(&dir).is_empty());

        // Duplicate top-level `"sessions"` key also falls back cleanly to `Value` salvage.
        let dup_top = format!(r#"{{"sessions":[{{"broken":true}}],"sessions":[{s_json}]}}"#);
        fs::write(&path, &dup_top).unwrap();
        let loaded = load_sessions_report_from(&path);
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].title, "orig");
        assert!(loaded.notice.is_none());
        assert!(!loaded.save_blocked);
        assert!(corrupt_files(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn chunked_serialization_matches_serde_across_chunk_boundaries() {
        let dir = temp_dir();
        let path_full = dir.join("full.json");
        let path_delta = dir.join("delta.json");
        let path_direct = dir.join("direct.json");

        let cs = 128;
        for &count in &[0usize, 1, cs - 1, cs, cs + 1, 2 * cs - 1, 2 * cs, 2 * cs + 1, 3 * cs + 8] {
            let mut s = bench::make_synthetic_session(&format!("bound-{count}"), count);
            s.pending_approval = Some(crate::model::ApprovalRequest {
                id: "ap-1".into(),
                title: "Approve".into(),
                command: "echo \"quoted\"\nline2".into(),
                dangerous: true,
                origin: "Worker 1".into(),
            });
            s.pending_compact_handoff = Some("handoff summary".into());
            s.checklist.push(crate::model::ChecklistItem {
                title: "Verify bytes".into(),
                status: crate::model::ChecklistStatus::Done,
            });
            s.memory.pi_session_id = Some("pi-1".into());
            s.memory.record_preamble("pi:pi-1".into(), 42);
            s.automation_job_id = Some("job-9".into());
            s.parent_id = Some("root-1".into());
            s.children_folded = true;
            s.side_tasks = vec![crate::model::SideTask { id: "t".into(), title: "T".into(), why: "W".into(), prompt: "P".into() }];
            s.pinned = true;
            s.archived = false;
            s.title_locked = true;

            let expected = serde_json::to_vec(&SessionsFile {
                sessions: vec![s.clone()],
            })
            .unwrap();

            // Uncached direct streaming write
            save_sessions_to(&path_direct, std::slice::from_ref(&s)).unwrap();
            assert_eq!(
                fs::read(&path_direct).unwrap(),
                expected,
                "direct mismatch at count={count}"
            );

            // Cold cached full write
            let (last, cache) = new_state();
            assert!(full(&path_full, std::slice::from_ref(&s), 1, &last, &cache));
            assert_eq!(
                fs::read(&path_full).unwrap(),
                expected,
                "cold full mismatch at count={count}"
            );

            // Warm delta write of the same session
            assert!(
                delta(&path_delta, &[&s], &[&s], 2, &last, &cache).unwrap()
            );
            assert_eq!(
                fs::read(&path_delta).unwrap(),
                expected,
                "delta mismatch at count={count}"
            );

            // Round-trip via fast loader
            let loaded = load_sessions_report_from(&path_full);
            assert!(loaded.notice.is_none());
            assert_eq!(loaded.sessions.len(), 1);
            assert_eq!(loaded.sessions[0].entries.len(), count);
            assert_eq!(loaded.sessions[0].automation_job_id.as_deref(), Some("job-9"));
            assert_eq!(loaded.sessions[0].parent_id.as_deref(), Some("root-1"));
            assert!(loaded.sessions[0].children_folded && loaded.sessions[0].side_tasks[0].prompt == "P");
            assert!(loaded.sessions[0].pinned && loaded.sessions[0].title_locked);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_changed_entries_are_written_on_full_and_delta_saves() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let (last, cache) = new_state();
        let mut s = bench::make_synthetic_session("reuse", 400);
        assert!(full(&path, std::slice::from_ref(&s), 1, &last, &cache));
        let base = fs::read(&path).unwrap();
        // Entry indexes in the newest record.
        let written = || journal::tests::records(&path).pop().unwrap();

        // 1. Append one entry.
        s.entries.push(FlightEntry::SystemNote { text: "tail append".into(), is_error: false });
        assert!(delta(&path, &[&s], &[&s], 2, &last, &cache).unwrap());
        assert_eq!(written(), [400]);

        // 2. Edit one in the middle, full save.
        match &mut s.entries[134] {
            FlightEntry::Prompt { text, .. } => text.push_str(" [edited]"),
            FlightEntry::AgentTurn { body, .. } => body.push_str(" [edited]"),
            FlightEntry::SystemNote { text, .. } => text.push_str(" [edited]"),
        }
        assert!(full(&path, std::slice::from_ref(&s), 3, &last, &cache));
        assert_eq!(written(), [134]);

        // 3. Mutate #[serde(skip)] UI fields only: nothing is written at all.
        if let FlightEntry::AgentTurn {
            thinking,
            thinking_started_at,
            details_expanded,
            parsed_segments,
            parsed_body_len,
            ..
        } = &mut s.entries[1]
        {
            *thinking = true;
            *thinking_started_at = Some(std::time::Instant::now());
            *details_expanded = true;
            *parsed_segments = vec![crate::model::MarkdownSegment::Prose("cached".into())];
            *parsed_body_len = 6;
        } else {
            panic!("expected an agent turn");
        }
        let before = fs::read(journal::journal_path(&path)).unwrap();
        assert!(delta(&path, &[&s], &[&s], 4, &last, &cache).unwrap());
        assert!(full(&path, std::slice::from_ref(&s), 5, &last, &cache));
        assert_eq!(fs::read(journal::journal_path(&path)).unwrap(), before);

        // 4. Delete an entry: everything behind it moves up.
        s.entries.remove(138);
        assert!(delta(&path, &[&s], &[&s], 6, &last, &cache).unwrap());
        assert_eq!(written(), (138..400).collect::<Vec<_>>());
        assert_eq!(
            disk_bytes(&path),
            serde_json::to_vec(&SessionsFile { sessions: vec![s.clone()] }).unwrap()
        );
        assert_eq!(fs::read(&path).unwrap(), base, "the base stays as it was");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprint_detects_every_persisted_flight_entry_field_mutation() {
        let base_prompt = FlightEntry::Prompt {
            id: "p1".into(),
            text: "hello".into(),
            timestamp: chrono::Local::now(),
            checkpoint: Some("cp1".into()),
            badge: Some("b1".into()),
        };
        let base_prompt_fp = chunk_cache::fingerprint_entries(std::slice::from_ref(&base_prompt));
        let prompt_mutations: Vec<(&str, Box<dyn FnOnce(&mut FlightEntry)>)> = vec![
            ("prompt.id", Box::new(|e| if let FlightEntry::Prompt { id, .. } = e { *id = "p2".into(); })),
            ("prompt.text", Box::new(|e| if let FlightEntry::Prompt { text, .. } = e { *text = "hello!".into(); })),
            ("prompt.timestamp_sec", Box::new(|e| if let FlightEntry::Prompt { timestamp, .. } = e { *timestamp += chrono::Duration::seconds(1); })),
            ("prompt.timestamp_ns", Box::new(|e| if let FlightEntry::Prompt { timestamp, .. } = e { *timestamp += chrono::Duration::nanoseconds(1); })),
            ("prompt.checkpoint_none", Box::new(|e| if let FlightEntry::Prompt { checkpoint, .. } = e { *checkpoint = None; })),
            ("prompt.checkpoint_val", Box::new(|e| if let FlightEntry::Prompt { checkpoint, .. } = e { *checkpoint = Some("cp2".into()); })),
            ("prompt.badge_none", Box::new(|e| if let FlightEntry::Prompt { badge, .. } = e { *badge = None; })),
            ("prompt.badge_val", Box::new(|e| if let FlightEntry::Prompt { badge, .. } = e { *badge = Some("b2".into()); })),
        ];
        for (label, mutate) in prompt_mutations {
            let mut m = base_prompt.clone();
            mutate(&mut m);
            assert_ne!(
                chunk_cache::fingerprint_entries(std::slice::from_ref(&m)),
                base_prompt_fp,
                "mutation {label} must change fingerprint"
            );
        }

        // String boundary ambiguity check: ("ab", "c") vs ("a", "bc")
        let mut p_ab_c = base_prompt.clone();
        let mut p_a_bc = base_prompt.clone();
        if let FlightEntry::Prompt { id, text, .. } = &mut p_ab_c {
            *id = "ab".into();
            *text = "c".into();
        }
        if let FlightEntry::Prompt { id, text, .. } = &mut p_a_bc {
            *id = "a".into();
            *text = "bc".into();
        }
        assert_ne!(
            chunk_cache::fingerprint_entries(std::slice::from_ref(&p_ab_c)),
            chunk_cache::fingerprint_entries(std::slice::from_ref(&p_a_bc))
        );

        let base_turn = rich_session("fp").entries.into_iter().nth(1).unwrap();
        let base_turn_fp = chunk_cache::fingerprint_entries(std::slice::from_ref(&base_turn));
        let turn_mutations: Vec<(&str, Box<dyn FnOnce(&mut FlightEntry)>)> = vec![
            ("turn.id", Box::new(|e| if let FlightEntry::AgentTurn { id, .. } = e { *id = "t2".into(); })),
            ("turn.role", Box::new(|e| if let FlightEntry::AgentTurn { role, .. } = e { *role = "Worker".into(); })),
            ("turn.kind", Box::new(|e| if let FlightEntry::AgentTurn { kind, .. } = e { *kind = crate::model::AgentRoleKind::Reviewer; })),
            ("turn.model.display_name", Box::new(|e| if let FlightEntry::AgentTurn { model, .. } = e { model.display_name.push('!'); })),
            ("turn.model.cli_model_id", Box::new(|e| if let FlightEntry::AgentTurn { model, .. } = e { model.cli_model_id = "sonnet".into(); })),
            ("turn.model.pi_model_id", Box::new(|e| if let FlightEntry::AgentTurn { model, .. } = e { model.pi_model_id.push('x'); })),
            ("turn.model.provider", Box::new(|e| if let FlightEntry::AgentTurn { model, .. } = e { model.provider = crate::model::Provider::Google; })),
            ("turn.effort", Box::new(|e| if let FlightEntry::AgentTurn { effort, .. } = e { *effort = crate::model::EffortLevel::Max; })),
            ("turn.ultracode", Box::new(|e| if let FlightEntry::AgentTurn { ultracode, .. } = e { *ultracode = !*ultracode; })),
            ("turn.worker_badge", Box::new(|e| if let FlightEntry::AgentTurn { worker_badge, .. } = e { *worker_badge = None; })),
            ("turn.body", Box::new(|e| if let FlightEntry::AgentTurn { body, .. } = e { body.push(' '); })),
            ("turn.duration_label", Box::new(|e| if let FlightEntry::AgentTurn { duration_label, .. } = e { *duration_label = "4s".into(); })),
            ("turn.tokens.in", Box::new(|e| if let FlightEntry::AgentTurn { tokens, .. } = e { tokens.input_tokens += 1; })),
            ("turn.tokens.out", Box::new(|e| if let FlightEntry::AgentTurn { tokens, .. } = e { tokens.output_tokens += 1; })),
            ("turn.tokens.cache", Box::new(|e| if let FlightEntry::AgentTurn { tokens, .. } = e { tokens.cache_read_tokens += 1; })),
            ("turn.tps_none", Box::new(|e| if let FlightEntry::AgentTurn { tokens_per_sec, .. } = e { *tokens_per_sec = None; })),
            ("turn.tps_val", Box::new(|e| if let FlightEntry::AgentTurn { tokens_per_sec, .. } = e { *tokens_per_sec = Some(12.6); })),
            ("turn.tool.id", Box::new(|e| if let FlightEntry::AgentTurn { tools, .. } = e { tools[0].id = "c2".into(); })),
            ("turn.tool.verb", Box::new(|e| if let FlightEntry::AgentTurn { tools, .. } = e { tools[0].verb = "Read".into(); })),
            ("turn.tool.target", Box::new(|e| if let FlightEntry::AgentTurn { tools, .. } = e { tools[0].target = "b.rs".into(); })),
            ("turn.tool.added", Box::new(|e| if let FlightEntry::AgentTurn { tools, .. } = e { tools[0].added += 1; })),
            ("turn.tool.removed", Box::new(|e| if let FlightEntry::AgentTurn { tools, .. } = e { tools[0].removed += 1; })),
            ("turn.tool.lines", Box::new(|e| if let FlightEntry::AgentTurn { tools, .. } = e { tools[0].lines.push("+y".into()); })),
            ("turn.tool.expanded", Box::new(|e| if let FlightEntry::AgentTurn { tools, .. } = e { tools[0].expanded = !tools[0].expanded; })),
            ("turn.streaming", Box::new(|e| if let FlightEntry::AgentTurn { streaming, .. } = e { *streaming = !*streaming; })),
            ("turn.thinking_ms", Box::new(|e| if let FlightEntry::AgentTurn { thinking_ms, .. } = e { *thinking_ms += 1; })),
            ("turn.thought_text", Box::new(|e| if let FlightEntry::AgentTurn { thought_text, .. } = e { thought_text.push('?'); })),
        ];
        for (label, mutate) in turn_mutations {
            let mut m = base_turn.clone();
            mutate(&mut m);
            assert_ne!(
                chunk_cache::fingerprint_entries(std::slice::from_ref(&m)),
                base_turn_fp,
                "mutation {label} must change fingerprint"
            );
        }

        let base_note = FlightEntry::SystemNote { text: "ok".into(), is_error: false };
        let base_note_fp = chunk_cache::fingerprint_entries(std::slice::from_ref(&base_note));
        assert_ne!(
            chunk_cache::fingerprint_entries(&[FlightEntry::SystemNote { text: "ok!".into(), is_error: false }]),
            base_note_fp
        );
        assert_ne!(
            chunk_cache::fingerprint_entries(&[FlightEntry::SystemNote { text: "ok".into(), is_error: true }]),
            base_note_fp
        );

        // Large body crossing the buffered BLAKE3 boundary (8 KiB) detects a 1-byte change.
        let mut large_a = base_turn.clone();
        if let FlightEntry::AgentTurn { body, .. } = &mut large_a {
            *body = "x".repeat(20_000);
        }
        let mut large_b = large_a.clone();
        if let FlightEntry::AgentTurn { body, .. } = &mut large_b {
            body.replace_range(12_345..12_346, "y");
        }
        assert_ne!(
            chunk_cache::fingerprint_entries(std::slice::from_ref(&large_a)),
            chunk_cache::fingerprint_entries(std::slice::from_ref(&large_b)),
            "single-byte change past hash buffer boundary must change fingerprint"
        );
    }

    #[test]
    fn atomic_write_with_error_cleans_up_tmp_and_preserves_existing_file() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let tmp = dir.join("sessions.json.tmp");
        atomic_write(&path, b"original-good-data").unwrap();

        let err = atomic_write_with(&path, |f| {
            f.write_all(b"half-written-corrupt")?;
            anyhow::bail!("simulated serialization or IO failure");
        });
        assert!(err.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original-good-data");
        assert!(!tmp.exists(), "failed write must clean up sibling .tmp");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_sync_error_cleans_up_tmp_and_preserves_existing_file() {
        let dir = temp_dir();
        let path = dir.join("sessions.json");
        let tmp = dir.join("sessions.json.tmp");
        atomic_write(&path, b"original-good-data").unwrap();

        let err = atomic_write_with_sync(
            &path,
            |f| {
                f.write_all(b"written-but-unsynced")?;
                Ok(())
            },
            |_| Err(std::io::Error::other("simulated sync_all failure")),
        );
        assert!(err.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original-good-data");
        assert!(!tmp.exists(), "failed sync_all must clean up sibling .tmp");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_generation_gated_full_and_delta_saves_remain_valid_and_monotonic() {
        let dir = temp_dir();
        let path = Arc::new(dir.join("sessions.json"));
        let last = Arc::new(Mutex::new(0u64));
        let cache = Arc::new(SessionCache::default());

        let base = blank("gen-1");
        let id = base.id.clone();
        assert!(save_sessions_full_to(&path, &[base.clone()], 1, &last, Some(&cache)).unwrap());

        let handles: Vec<_> = (2u64..=25)
            .map(|g| {
                let path = Arc::clone(&path);
                let last = Arc::clone(&last);
                let cache = Arc::clone(&cache);
                let mut s = base.clone();
                s.title = format!("gen-{g}");
                let order = vec![id.clone()];
                std::thread::spawn(move || {
                    if g % 2 == 0 {
                        let _ = save_sessions_delta_to(&path, &order, &[s], g, &last, &cache).unwrap();
                    } else {
                        let _ = save_sessions_full_to(&path, &[s], g, &last, Some(&cache)).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }

        let committed_gen = *last.lock().unwrap();
        assert!(committed_gen >= 2);
        let loaded = load_sessions_report_from(&path);
        assert!(loaded.notice.is_none());
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].title, format!("gen-{committed_gen}"));
        assert!(!dir.join("sessions.json.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
