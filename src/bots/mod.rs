//! Bots: small desktop companions that outlive mu. One light process (`neko-bots.exe --bots`, a copy
//! of mu) draws them, waits for things without using any AI, and carries out jobs the user approved:
//! wait for another app, restart mu, continue a session, sleep the PC when everything is done.

pub mod brain;
pub mod job;
pub mod link;
#[cfg(windows)]
pub mod pet;
pub mod run;
pub mod sprite;
pub mod watch;

use crate::config::MuConfig;
use crate::model::{EffortLevel, ModelSpec, Provider};
use job::Job;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const FLAG: &str = "--bots";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bot {
    pub id: String,
    pub name: String,
    /// A palette name from [`sprite::COATS`].
    pub coat: String,
    /// Any model mu can use, for the times it has to think.
    pub model: ModelSpec,
    pub effort: EffortLevel,
    /// Standing instructions, added to everything the user tells it.
    pub instructions: String,
    /// Shown as a tile at the top of mu's sidebar.
    pub pinned: bool,
}

impl Default for Bot {
    fn default() -> Self {
        Self {
            id: "cat".into(),
            name: "Neko".into(),
            coat: "mu".into(),
            model: ModelSpec { display_name: "Claude Opus 5.6".into(), ..ModelSpec::custom("claude-opus-5-6".into(), Provider::Anthropic) },
            effort: EffortLevel::Medium,
            instructions: String::new(),
            pinned: false,
        }
    }
}

/// `bots.json`: edited in mu's settings, read by the bots process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BotsConfig {
    pub on: bool,
    pub bots: Vec<Bot>,
}

impl Default for BotsConfig {
    fn default() -> Self {
        Self { on: false, bots: vec![Bot::default()] }
    }
}

/// `state.json`: owned by the bots process.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub jobs: Vec<Job>,
    pub chat: Vec<Said>,
    /// Screen position per bot id.
    pub at: std::collections::BTreeMap<String, (i32, i32)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub bot: String,
    pub mine: bool,
    pub text: String,
}

pub fn dir() -> PathBuf {
    MuConfig::config_dir().join("bots")
}

fn read<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    let path = dir().join(name);
    let Ok(text) = std::fs::read_to_string(&path) else { return T::default() };
    serde_json::from_str(&text).unwrap_or_else(|_| {
        // Keep what could not be read instead of overwriting it with defaults.
        let _ = std::fs::rename(&path, path.with_extension("json.bad"));
        T::default()
    })
}

fn write<T: Serialize>(name: &str, value: &T) {
    let path = dir().join(name);
    let _ = std::fs::create_dir_all(dir());
    let tmp = path.with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(value) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub fn load_config() -> BotsConfig {
    read("bots.json")
}
pub fn save_config(c: &BotsConfig) {
    write("bots.json", c)
}
pub fn load_saved() -> Saved {
    read("state.json")
}
/// A job someone prepared as a file (`new-job.json` beside the bots' program). It is only ever a
/// draft: nothing in it runs before the user has read its steps and pressed Start.
pub fn take_prepared_job(bot: &str) -> Option<Job> {
    let path = dir().join("new-job.json");
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::rename(&path, path.with_extension("json.taken"));
    let j: Job = serde_json::from_str(&text).ok()?;
    let j = Job { bot: bot.into(), title: j.title, steps: j.steps, times: j.times, days: j.days, ..Default::default() };
    j.check(&|_| false).is_ok().then_some(j)
}
pub fn save_saved(s: &Saved) {
    write("state.json", s)
}

/// The bots run from their own copy of mu, so mu.exe can be replaced while they are at work.
pub fn exe() -> PathBuf {
    dir().join("neko-bots.exe")
}

/// What the program was called before.
pub fn old_exe() -> PathBuf {
    dir().join("mu-bots.exe")
}

/// Gives the bots' copy its own name and icon, which mu.exe carries as resources number 2.
#[cfg(windows)]
fn dress(exe: &std::path::Path) -> windows::core::Result<()> {
    use windows::Win32::System::LibraryLoader::*;
    use windows::Win32::UI::WindowsAndMessaging::{RT_GROUP_ICON, RT_VERSION};
    use windows::core::{HSTRING, PCWSTR};
    let number = |n: usize| PCWSTR(n as *const u16);
    // SAFETY: the resources belong to this running program, so they stay in memory; the handle is
    // closed by EndUpdateResourceW, which throws the changes away when one failed.
    unsafe {
        let h = BeginUpdateResourceW(&HSTRING::from(exe), false)?;
        let put = |kind: PCWSTR| {
            let found = FindResourceW(None, number(2), kind);
            if found.is_invalid() {
                return Err(windows::core::Error::from_thread());
            }
            let data = LockResource(LoadResource(None, found)?);
            UpdateResourceW(h, kind, number(1), 0x0409, Some(data), SizeofResource(None, found))
        };
        let done = put(RT_GROUP_ICON).and_then(|_| put(RT_VERSION));
        EndUpdateResourceW(h, done.is_err())?;
        done
    }
}

/// Makes the bots process match the setting: current copy, running or not, started with Windows or
/// not. Slow (copies the program after an update), so call it off the UI thread.
#[cfg(windows)]
pub fn apply(on: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let run_key = |value: Option<String>| {
        use winreg::{RegKey, enums::*};
        // A test copy on another config folder must not start with Windows.
        if std::env::var_os("MU_CONFIG_DIR").is_some() {
            return;
        }
        let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
        if let Ok((k, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(run) {
            let _ = k.delete_value("mu bots");
            let old = k.get_value::<String, _>("neko bots").ok();
            match value {
                Some(v) if old.as_deref() != Some(&v) => { let _ = k.set_value("neko bots", &v); }
                None if old.is_some() => { let _ = k.delete_value("neko bots"); }
                _ => {}
            }
        }
    };
    if !on {
        run_key(None);
        link::tell_bots(&serde_json::json!({"op": "quit"}));
        return Ok(());
    }
    let (from, to) = (std::env::current_exe().map_err(|e| e.to_string())?, exe());
    if old_exe().exists() && link::tell_bots(&serde_json::json!({"op": "quit"})) {
        // It would start itself again under its old name.
        for _ in 0..50 {
            if link::find(link::BOTS).is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    // Only the time: the copy's size changes with its name and icon.
    let stamp = |p: &std::path::Path| std::fs::metadata(p).ok().and_then(|m| m.modified().ok());
    if stamp(&from) != stamp(&to) {
        std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
        let old = to.with_extension("old");
        let _ = std::fs::remove_file(&old);
        // A running program can be renamed but not overwritten.
        let _ = std::fs::rename(&to, &old);
        // Finished under another name first: an interrupted copy must never look like the current one.
        let new = to.with_extension("new");
        let copied = std::fs::copy(&from, &new).and_then(|_| {
            // Without them it works the same and only looks like mu.
            let _ = dress(&new);
            let time = std::fs::metadata(&from)?.modified()?;
            std::fs::File::options().write(true).open(&new)?.set_modified(time)?;
            std::fs::rename(&new, &to)
        });
        copied.map_err(|e| format!("could not copy the bots program: {e}"))?;
        if link::tell_bots(&serde_json::json!({"op": "restart"})) {
            run_key(Some(format!("\"{}\" {FLAG}", to.display())));
            return Ok(());
        }
    }
    run_key(Some(format!("\"{}\" {FLAG}", to.display())));
    if !link::tell_bots(&serde_json::json!({"op": "reload"})) {
        // DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB: it must outlive mu. Not every job allows breaking away.
        let start = |flags| std::process::Command::new(&to).arg(FLAG).creation_flags(flags).spawn();
        start(0x0100_0008).or_else(|_| start(0x8)).map_err(|e| format!("could not start the bots: {e}"))?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn apply(_: bool) -> Result<(), String> {
    Err("bots need Windows for now".into())
}
