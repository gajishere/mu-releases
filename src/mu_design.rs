//! The add-on "Mu Design": a skill for web pages that ships with mu and is off until the user turns
//! it on. Its files live in `<config>/mu-design/`, written by mu; what the user likes is kept next to
//! them in `mu-design-taste.md`, which mu only creates and never overwrites.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use crate::config::MuConfig;

pub const NAME: &str = "mu-design";
/// The add-on's folder in mu's config folder.
const FOLDER: &str = "mu-design";
const TASTE: &str = "mu-design-taste.md";
/// What the scripts call their browser's profile folder, before six random characters.
const PROFILE: &str = "mu-design-";

const FILES: [(&str, &str); 7] = [
    ("SKILL.md", include_str!("../assets/mu-design/SKILL.md")),
    ("scripts/cdp.mjs", include_str!("../assets/mu-design/scripts/cdp.mjs")),
    ("scripts/check.mjs", include_str!("../assets/mu-design/scripts/check.mjs")),
    ("scripts/film.mjs", include_str!("../assets/mu-design/scripts/film.mjs")),
    ("scripts/hunt.mjs", include_str!("../assets/mu-design/scripts/hunt.mjs")),
    ("scripts/measure.mjs", include_str!("../assets/mu-design/scripts/measure.mjs")),
    ("scripts/shots.mjs", include_str!("../assets/mu-design/scripts/shots.mjs")),
];

static ON: AtomicBool = AtomicBool::new(false);

pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Follows the switch in the settings. Turning it on writes the files, or refreshes them after an update.
pub fn set_on(on: bool) -> std::io::Result<()> {
    if on {
        write_files(&MuConfig::config_dir())?;
        sweep_soon();
    }
    ON.store(on, Ordering::Relaxed);
    Ok(())
}

pub fn skills_root() -> PathBuf {
    MuConfig::config_dir().join(FOLDER)
}

pub fn taste_file() -> PathBuf {
    MuConfig::config_dir().join(TASTE)
}

fn write_files(config: &Path) -> std::io::Result<()> {
    let dir = config.join(FOLDER);
    std::fs::create_dir_all(dir.join("scripts"))?;
    for (name, text) in FILES {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
            std::fs::write(&path, text)?;
        }
    }
    // `create_new` never touches one that is there.
    match std::fs::File::create_new(config.join(TASTE)) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

/// Whether `rest`, a path below mu's config folder in lower case, is one an agent needs for the
/// add-on. Only these exact files: what else is in the folder stays protected.
pub fn agent_may_open(rest: &[String]) -> bool {
    rest == [TASTE] || is_own_file(rest)
}

/// One of the shipped files, which agents read and run but don't change.
pub fn is_own_file(rest: &[String]) -> bool {
    rest.split_first().is_some_and(|(dir, file)| dir == FOLDER && FILES.iter().any(|(f, _)| f.to_lowercase() == file.join("/")))
}

/// Every such path, as [`agent_may_open`] takes them, for a scan of a command's text.
pub fn open_paths() -> impl Iterator<Item = String> {
    let own = FILES.iter().map(|(f, _)| format!("{FOLDER}/{}", f.to_lowercase()));
    own.chain([TASTE.to_string()])
}

// ---------------------------------------------------------------------------------------------
// What the lead is told
// ---------------------------------------------------------------------------------------------

/// The line about the add-on in the lead's instructions; empty when it is off. Blocking: looks for a
/// skill of the user's own with the same name, which wins.
pub fn note(workspace: Option<&Path>, workers: bool) -> String {
    if !is_on() || MuConfig::load_mcp_and_skills().1.iter().any(|s| s.name.eq_ignore_ascii_case(NAME)) {
        return String::new();
    }
    // Also puts back what something else may have changed since mu started.
    let _ = write_files(&MuConfig::config_dir());
    let skill = MuConfig::discover_universal_skills(workspace).into_iter().find(|s| s.name.eq_ignore_ascii_case(NAME));
    let Some(dir) = skill.and_then(|s| s.skill_dir) else { return String::new() };
    note_text(Path::new(&dir), Path::new(&dir) == skills_root(), workers)
}

fn note_text(dir: &Path, own: bool, workers: bool) -> String {
    let taste = if own { format!(" The user's taste file is \"{}\".", taste_file().display()) } else { String::new() };
    let alone = if workers {
        ""
    } else {
        " This setup has no workers: before its first step run `offer_workers` (Mu's control CLI) once, which asks the user whether to add some; if they don't want any, do the steps yourself, one after the other."
    };
    format!(
        "[MU DESIGN] To design, build, restyle, polish or critique a web page, app screen or form, first read \"{}\" and work the way it says, also when the user doesn't name it.{taste} Its looks to choose from go into one `ask_question` card: give each option a `\"picture\":\"C:/full/path.png\"`. Without an image tool these are screenshots of the HTML drafts. Stop every preview server you started before you delegate or finish, and tell workers to do the same: Mu waits for it as for running work.{alone}\n\n",
        dir.join("SKILL.md").display()
    )
}

// ---------------------------------------------------------------------------------------------
// What the scripts need
// ---------------------------------------------------------------------------------------------

/// The browser for the scripts, unless the user has chosen one. `None` when the add-on is off.
pub fn chrome_path() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    if !is_on() || std::env::var_os("CHROME_PATH").is_some_and(|p| !p.is_empty()) {
        return None;
    }
    FOUND.get_or_init(crate::report_pdf::browser).as_deref()
}

/// What is missing on this PC, in words for the settings; empty when the scripts can run. Blocking.
pub fn missing() -> Vec<String> {
    let mut out = Vec::new();
    let mut cmd = std::process::Command::new("node");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let node = cmd.arg("--version").output().ok().filter(|o| o.status.success());
    let node = node.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    out.extend(node_problem(node.as_deref()));
    let chosen = std::env::var_os("CHROME_PATH").filter(|p| !p.is_empty()).map(PathBuf::from);
    match chosen {
        Some(p) if !p.is_file() => out.push(format!("CHROME_PATH points to {}, which does not exist.", p.display())),
        None if crate::report_pdf::browser().is_none() => out.push("Chrome, Edge or Chromium is missing. Install one of them.".into()),
        _ => {}
    }
    out
}

fn node_problem(version: Option<&str>) -> Option<String> {
    let Some(v) = version else { return Some("Node is missing. Install version 22 or newer from nodejs.org.".into()) };
    let major = v.trim_start_matches('v').split('.').next().and_then(|m| m.parse::<u32>().ok());
    (major? < 22).then(|| format!("Node {} is too old. Install version 22 or newer from nodejs.org.", v.trim_start_matches('v')))
}

// ---------------------------------------------------------------------------------------------
// Browser profiles left behind
// ---------------------------------------------------------------------------------------------

/// A script removes its browser's profile when it ends, but not when it is stopped by force. Called
/// after anything was stopped and when mu starts.
pub fn sweep_soon() {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::Relaxed) {
        return;
    }
    let started = std::thread::Builder::new().name("mu-design-sweep".into()).spawn(|| {
        // Windows frees a stopped browser's files a moment late.
        std::thread::sleep(Duration::from_secs(2));
        WAITING.store(false, Ordering::Relaxed);
        sweep(&std::env::temp_dir(), Duration::from_secs(1));
        std::thread::sleep(YOUNG);
        sweep(&std::env::temp_dir(), Duration::from_secs(1));
    });
    if started.is_err() {
        WAITING.store(false, Ordering::Relaxed);
    }
}

/// A profile this young without a browser may belong to one that is just starting.
const YOUNG: Duration = Duration::from_secs(20);

fn is_profile(name: &str) -> bool {
    name.strip_prefix(PROFILE).is_some_and(|r| r.len() == 6 && r.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Removes the profiles that are older than `settled` and that no browser is using.
fn sweep(temp: &Path, settled: Duration) {
    for e in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        if !is_profile(&e.file_name().to_string_lossy()) || !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = e.path();
        let age = e.metadata().and_then(|m| m.created().or_else(|_| m.modified())).ok().and_then(|t| t.elapsed().ok());
        let old_enough = if dir.join("DevToolsActivePort").exists() { settled } else { YOUNG };
        if in_use(&dir) || age.is_none_or(|a| a < old_enough) {
            continue;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A running Chrome holds `lockfile` in its profile and shares it with nobody.
#[cfg(windows)]
fn in_use(profile: &Path) -> bool {
    match std::fs::OpenOptions::new().write(true).open(profile.join("lockfile")) {
        Ok(_) => false,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Elsewhere it leaves a link that names its computer and process: `host-1234`.
#[cfg(not(windows))]
fn in_use(profile: &Path) -> bool {
    let Ok(to) = std::fs::read_link(profile.join("SingletonLock")) else { return false };
    let pid = to.to_string_lossy().rsplit('-').next().map(str::to_string).unwrap_or_default();
    std::process::Command::new("kill").args(["-0", &pid]).status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mu-addon-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_update_refreshes_the_files_and_keeps_the_taste() {
        let dir = temp();
        write_files(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(TASTE)).unwrap(), "");
        std::fs::write(dir.join(TASTE), "likes calm pages").unwrap();
        std::fs::write(dir.join("mu-design/scripts/shots.mjs"), "an older version").unwrap();
        write_files(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(TASTE)).unwrap(), "likes calm pages");
        for (name, text) in FILES {
            assert_eq!(std::fs::read_to_string(dir.join(FOLDER).join(name)).unwrap(), text, "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_bundled_file_is_written() {
        let scripts = std::fs::read_dir("assets/mu-design/scripts").unwrap().count();
        assert_eq!(scripts + 1, FILES.len());
    }

    #[test]
    fn the_line_names_the_skill_the_taste_and_the_missing_workers() {
        let own = note_text(Path::new("C:/cfg/mu-design"), true, true);
        assert!(own.contains("SKILL.md") && own.contains(TASTE) && !own.contains("offer_workers"));
        let users = note_text(Path::new("C:/me/.claude/skills/mu-design"), false, false);
        assert!(!users.contains(TASTE) && users.contains("offer_workers"));
    }

    #[test]
    fn an_old_or_missing_node_is_named() {
        assert!(node_problem(None).unwrap().contains("missing"));
        assert!(node_problem(Some("v20.11.1")).unwrap().contains("20.11.1"));
        assert_eq!(node_problem(Some("v22.0.0")), None);
    }

    #[test]
    fn only_dead_profiles_of_the_scripts_go() {
        let dir = temp();
        for name in ["mu-design-aB3x9Z", "mu-design-Young1", "mu-design-hunts", "mu-design-measure-aB3x9Z", "mu-design-taste1x"] {
            std::fs::create_dir(dir.join(name)).unwrap();
        }
        std::fs::write(dir.join("mu-design-aB3x9Z/DevToolsActivePort"), "1").unwrap();
        // One that a browser is using.
        let busy = dir.join("mu-design-Busy01");
        std::fs::create_dir(&busy).unwrap();
        std::fs::write(busy.join("DevToolsActivePort"), "1").unwrap();
        #[cfg(windows)]
        let _held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().write(true).create(true), 0).open(busy.join("lockfile")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("host-{}", std::process::id()), busy.join("SingletonLock")).unwrap();
        sweep(&dir, Duration::ZERO);
        let left: std::collections::BTreeSet<String> =
            std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!left.contains("mu-design-aB3x9Z"));
        assert_eq!(left.len(), 5, "{left:?}");
        #[cfg(windows)]
        drop(_held);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
