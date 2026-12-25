//! Who is still working on this PC. Reads the logs agent apps already write, the running Windows
//! tasks and processor use; never asks an AI.

use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A silent log this old belongs to something that was closed or is stuck, not to work going on.
const STALE: Duration = Duration::from_secs(45 * 60);
/// Antigravity writes its last answer in pieces with pauses, so its end needs a longer silence.
const ANTIGRAVITY_QUIET: Duration = Duration::from_secs(4 * 60);

fn home() -> PathBuf {
    dirs_home().unwrap_or_default()
}
fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

fn age(path: &Path) -> Option<Duration> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(SystemTime::now().duration_since(m).unwrap_or_default())
}

/// Newest complete lines of a possibly huge log, last one first.
fn tail(path: &Path, bytes: u64) -> Vec<String> {
    let Ok(mut f) = std::fs::File::open(path) else { return vec![] };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(bytes);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.take(bytes).read_to_end(&mut buf).is_err() {
        return vec![];
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text.lines().skip(usize::from(from > 0)).filter(|l| !l.is_empty()).map(str::to_string).collect();
    lines.reverse();
    lines
}

fn entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir).map(|d| d.flatten().collect()).unwrap_or_default()
}

/// Logs written recently enough to still matter. Listing gives the times without opening files.
fn fresh(dir: &Path, limit: Duration) -> Vec<(PathBuf, Duration)> {
    entries(dir)
        .into_iter()
        .filter_map(|e| {
            let age = SystemTime::now().duration_since(e.metadata().ok()?.modified().ok()?).unwrap_or_default();
            let p = e.path();
            (age < limit && p.extension().is_some_and(|x| x == "jsonl")).then_some((p, age))
        })
        .collect()
}

/// Whether the newest message of a Claude Code log leaves Claude at work. `None`: no message seen.
fn claude_line(line: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v["isSidechain"] == true || v["isMeta"] == true {
        return None;
    }
    match v["type"].as_str()? {
        "assistant" => Some(!matches!(v["message"]["stop_reason"].as_str(), Some("end_turn" | "stop_sequence" | "refusal"))),
        "user" => {
            let text = match &v["message"]["content"] {
                Value::String(s) => s.clone(),
                Value::Array(a) => a.iter().filter_map(|c| c["text"].as_str()).collect(),
                _ => String::new(),
            };
            Some(!text.starts_with("[Request interrupted"))
        }
        _ => None,
    }
}

fn claude_code() -> Vec<String> {
    let mut out = vec![];
    for project in entries(&home().join(".claude").join("projects")) {
        for (log, _) in fresh(&project.path(), STALE) {
            let mut lines = tail(&log, 256 * 1024);
            if !lines.iter().any(|l| claude_line(l).is_some()) {
                lines = tail(&log, 8 * 1024 * 1024);
            }
            let own = lines.iter().find_map(|l| claude_line(l)).unwrap_or(false);
            // A helper agent can still be at work after the main one has gone quiet.
            let helpers = log.with_extension("").join("subagents");
            if own || !fresh(&helpers, Duration::from_secs(180)).is_empty() {
                let folder = lines.iter().find_map(|l| {
                    let v: Value = serde_json::from_str(l).ok()?;
                    Some(Path::new(v["cwd"].as_str()?).file_name()?.to_string_lossy().into_owned())
                });
                out.push(folder.map_or("Claude Code".into(), |f| format!("Claude Code in {f}")));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn codex_line(line: &str) -> Option<bool> {
    // Cheap test first: most lines are long tool output.
    if !line.contains("task_") && !line.contains("turn_") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    match v["payload"]["type"].as_str()? {
        "task_started" | "turn_started" => Some(true),
        "task_complete" | "turn_complete" | "turn_aborted" => Some(false),
        _ => None,
    }
}

fn codex() -> Vec<String> {
    let root = home().join(".codex").join("sessions");
    let today = chrono::Local::now().date_naive();
    let busy = (0..2)
        .map(|d| root.join((today - chrono::Days::new(d)).format("%Y/%m/%d").to_string()))
        .flat_map(|d| fresh(&d, STALE))
        .any(|(log, _)| tail(&log, 4 * 1024 * 1024).iter().find_map(|l| codex_line(l)).unwrap_or(true));
    if busy { vec!["Codex".into()] } else { vec![] }
}

fn antigravity_busy(last: Option<&str>, idle: Duration) -> bool {
    let v: Value = last.and_then(|l| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
    let answered = v["type"] == "PLANNER_RESPONSE" && v["tool_calls"].as_array().is_none_or(|a| a.is_empty());
    !(answered && idle >= ANTIGRAVITY_QUIET)
}

fn antigravity() -> Vec<String> {
    let brain = home().join(".gemini").join("antigravity").join("brain");
    let busy = entries(&brain).into_iter().any(|e| {
        let log = e.path().join(".system_generated").join("logs").join("transcript.jsonl");
        match age(&log) {
            Some(idle) if idle < STALE => antigravity_busy(tail(&log, 1024 * 1024).first().map(String::as_str), idle),
            _ => false,
        }
    });
    if busy { vec!["Antigravity".into()] } else { vec![] }
}

pub fn app(app: &str) -> Vec<String> {
    match app {
        "antigravity" => antigravity(),
        "codex" => codex(),
        "claude_code" => claude_code(),
        _ => vec![],
    }
}

/// Unfinished browser downloads that are still growing.
fn downloads() -> Vec<String> {
    let busy = entries(&home().join("Downloads")).iter().any(|e| {
        let p = e.path();
        p.extension().is_some_and(|x| ["crdownload", "part", "partial"].iter().any(|k| x.eq_ignore_ascii_case(k)))
            && age(&p).is_some_and(|a| a < Duration::from_secs(120))
    });
    if busy { vec!["a download".into()] } else { vec![] }
}

pub fn file_quiet_for(path: &str) -> Option<Duration> {
    let p = Path::new(path);
    if !p.is_dir() {
        return age(p);
    }
    entries(p).iter().filter_map(|e| age(&e.path())).chain(age(p)).min()
}

/// Processor time per process, to see what is really working between two looks.
#[derive(Default, Clone)]
pub struct Cpu(HashMap<u32, (String, u64)>);

/// Programs that only use the processor when there is work.
const WORK: &[&str] = &[
    "cargo", "rustc", "link", "cl", "ninja", "cmake", "msbuild", "gradle", "java", "node", "bun", "deno", "python",
    "pythonw", "ffmpeg", "blender", "git", "dotnet", "go", "clang", "flutter", "dart", "7z", "robocopy", "handbrakecli",
];
/// Windows' own housekeeping and what draws the desktop.
const NOT_WORK: &[&str] = &[
    "", "system", "registry", "memory compression", "idle", "dwm", "explorer", "msmpeng", "searchindexer", "tiworker",
    "trustedinstaller", "svchost", "csrss", "wmiprvse", "audiodg", "mousocoreworker", "compattelrunner", "ntoskrnl",
    "neko-bots", "mpdefendercoreservice", "nvdisplay.container", "taskmgr", "sgrmbroker", "vmmem",
];

/// Names of the programs that worked between two samples `secs` apart.
fn cpu_busy(before: &Cpu, now: &Cpu, secs: f64) -> Vec<String> {
    let mut used: HashMap<&str, f64> = HashMap::new();
    for (pid, (name, t)) in &now.0 {
        // A process that started in between spent all of its time in between.
        let was = before.0.get(pid).filter(|(n, _)| n == name).map_or(0, |(_, t)| *t);
        *used.entry(name).or_default() += t.saturating_sub(was) as f64 / 1e7 / secs.max(1.0);
    }
    let mut out: Vec<String> = used
        .into_iter()
        .filter(|(name, cores)| {
            let n = name.to_ascii_lowercase();
            !NOT_WORK.contains(&n.as_str()) && *cores > if WORK.contains(&n.as_str()) { 0.2 } else { 1.0 }
        })
        .map(|(name, _)| name.to_string())
        .collect();
    out.sort();
    out
}

#[cfg(windows)]
mod sys {
    use super::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::TaskScheduler::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;

    fn processes() -> Vec<(u32, String)> {
        let mut out = vec![];
        // SAFETY: the snapshot is closed below and the entry has its size set as required.
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snap, &mut e).is_ok();
            while more {
                let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..end]);
                out.push((e.th32ProcessID, name.strip_suffix(".exe").or(name.strip_suffix(".EXE")).unwrap_or(&name).to_string()));
                more = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    /// (created, processor time used), both in 100 ns.
    fn times(pid: u32) -> Option<(u64, u64)> {
        let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        // SAFETY: the handle is only queried and closed here.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let (mut made, mut end, mut kernel, mut user) = Default::default();
            let ok = GetProcessTimes(h, &mut made, &mut end, &mut kernel, &mut user).is_ok();
            let _ = CloseHandle(h);
            ok.then(|| (n(made), n(kernel) + n(user)))
        }
    }

    pub fn cpu() -> Cpu {
        Cpu(processes().into_iter().filter(|(pid, _)| *pid != 0).filter_map(|(pid, name)| Some((pid, (name, times(pid)?.1)))).collect())
    }

    pub fn program_running(name: &str) -> bool {
        let want = name.trim().to_ascii_lowercase();
        let want = want.strip_suffix(".exe").unwrap_or(&want);
        processes().iter().any(|(_, n)| n.eq_ignore_ascii_case(want))
    }

    fn scheduler() -> windows::core::Result<ITaskService> {
        // SAFETY: COM is initialised for this thread first; failing because it already is, is fine.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let none = VARIANT::default();
            s.Connect(&none, &none, &none, &none)?;
            Ok(s)
        }
    }

    /// The user's own Windows tasks that run right now. One that has run for half a day is a
    /// background helper, not work.
    pub fn running_tasks() -> Vec<String> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100) + 116_444_736_000_000_000;
        // SAFETY: plain COM calls on an interface created on this thread.
        let list = || unsafe {
            let all = scheduler()?.GetRunningTasks(0)?;
            let mut out = vec![];
            for i in 1..=all.Count()? {
                let t = all.get_Item(&VARIANT::from(i))?;
                let path = t.Path()?.to_string();
                let long = t.EnginePID().ok().and_then(times).is_some_and(|(made, _)| now.saturating_sub(made) > 12 * 3600 * 10_000_000);
                if !path.starts_with("\\Microsoft\\") && !long {
                    out.push(path.trim_start_matches('\\').to_string());
                }
            }
            windows::core::Result::Ok(out)
        };
        list().unwrap_or_default()
    }

    /// The user's own tasks with their times and program, for the model to choose from.
    pub fn task_names() -> Vec<String> {
        // SAFETY: as above.
        let list = || unsafe {
            let all = scheduler()?.GetFolder(&BSTR::from("\\"))?.GetTasks(0)?;
            let mut out = vec![];
            for i in 1..=all.Count()? {
                let t = all.get_Item(&VARIANT::from(i))?;
                out.push(super::task_line(&t.Name()?.to_string(), &t.Xml()?.to_string()));
            }
            windows::core::Result::Ok(out)
        };
        list().unwrap_or_default()
    }

    pub fn task_running(name: &str) -> Result<bool, String> {
        // SAFETY: as above.
        let state = || unsafe { scheduler()?.GetFolder(&BSTR::from("\\"))?.GetTask(&BSTR::from(name))?.State() };
        state().map(|s| s == TASK_STATE_RUNNING || s == TASK_STATE_QUEUED).map_err(|_| format!("There is no Windows task called {name}."))
    }

    pub fn start_task(name: &str) -> Result<(), String> {
        // SAFETY: as above.
        let run = || unsafe { scheduler()?.GetFolder(&BSTR::from("\\"))?.GetTask(&BSTR::from(name))?.Run(&VARIANT::default()).map(|_| ()) };
        run().map_err(|e| format!("Windows couldn't start the task {name}: {}", e.message()))
    }
}
/// "name (starts 18:15, 21:00; runs C:\\x\\run.ps1)". Other arguments stay out: they can hold secrets.
fn task_line(name: &str, xml: &str) -> String {
    let all = |tag: &str| -> Vec<String> {
        xml.split(&format!("<{tag}>")).skip(1).filter_map(|s| s.split("</").next()).map(|s| s.replace("&quot;", "\"").replace("&amp;", "&")).collect()
    };
    let times: Vec<String> = all("StartBoundary").iter().filter_map(|t| t.get(11..16).map(str::to_string)).collect();
    let script = all("Arguments").iter().flat_map(|a| a.split('"').flat_map(|p| if p.contains(":\\") && !p.contains(" -") { vec![p] } else { p.split(' ').collect() }).map(str::to_string).collect::<Vec<_>>()).find(|p| {
        let p = p.to_ascii_lowercase();
        [".ps1", ".cmd", ".bat", ".py", ".js", ".mjs", ".vbs"].iter().any(|e| p.ends_with(e))
    });
    let mut more = vec![];
    if !times.is_empty() {
        more.push(format!("starts {}", times.join(", ")));
    }
    if let Some(p) = script.or_else(|| all("Command").into_iter().next()) {
        more.push(format!("runs {p}"));
    }
    if more.is_empty() { name.to_string() } else { format!("{name} ({})", more.join("; ")) }
}

#[cfg(windows)]
pub use sys::*;

#[cfg(not(windows))]
mod sys {
    pub fn cpu() -> super::Cpu { super::Cpu::default() }
    pub fn program_running(_: &str) -> bool { false }
    pub fn running_tasks() -> Vec<String> { vec![] }
    pub fn task_names() -> Vec<String> { vec![] }
    pub fn task_running(_: &str) -> Result<bool, String> { Err("needs Windows".into()) }
    pub fn start_task(_: &str) -> Result<(), String> { Err("needs Windows".into()) }
}
#[cfg(not(windows))]
pub use sys::*;

/// Everything at work now, in words for the user. `mu` are the titles of mu's working sessions.
pub fn working(mu: &[String], before: Option<(&Cpu, &Cpu, f64)>) -> Vec<String> {
    let mut out: Vec<String> = mu.iter().map(|t| format!("mu: {t}")).collect();
    out.extend(antigravity());
    out.extend(codex());
    out.extend(claude_code());
    out.extend(running_tasks().into_iter().map(|t| format!("the Windows task {t}")));
    out.extend(downloads());
    if let Some((a, b, secs)) = before {
        out.extend(cpu_busy(a, b, secs));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_is_done_only_after_a_final_answer() {
        assert_eq!(claude_line(r#"{"type":"assistant","message":{"stop_reason":"end_turn","content":[]}}"#), Some(false));
        assert_eq!(claude_line(r#"{"type":"assistant","message":{"stop_reason":"tool_use","content":[]}}"#), Some(true));
        assert_eq!(claude_line(r#"{"type":"user","message":{"content":[{"type":"tool_result"}]}}"#), Some(true));
        assert_eq!(claude_line(r#"{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#), Some(false));
        assert_eq!(claude_line(r#"{"type":"cost-state"}"#), None);
        assert_eq!(claude_line(r#"{"type":"assistant","isSidechain":true,"message":{"stop_reason":"end_turn"}}"#), None);
    }

    #[test]
    fn a_task_shows_its_times_and_script_but_no_other_arguments() {
        let xml = r#"<StartBoundary>2026-12-01T18:15:00</StartBoundary><StartBoundary>2026-12-01T21:00:00+07:00</StartBoundary><Command>powershell.exe</Command><Arguments>-NoProfile -File "C:\my bot\run.ps1" -Token abc123</Arguments>"#;
        assert_eq!(task_line("nightly", xml), r"nightly (starts 18:15, 21:00; runs C:\my bot\run.ps1)");
        assert_eq!(task_line("a", "<Command>C:\\a.exe</Command><Arguments>--key x</Arguments>"), "a (runs C:\\a.exe)");
    }

    #[test]
    fn codex_and_antigravity_ends_are_recognised() {
        assert_eq!(codex_line(r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#), Some(false));
        assert_eq!(codex_line(r#"{"type":"event_msg","payload":{"type":"task_started"}}"#), Some(true));
        assert_eq!(codex_line(r#"{"type":"event_msg","payload":{"type":"token_count"}}"#), None);
        let done = r#"{"type":"PLANNER_RESPONSE","status":"DONE"}"#;
        assert!(!antigravity_busy(Some(done), Duration::from_secs(300)));
        assert!(antigravity_busy(Some(done), Duration::from_secs(30)));
        assert!(antigravity_busy(Some(r#"{"type":"PLANNER_RESPONSE","tool_calls":[{}]}"#), Duration::from_secs(300)));
    }

    #[test]
    fn processor_use_tells_work_from_idling() {
        let s = |v: &[(u32, &str, u64)]| Cpu(v.iter().map(|(p, n, t)| (*p, (n.to_string(), *t))).collect());
        let sec = 10_000_000u64;
        let a = s(&[(1, "cargo", 0), (2, "chrome", 0), (3, "node", 0), (4, "svchost", 0)]);
        let b = s(&[(1, "cargo", 30 * sec), (2, "chrome", 20 * sec), (3, "node", sec), (4, "svchost", 90 * sec), (5, "ffmpeg", 40 * sec)]);
        assert_eq!(cpu_busy(&a, &b, 60.0), ["cargo", "ffmpeg"]);
        let game = s(&[(2, "chrome", 90 * sec)]);
        assert_eq!(cpu_busy(&a, &game, 60.0), ["chrome"]);
    }
}
