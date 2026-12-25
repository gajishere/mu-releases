//! Run-boundary tamper detection for mu's own startup-read state files.
//!
//! Honest scope: agents with file or shell access can edit mu's config and state files. mu reads
//! most of them only at launch, so an edit would only bite on the next start. This module records
//! a digest of each guarded file before a run and re-checks it at the end, so the UI can re-save
//! the affected store from memory and tell the user. It catches accidental or naive tampering
//! *during a run*; the one file that is consumed live (`mcp-servers.json`) is additionally
//! re-asserted before every Claude spawn by `config::verify_mcp_servers_file`.
//! With the user's "bypass permissions" setting on for the whole guarded period none of this applies: agents get full access
//! to mu's own files, so [`StateGuard::check_for_restore`] reports nothing and the new bytes
//! become the baseline.
//! It does NOT stop a same-user process that waits for mu to exit and edits the files afterwards,
//! nor one that modifies a file and restores it between two checks.
//!
//! The digest is a change *notice*, not a security primitive: `std`'s `DefaultHasher` is fine.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::path::{Path, PathBuf};

/// A file to watch, with a human label for notices.
#[derive(Debug, Clone)]
pub struct GuardedFile {
    pub label: &'static str,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TamperKind {
    Modified,
    Deleted,
    Created,
    /// Readable when the guard armed but unreadable (locked, permissions, replaced by a
    /// directory) now: the file may have changed and cannot be compared. Restored on a best-effort
    /// basis, and reported as "could not be verified".
    Unverifiable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tamper {
    pub label: &'static str,
    pub path: PathBuf,
    pub kind: TamperKind,
}

/// What a guarded file looked like at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Snap {
    Missing,
    Hash(u64),
    /// Exists but could not be read (locked, permissions). When it was already unreadable at arm
    /// time there is no baseline to compare with, so it is ignored.
    Unreadable,
}

#[derive(Debug, Clone)]
pub struct StateGuard {
    entries: Vec<(GuardedFile, Snap)>,
    /// Bypass has been on since the current baseline was taken (see `observe_bypass`).
    bypass_throughout: bool,
}

/// Stable hash of `bytes` (a change notice, not cryptography).
pub fn digest(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

fn snap(path: &Path) -> Snap {
    match std::fs::read(path) {
        Ok(bytes) => Snap::Hash(digest(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Snap::Missing,
        Err(_) => Snap::Unreadable,
    }
}

impl StateGuard {
    /// Records a digest (or "missing") of each file now.
    pub fn arm(files: Vec<GuardedFile>) -> Self {
        Self {
            entries: files
                .into_iter()
                .map(|f| {
                    let s = snap(&f.path);
                    (f, s)
                })
                .collect(),
            bypass_throughout: false,
        }
    }

    /// Re-digests every guarded file and reports those that differ from the armed state.
    /// Does not change the guard's state.
    pub fn check(&self) -> Vec<Tamper> {
        self.entries
            .iter()
            .filter_map(|(f, before)| {
                let kind = match (*before, snap(&f.path)) {
                    // No baseline: nothing to compare against.
                    (Snap::Unreadable, _) => return None,
                    (_, Snap::Unreadable) => TamperKind::Unverifiable,
                    (Snap::Missing, Snap::Missing) => return None,
                    (Snap::Missing, Snap::Hash(_)) => TamperKind::Created,
                    (Snap::Hash(_), Snap::Missing) => TamperKind::Deleted,
                    (Snap::Hash(a), Snap::Hash(b)) if a == b => return None,
                    (Snap::Hash(_), Snap::Hash(_)) => TamperKind::Modified,
                };
                Some(Tamper { label: f.label, path: f.path.clone(), kind })
            })
            .collect()
    }

    /// Sets whether bypass is on right now as the start of a baseline (call right after `arm` and
    /// after each `rearm`). A guard that is not told starts as "bypass was not on".
    pub fn set_bypass_baseline(&mut self, live: bool) {
        self.bypass_throughout = live;
    }

    /// Notes the live bypass setting; seeing it off even once clears "on throughout" until the
    /// next baseline, so switching bypass on late cannot launder an earlier tamper.
    pub fn observe_bypass(&mut self, live: bool) {
        self.bypass_throughout &= live;
    }

    /// True only when bypass is on now AND was on for the whole guarded period.
    pub fn accepts_bypass(&self, live: bool) -> bool {
        live && self.bypass_throughout
    }

    /// What the caller should restore at a run boundary. When bypass was on throughout (see
    /// [`StateGuard::accepts_bypass`]) agents may change mu's own files, so nothing is restored
    /// (the caller then `rearm`s, which accepts the new bytes as the baseline). Otherwise this is
    /// exactly [`StateGuard::check`].
    pub fn check_for_restore(&self, live_bypass: bool) -> Vec<Tamper> {
        if self.accepts_bypass(live_bypass) {
            Vec::new()
        } else {
            self.check()
        }
    }

    /// mu itself just saved `path`: refresh its digest so the save is not reported as tampering.
    pub fn note_own_write(&mut self, path: &Path) {
        for (f, s) in &mut self.entries {
            if f.path == path {
                *s = snap(path);
            }
        }
    }

    /// Re-baselines every file (call after restoring from memory, or at the start of a new run).
    pub fn rearm(&mut self) {
        for (f, s) in &mut self.entries {
            *s = snap(&f.path);
        }
    }
}

/// The startup-read files mu owns under `config_dir`. `sessions.json` is deliberately absent
/// (mu rewrites it constantly).
pub fn guarded_files(config_dir: &Path) -> Vec<GuardedFile> {
    [
        ("config.toml", "config.toml"),
        ("MCP server list", "mcp-servers.json"),
        ("MCP servers and skills", "mcp_and_skills.toml"),
        ("templates", "templates.toml"),
        ("automations", "automations.toml"),
        ("paired remote devices", "remote_devices.json"),
    ]
    .into_iter()
    .map(|(label, name)| GuardedFile { label, path: config_dir.join(name) })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("mu-guard-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn gf(path: &Path) -> GuardedFile {
        GuardedFile { label: "t", path: path.to_path_buf() }
    }

    #[test]
    fn digest_is_stable_and_content_sensitive() {
        assert_eq!(digest(b"abc"), digest(b"abc"));
        assert_ne!(digest(b"abc"), digest(b"abd"));
        assert_ne!(digest(b""), digest(b"\0"));
    }

    #[test]
    fn guarded_file_names_are_the_real_ones() {
        let names: Vec<String> = guarded_files(Path::new("/c"))
            .iter()
            .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "config.toml",
                "mcp-servers.json",
                "mcp_and_skills.toml",
                "templates.toml",
                "automations.toml",
                "remote_devices.json"
            ]
        );
        assert!(!names.iter().any(|n| n == "sessions.json"));
    }

    #[test]
    fn detects_modified_deleted_created_and_ignores_untouched() {
        let dir = temp_dir();
        let (m, d, c, u) = (dir.join("m"), dir.join("d"), dir.join("c"), dir.join("u"));
        fs::write(&m, "1").unwrap();
        fs::write(&d, "1").unwrap();
        fs::write(&u, "1").unwrap();
        let guard = StateGuard::arm(vec![gf(&m), gf(&d), gf(&c), gf(&u)]);
        assert!(guard.check().is_empty());

        fs::write(&m, "2").unwrap();
        fs::remove_file(&d).unwrap();
        fs::write(&c, "new").unwrap();
        let kinds: Vec<(PathBuf, TamperKind)> =
            guard.check().into_iter().map(|t| (t.path, t.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                (m.clone(), TamperKind::Modified),
                (d.clone(), TamperKind::Deleted),
                (c.clone(), TamperKind::Created),
            ]
        );
        // check() is pure: asking again gives the same answer
        assert_eq!(guard.check().len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn readable_at_arm_but_unreadable_now_is_unverifiable() {
        let dir = temp_dir();
        let (was_file, was_missing, was_unreadable) = (dir.join("a"), dir.join("b"), dir.join("c"));
        fs::write(&was_file, "1").unwrap();
        // `c` is a directory from the start: unreadable at arm time, so there is no baseline.
        fs::create_dir_all(&was_unreadable).unwrap();
        let guard = StateGuard::arm(vec![gf(&was_file), gf(&was_missing), gf(&was_unreadable)]);
        assert!(guard.check().is_empty());

        // A directory replaces the file / appears where nothing was: cannot be read now.
        fs::remove_file(&was_file).unwrap();
        fs::create_dir_all(&was_file).unwrap();
        fs::create_dir_all(&was_missing).unwrap();
        let t = guard.check();
        let kinds: Vec<(PathBuf, TamperKind)> = t.into_iter().map(|t| (t.path, t.kind)).collect();
        assert_eq!(
            kinds,
            vec![
                (was_file.clone(), TamperKind::Unverifiable),
                (was_missing.clone(), TamperKind::Unverifiable),
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bypass_accepts_changes_and_off_reports_them_as_before() {
        let dir = temp_dir();
        let (m, d, c) = (dir.join("m"), dir.join("d"), dir.join("c"));
        fs::write(&m, "1").unwrap();
        fs::write(&d, "1").unwrap();
        let mut guard = StateGuard::arm(vec![gf(&m), gf(&d), gf(&c)]);
        guard.set_bypass_baseline(true);
        fs::write(&m, "agent").unwrap();
        fs::remove_file(&d).unwrap();
        fs::write(&c, "new").unwrap();

        // bypass off: unchanged behaviour
        let kinds: Vec<TamperKind> = guard.check_for_restore(false).iter().map(|t| t.kind).collect();
        assert_eq!(kinds, vec![TamperKind::Modified, TamperKind::Deleted, TamperKind::Created]);
        assert_eq!(guard.check_for_restore(false), guard.check());

        // bypass on: nothing to restore, and rearm makes the new bytes the baseline
        assert!(guard.check_for_restore(true).is_empty());
        guard.rearm();
        assert!(guard.check_for_restore(false).is_empty());
        assert_eq!(fs::read(&m).unwrap(), b"agent");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bypass_is_accepted_only_when_on_throughout() {
        let dir = temp_dir();
        let f = dir.join("f");
        fs::write(&f, "1").unwrap();

        // armed with bypass off, switched on before the check: still reported
        let mut g = StateGuard::arm(vec![gf(&f)]);
        g.set_bypass_baseline(false);
        fs::write(&f, "agent").unwrap();
        g.observe_bypass(true);
        assert!(!g.accepts_bypass(true));
        assert_eq!(g.check_for_restore(true).len(), 1);

        // armed on + on at check: accepted
        let mut g = StateGuard::arm(vec![gf(&f)]);
        g.set_bypass_baseline(true);
        fs::write(&f, "agent2").unwrap();
        g.observe_bypass(true);
        assert!(g.accepts_bypass(true));
        assert!(g.check_for_restore(true).is_empty());

        // armed on, seen off at some point, on again at check: reported
        let mut g = StateGuard::arm(vec![gf(&f)]);
        g.set_bypass_baseline(true);
        g.observe_bypass(false);
        fs::write(&f, "agent3").unwrap();
        g.observe_bypass(true);
        assert_eq!(g.check_for_restore(true).len(), 1);

        // armed on + off at check: reported
        let mut g = StateGuard::arm(vec![gf(&f)]);
        g.set_bypass_baseline(true);
        fs::write(&f, "agent4").unwrap();
        assert_eq!(g.check_for_restore(false).len(), 1);

        // a new baseline can start fresh with bypass on
        g.rearm();
        g.set_bypass_baseline(true);
        assert!(g.accepts_bypass(true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn note_own_write_and_rearm_refresh_digests() {
        let dir = temp_dir();
        let (a, b, gone) = (dir.join("a"), dir.join("b"), dir.join("gone"));
        fs::write(&a, "1").unwrap();
        fs::write(&b, "1").unwrap();
        let mut guard = StateGuard::arm(vec![gf(&a), gf(&b), gf(&gone)]);

        fs::write(&a, "mu saved this").unwrap();
        fs::write(&b, "agent edit").unwrap();
        guard.note_own_write(&a);
        let t = guard.check();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].path, b);

        // a file mu creates itself, and one it deletes itself
        fs::write(&gone, "x").unwrap();
        guard.note_own_write(&gone);
        fs::remove_file(&a).unwrap();
        guard.note_own_write(&a);
        assert_eq!(guard.check().len(), 1);

        guard.rearm();
        assert!(guard.check().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
