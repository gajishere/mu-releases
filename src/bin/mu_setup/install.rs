//! Install, update and uninstall work for mu-setup. No UI in here; everything reports through a
//! `progress(fraction, label)` callback so the window and `--silent` share one code path.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use winreg::{RegKey, enums::*};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
/// Travel with every copy of mu, as the licences of its parts ask.
const LICENCES: [(&str, &str); 3] = [
    ("LICENSE", include_str!("../../../LICENSE")),
    ("THIRD_PARTY_NOTICES.md", include_str!("../../../THIRD_PARTY_NOTICES.md")),
    ("THIRD_PARTY_LICENSES.txt", include_str!("../../../THIRD_PARTY_LICENSES.txt")),
];
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn has_payload() -> bool {
    PAYLOAD.len() > 8
}

/// `MU_SETUP_TEST=1`: separate registry key, and shortcuts land next to the install dir instead
/// of the real Start Menu / Desktop. Only for testing the installer itself.
fn test_mode() -> bool {
    std::env::var_os("MU_SETUP_TEST").is_some_and(|v| v == "1")
}

fn reg_key_name() -> &'static str {
    if test_mode() { "mu-setup-test" } else { "mu" }
}

fn uninstall_path() -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}", reg_key_name())
}

pub fn default_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("MU_SETUP_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("Programs").join("mu")
}

/// Whatever a folder picker returns becomes `<picked>\mu` unless it is already named `mu`, so
/// uninstalling can never remove a folder the user owns (Documents, Downloads, ...).
pub fn dir_from_picked(picked: &Path) -> PathBuf {
    if picked.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mu")) {
        picked.to_path_buf()
    } else {
        picked.join("mu")
    }
}

fn shortcut_dirs(dir: &Path) -> (PathBuf, PathBuf) {
    if test_mode() {
        let root = dir.with_file_name(format!(
            "{}-shortcuts",
            dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        ));
        return (root.join("StartMenu"), root.join("Desktop"));
    }
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    let desktop = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Desktop");
    (appdata.join(r"Microsoft\Windows\Start Menu\Programs"), desktop)
}

/// Where mu keeps sessions and settings (mirrors `MuConfig::config_dir`), plus its data dir.
pub fn data_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = directories::ProjectDirs::from("dev", "mu", "mu") {
        for d in [p.config_dir().to_path_buf(), p.data_dir().to_path_buf()] {
            if !v.contains(&d) {
                v.push(d);
            }
        }
    }
    v
}

pub struct Existing {
    pub version: String,
    pub dir: PathBuf,
}

pub fn existing() -> Option<Existing> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(uninstall_path()).ok()?;
    Some(Existing {
        version: key.get_value::<String, _>("DisplayVersion").unwrap_or_default(),
        dir: PathBuf::from(key.get_value::<String, _>("InstallLocation").ok()?),
    })
}

// ---- running mu.exe ----

fn powershell(script: &str, exe: &Path) -> Option<String> {
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("MU_SETUP_EXE", exe)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

const FIND_MU: &str = "Get-Process mu -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:MU_SETUP_EXE }";

/// True when a `mu.exe` living in `dir` is running.
pub fn mu_running(dir: &Path) -> bool {
    powershell(&format!("if ({FIND_MU}) {{ 'yes' }}"), &dir.join("mu.exe")).is_some_and(|s| s == "yes")
}

/// Lets a mu that knows how finish its step and quit; it goes on by itself when it is opened again.
/// Whatever is left after that is ended, and only processes whose path is `<dir>\mu.exe`.
pub fn close_mu(dir: &Path) {
    let finishes = |v: &str| {
        let mut n = v.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        (n.next().unwrap_or(0), n.next().unwrap_or(0)) >= (0, 5)
    };
    if existing().is_some_and(|e| e.dir == dir && finishes(&e.version)) {
        let asked = Command::new(dir.join("mu.exe")).arg("--finish-and-quit").current_dir(dir).creation_flags(DETACHED_PROCESS).spawn();
        let start = std::time::Instant::now();
        while asked.is_ok() && start.elapsed().as_secs() < 90 && mu_running(dir) {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    powershell(&format!("{FIND_MU} | Stop-Process -Force; Start-Sleep -Milliseconds 400"), &dir.join("mu.exe"));
}

pub fn launch_mu(dir: &Path) {
    let _ = Command::new(dir.join("mu.exe")).current_dir(dir).creation_flags(DETACHED_PROCESS).spawn();
}

// ---- install ----

type Progress<'a> = &'a dyn Fn(f32, &str);

fn make_shortcut(lnk: &Path, target: &Path, dir: &Path) -> Result<(), String> {
    if let Some(parent) = lnk.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't create {}: {e}", parent.display()))?;
    }
    let script = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:MU_LNK);\
        $s.TargetPath=$env:MU_TARGET;$s.WorkingDirectory=$env:MU_WD;$s.IconLocation=$env:MU_TARGET+',0';$s.Save()";
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("MU_LNK", lnk)
        .env("MU_TARGET", target)
        .env("MU_WD", dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Couldn't create a shortcut: {e}"))?;
    if out.status.success() && lnk.exists() {
        Ok(())
    } else {
        Err(format!("Couldn't create the shortcut {}.", lnk.display()))
    }
}

pub fn install(dir: &Path, desktop: bool, progress: Progress) -> Result<(), String> {
    if !has_payload() {
        return Err("This build of the installer has no mu inside it.".into());
    }
    let size = u64::from_le_bytes(PAYLOAD[..8].try_into().unwrap()) as usize;

    progress(0.0, "Copying files");
    let mut exe = Vec::with_capacity(size);
    let mut dec = flate2::read::DeflateDecoder::new(&PAYLOAD[8..]);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = dec.read(&mut buf).map_err(|e| format!("The embedded mu is damaged: {e}"))?;
        if n == 0 {
            break;
        }
        exe.extend_from_slice(&buf[..n]);
        progress(0.35 * exe.len() as f32 / size.max(1) as f32, "Copying files");
    }
    if exe.len() != size {
        return Err("The embedded mu is damaged (size mismatch).".into());
    }

    progress(0.35, "Writing files");
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let target = dir.join("mu.exe");
    let tmp = dir.join("mu.exe.new");
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        for (i, chunk) in exe.chunks(1 << 20).enumerate() {
            f.write_all(chunk)?;
            progress(0.35 + 0.4 * ((i + 1) << 20).min(exe.len()) as f32 / exe.len() as f32, "Writing files");
        }
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &target)
    };
    write().map_err(|e| format!("Couldn't write {}: {e}", target.display()))?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let un = dir.join("uninstall.exe");
    if me != un {
        std::fs::copy(&me, &un).map_err(|e| format!("Couldn't write {}: {e}", un.display()))?;
    }
    for (name, text) in LICENCES {
        std::fs::write(dir.join(name), text).map_err(|e| format!("Couldn't write {name}: {e}"))?;
    }
    progress(0.8, "Creating shortcuts");

    let (start, desk) = shortcut_dirs(dir);
    make_shortcut(&start.join("mu.lnk"), &target, dir)?;
    if desktop {
        progress(0.88, "Creating shortcuts");
        make_shortcut(&desk.join("mu.lnk"), &target, dir)?;
    } else {
        let _ = std::fs::remove_file(desk.join("mu.lnk"));
    }

    progress(0.94, "Registering with Windows");
    let kb = (exe.len() as u64 + std::fs::metadata(&un).map(|m| m.len()).unwrap_or(0)) / 1024;
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(uninstall_path())
        .map_err(|e| format!("Couldn't register mu with Windows: {e}"))?;
    let un_s = un.display().to_string();
    let set = |name: &str, v: String| key.set_value(name, &v);
    (|| -> std::io::Result<()> {
        set("DisplayName", "mu".into())?;
        set("DisplayVersion", VERSION.into())?;
        set("Publisher", "gajishere".into())?;
        set("DisplayIcon", target.display().to_string())?;
        set("InstallLocation", dir.display().to_string())?;
        set("UninstallString", format!("\"{un_s}\" --uninstall"))?;
        set("QuietUninstallString", format!("\"{un_s}\" --uninstall --silent"))?;
        key.set_value("EstimatedSize", &(kb as u32))?;
        key.set_value("NoModify", &1u32)?;
        key.set_value("NoRepair", &1u32)
    })()
    .map_err(|e| format!("Couldn't register mu with Windows: {e}"))?;
    progress(1.0, "Done");
    Ok(())
}

// ---- uninstall ----

/// The bots run from their own copy and start with Windows; notifications and links are registered
/// under mu's name. All of it goes with the program.
fn remove_desktop_parts() {
    let bots = data_dirs().first().map(|d| d.join("bots"));
    // "mu-bots" was its name before 0.4.0.
    for bots in ["neko-bots.exe", "mu-bots.exe"].iter().filter_map(|n| bots.as_ref().map(|d| d.join(n))).filter(|p| p.exists()) {
        powershell(
            "Get-Process neko-bots, mu-bots -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:MU_SETUP_EXE } | Stop-Process -Force; Start-Sleep -Milliseconds 400",
            &bots,
        );
        let _ = std::fs::remove_file(&bots);
    }
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run) = user.open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_ALL_ACCESS) {
        let _ = run.delete_value("neko bots");
        let _ = run.delete_value("mu bots");
    }
    let _ = user.delete_subkey_all(r"Software\Classes\AppUserModelId\gajishere.mu");
    let _ = user.delete_subkey_all(r"Software\Classes\AppUserModelId\gajishere.mu.app");
    let _ = user.delete_subkey_all(r"Software\Classes\mu-app");
}

pub fn uninstall(dir: &Path, delete_data: bool, progress: Progress) -> Result<(), String> {
    progress(0.1, "Removing shortcuts");
    let (start, desk) = shortcut_dirs(dir);
    let _ = std::fs::remove_file(start.join("mu.lnk"));
    let _ = std::fs::remove_file(desk.join("mu.lnk"));
    if test_mode() {
        let _ = std::fs::remove_dir(&start);
        let _ = std::fs::remove_dir(&desk);
        if let Some(root) = start.parent() {
            let _ = std::fs::remove_dir(root);
        }
    }

    progress(0.35, "Removing from Windows");
    let _ = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Uninstall", KEY_ALL_ACCESS)
        .and_then(|k| k.delete_subkey_all(reg_key_name()));

    if !test_mode() {
        remove_desktop_parts();
    }

    progress(0.55, "Removing files");
    let mu = dir.join("mu.exe");
    if mu.exists() {
        std::fs::remove_file(&mu).map_err(|e| format!("Couldn't remove {}: {e}", mu.display()))?;
    }
    for (name, _) in LICENCES {
        let _ = std::fs::remove_file(dir.join(name));
    }

    if delete_data {
        progress(0.75, "Deleting sessions and settings");
        for d in data_dirs() {
            if d.exists() {
                std::fs::remove_dir_all(&d).map_err(|e| format!("Couldn't delete {}: {e}", d.display()))?;
            }
            // Drop the now-empty `mu\mu` parents; remove_dir refuses a non-empty one.
            for up in d.ancestors().skip(1).take(2) {
                let _ = std::fs::remove_dir(up);
            }
        }
    }

    progress(1.0, "Done");
    Ok(())
}

/// Removes the install folder once this process (`<dir>\\uninstall.exe`) has exited, however it
/// exits. Recursive only for a folder named `mu`; anything else is removed only if empty.
pub fn schedule_cleanup(dir: &Path) {
    let d = dir.display().to_string().replace('\'', "''");
    let pid = std::process::id();
    let remove = if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mu")) {
        format!("Remove-Item -LiteralPath '{d}' -Recurse -Force")
    } else {
        format!(
            "Remove-Item -LiteralPath '{d}\\uninstall.exe' -Force; \
             if (-not (Get-ChildItem -LiteralPath '{d}' -Force)) {{ Remove-Item -LiteralPath '{d}' -Force }}"
        )
    };
    let script = format!(
        "$ErrorActionPreference='SilentlyContinue'; Wait-Process -Id {pid}; Start-Sleep -Milliseconds 400; {remove}"
    );
    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        // Not DETACHED_PROCESS: PowerShell exits at once without a console.
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}
