//! Finds and removes what earlier runs left in the temp folder: worker folders (`mu-wt-*`) and
//! browser profiles (`mu-browser-prof-*`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::git;

/// Younger folders may belong to something that is still running, here or in another mu.
const LEAVE_ALONE: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pile {
    pub folders: Vec<PathBuf>,
    pub bytes: u64,
}

impl Pile {
    fn add(&mut self, folder: PathBuf) {
        self.bytes += size_of(&folder);
        self.folders.push(folder);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Leftovers {
    /// Nothing in these is worth keeping.
    pub safe: Pile,
    /// Worker folders with changes that are nowhere else.
    pub unsaved: Pile,
}

/// `in_use`: folders sessions still refer to. Blocking.
pub fn find(in_use: &HashSet<PathBuf>) -> Leftovers {
    find_in(&std::env::temp_dir(), in_use, LEAVE_ALONE)
}

fn find_in(temp: &Path, in_use: &HashSet<PathBuf>, min_age: Duration) -> Leftovers {
    let Ok(entries) = std::fs::read_dir(temp) else { return Leftovers::default() };
    let old: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| is_leftover(&e.path()) && e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= min_age))
        .map(|e| e.path())
        .filter(|p| !in_use.iter().any(|u| u.starts_with(p)))
        .collect();
    let parts: Vec<Leftovers> = std::thread::scope(|s| {
        let jobs: Vec<_> = old
            .chunks(old.len().div_ceil(6).max(1))
            .map(|part| {
                s.spawn(move || {
                    let mut l = Leftovers::default();
                    for f in part {
                        if is_worker_folder(f) && !work_is_saved(f) { l.unsaved.add(f.clone()) } else { l.safe.add(f.clone()) }
                    }
                    l
                })
            })
            .collect();
        jobs.into_iter().filter_map(|j| j.join().ok()).collect()
    });
    parts.into_iter().fold(Leftovers::default(), |mut all, l| {
        for (to, from) in [(&mut all.safe, l.safe), (&mut all.unsaved, l.unsaved)] {
            to.folders.extend(from.folders);
            to.bytes += from.bytes;
        }
        all
    })
}

fn named(p: &Path, start: &str) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(start))
}

fn is_worker_folder(p: &Path) -> bool {
    named(p, "mu-wt-")
}

fn is_leftover(p: &Path) -> bool {
    is_worker_folder(p) || named(p, "mu-browser-prof-")
}

/// Whether everything in a worker folder is also in its project. Anything unclear counts as unsaved.
fn work_is_saved(folder: &Path) -> bool {
    if std::fs::read_dir(folder).is_ok_and(|mut d| d.next().is_none()) {
        return true;
    }
    // Without its own `.git`, git would answer for whatever project is around the folder.
    folder.join(".git").exists() && git::nothing_unsaved(folder)
}

fn size_of(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => size_of(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// Removes these folders and returns how many bytes went. Blocking. With `recheck`, a worker
/// folder that has got unsaved work since it was found stays.
pub fn remove(pile: &Pile, recheck: bool) -> u64 {
    let mut freed = 0;
    for f in pile.folders.iter().filter(|f| is_leftover(f)) {
        let worker = is_worker_folder(f);
        if recheck && worker && !work_is_saved(f) {
            continue;
        }
        let bytes = size_of(f);
        let project = worker.then(|| git::main_folder(f)).flatten();
        // Windows refuses the new name while a program has something open in there.
        let gone = f.with_file_name(format!("{}.old", f.file_name().unwrap_or_default().to_string_lossy()));
        if std::fs::rename(f, &gone).is_err() {
            continue;
        }
        if std::fs::remove_dir_all(&gone).is_ok() {
            freed += bytes;
        }
        if let Some(project) = project {
            git::forget_missing_worktrees(&project);
        }
    }
    freed
}

/// "1.2 GB", "340 MB".
pub fn size_label(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb >= 1000. { format!("{:.1} GB", mb / 1000.) } else { format!("{} MB", mb.ceil() as u64) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_saved_work_is_safe_to_remove() {
        let temp = std::env::temp_dir().join(format!("mu-cleanup-{}", uuid::Uuid::new_v4()));
        let repo = temp.join("project");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let ok = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).current_dir(dir).output().unwrap();
            assert!(ok.status.success(), "{args:?} {}", String::from_utf8_lossy(&ok.stderr));
        };
        std::fs::write(repo.join("a.txt"), "a").unwrap();
        for a in [&["init", "-q", "-b", "main"][..], &["add", "-A"], &["commit", "-qm", "a"]] {
            git(&repo, a);
        }
        let at = |n: &str| temp.join(n);
        for n in ["mu-wt-clean", "mu-wt-edited", "mu-wt-new", "mu-wt-committed", "mu-wt-used"] {
            git(&repo, &["worktree", "add", "-q", "--detach", at(n).to_str().unwrap()]);
        }
        std::fs::write(at("mu-wt-edited").join("a.txt"), "b").unwrap();
        std::fs::write(at("mu-wt-new").join("n.txt"), "n").unwrap();
        std::fs::write(at("mu-wt-committed").join("a.txt"), "c").unwrap();
        git(&at("mu-wt-committed"), &["commit", "-qam", "c"]);
        std::fs::create_dir_all(at("mu-wt-broken")).unwrap();
        std::fs::write(at("mu-wt-broken").join("x"), "x").unwrap();
        std::fs::create_dir_all(at("mu-browser-prof-1")).unwrap();
        std::fs::create_dir_all(at("someone-elses")).unwrap();

        let names = |p: &Pile| {
            let mut v: Vec<_> = p.folders.iter().map(|f| f.file_name().unwrap().to_string_lossy().to_string()).collect();
            v.sort();
            v
        };
        assert_eq!(find_in(&temp, &HashSet::new(), LEAVE_ALONE), Leftovers::default());
        let l = find_in(&temp, &HashSet::from([at("mu-wt-used").join("sub")]), Duration::ZERO);
        assert_eq!(names(&l.safe), ["mu-browser-prof-1", "mu-wt-clean"]);
        assert_eq!(names(&l.unsaved), ["mu-wt-broken", "mu-wt-committed", "mu-wt-edited", "mu-wt-new"]);

        // Work that turned up after the look stays, and so does anything that is not mu's.
        std::fs::write(at("mu-wt-clean").join("late.txt"), "x").unwrap();
        let mut pile = l.safe.clone();
        pile.folders.push(at("someone-elses"));
        remove(&pile, true);
        assert!(at("mu-wt-clean").exists() && at("someone-elses").exists() && !at("mu-browser-prof-1").exists());
        remove(&l.unsaved, false);
        assert!(l.unsaved.folders.iter().all(|f| !f.exists()));
        let left = std::process::Command::new("git").args(["worktree", "list"]).current_dir(&repo).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&left.stdout).lines().count(), 3);
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(size_label(1_234_000_000), "1.2 GB");
        assert_eq!(size_label(340_000_000), "340 MB");
    }
}
