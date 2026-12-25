//! Carries out approved jobs, one thread per running job. A waiting job looks at the world every
//! few seconds and sleeps in between; with no job there is no thread at all.

use super::job::{Action, Job, LAST, NOTHING_TO_DO, State, next_run};
use super::{Bot, BotsConfig, Said, Saved, brain, link, watch};
use chrono::Local;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MuSession {
    pub id: String,
    pub title: String,
    pub folder: String,
    /// "working", "asks" (needs the user) or "idle".
    pub state: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Mu {
    pub exe: String,
    pub light: bool,
    pub accent: u32,
    pub sessions: Vec<MuSession>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct News {
    /// Empty: about a mu session, told by the first bot.
    pub bot: String,
    pub text: String,
    pub good: bool,
    pub session: String,
}

#[derive(Default)]
pub struct World {
    pub cfg: BotsConfig,
    pub saved: Saved,
    pub mu: Mu,
    /// Bots waiting for Claude's answer.
    pub thinking: HashSet<String>,
    /// The newest thing worth telling, until the user clicks it away.
    pub news: Option<News>,
    replies: HashMap<u64, Value>,
    last_request: u64,
}

static WORLD: LazyLock<(Mutex<World>, Condvar)> = LazyLock::new(Default::default);
/// Repaints; set by the window side.
pub static POKE: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

pub fn world() -> MutexGuard<'static, World> {
    WORLD.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// Changes the world, saves it, wakes waiting jobs and repaints.
pub fn change<R>(f: impl FnOnce(&mut World) -> R) -> R {
    let mut w = world();
    let r = f(&mut w);
    super::save_saved(&w.saved);
    drop(w);
    awaken();
    r
}

fn awaken() {
    WORLD.1.notify_all();
    if let Some(poke) = POKE.get() {
        poke();
    }
}

impl World {
    pub fn job(&mut self, id: &str) -> Option<&mut Job> {
        self.saved.jobs.iter_mut().find(|j| j.id == id)
    }
    pub fn title_of(&self, id: &str) -> Option<String> {
        self.mu.sessions.iter().find(|s| s.id == id).map(|s| s.title.clone())
    }
    fn say(&mut self, bot: &str, mine: bool, text: impl Into<String>) {
        self.saved.chat.push(Said { bot: bot.into(), mine, text: text.into() });
        let extra = self.saved.chat.len().saturating_sub(200);
        self.saved.chat.drain(..extra);
    }
    fn mu_working(&self) -> Vec<String> {
        self.mu.sessions.iter().filter(|s| s.state == "working").map(|s| s.title.clone()).collect()
    }
}

// ---------------------------------------------------------------- talking with mu

/// A message from mu: its status, or the answer to a request.
pub fn hear_mu(msg: &Value) {
    match msg["op"].as_str() {
        Some("status") => {
            let Ok(new) = serde_json::from_value::<Mu>(msg["mu"].clone()) else { return };
            let mut w = world();
            let done = new.sessions.iter().find(|s| {
                s.state == "idle" && w.mu.sessions.iter().any(|o| o.id == s.id && o.state == "working")
            });
            if let Some(s) = done {
                w.news = Some(News { bot: String::new(), text: format!("“{}” is finished", s.title), good: true, session: s.id.clone() });
            }
            w.mu = new;
        }
        Some("reply") => {
            if let Some(id) = msg["id"].as_u64() {
                world().replies.insert(id, msg["value"].clone());
            }
        }
        _ => return,
    }
    awaken();
}

#[cfg(windows)]
pub fn mu_is_up() -> bool {
    link::find(link::MU).is_some()
}
#[cfg(not(windows))]
pub fn mu_is_up() -> bool {
    false
}
#[cfg(not(windows))]
use fake::tell_mu;
#[cfg(not(windows))]
mod fake {
    pub fn tell_mu(_: &serde_json::Value) -> bool { false }
}
#[cfg(windows)]
use link::tell_mu;

fn ask_mu(op: &str, mut params: Value) -> Result<Value, String> {
    let id = {
        let mut w = world();
        w.last_request += 1;
        w.last_request
    };
    params["op"] = json!(op);
    params["id"] = json!(id);
    if !tell_mu(&params) {
        return Err("mu isn't answering".into());
    }
    let end = Instant::now() + Duration::from_secs(30);
    let mut w = world();
    loop {
        if let Some(v) = w.replies.remove(&id) {
            return match v["error"].as_str() {
                Some(e) => Err(e.to_string()),
                None => Ok(v),
            };
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("mu didn't answer in time".into());
        }
        w = WORLD.1.wait_timeout(w, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}

fn mu_exe() -> Option<PathBuf> {
    let known = PathBuf::from(&world().mu.exe);
    let installed = std::env::var_os("LOCALAPPDATA").map(|l| Path::new(&l).join("Programs").join("mu").join("mu.exe"));
    [Some(known), installed].into_iter().flatten().find(|p| p.is_file())
}

/// Starts mu when the user asks for it.
pub fn open_mu() {
    if let Some(exe) = mu_exe() {
        let _ = launch(&exe);
    }
}

/// Starts a program that must not end with this one.
fn launch(exe: &Path) -> Result<(), String> {
    let mut c = std::process::Command::new(exe);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x8); // DETACHED_PROCESS
    c.current_dir(exe.parent().unwrap_or(Path::new("."))).spawn().map(|_| ()).map_err(|e| format!("I couldn't start {}: {e}", exe.display()))
}

// ---------------------------------------------------------------- running a job

/// Why a step didn't simply finish.
enum Stop {
    /// The user stopped the job, or it isn't running any more.
    Gone,
    /// A program found nothing to do.
    Nothing(String),
    Failed(String),
}
impl From<String> for Stop {
    fn from(s: String) -> Self {
        Stop::Failed(s)
    }
}
type Step<T = ()> = Result<T, Stop>;

struct Run(String);

impl Run {
    /// Waits, but gives up as soon as the job is stopped.
    fn pause(&self, secs: u64) -> Step {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut w = world();
        loop {
            if w.job(&self.0).is_none_or(|j| j.state != State::Running) {
                return Err(Stop::Gone);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            w = WORLD.1.wait_timeout(w, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn edit(&self, f: impl FnOnce(&mut Job)) {
        change(|w| {
            if let Some(j) = w.job(&self.0) {
                f(j);
            }
        });
    }

    fn note(&self, text: &str) {
        let same = world().job(&self.0).is_none_or(|j| j.note == text);
        if !same {
            self.edit(|j| j.note = text.to_string());
        }
    }

    /// Looks every `secs` until `look` finds nothing in the way, twice in a row.
    fn wait_until_clear(&self, secs: u64, mut look: impl FnMut() -> Step<Option<String>>) -> Step {
        let started = Instant::now();
        let mut clear = 0;
        loop {
            match look()? {
                Some(why) => {
                    clear = 0;
                    self.note(&why);
                }
                None => clear += 1,
            }
            if clear == 2 {
                return Ok(());
            }
            if started.elapsed() > Duration::from_secs(24 * 3600) {
                return Err(Stop::Failed("I waited a whole day and it still wasn't finished.".into()));
            }
            self.pause(if clear == 1 { secs.min(5) } else { secs })?;
        }
    }

    fn wait_session(&self, id: &str) -> Step {
        // The status follows a sent prompt within a second or two.
        self.pause(4)?;
        self.wait_until_clear(5, || {
            if !mu_is_up() {
                return Ok(Some("mu is closed. I'll carry on when it's back.".into()));
            }
            let w = world();
            let Some(s) = w.mu.sessions.iter().find(|s| s.id == id) else {
                return Err(Stop::Failed("That mu session no longer exists.".into()));
            };
            Ok(match s.state.as_str() {
                "working" => Some(format!("“{}” is working", s.title)),
                "asks" => Some(format!("“{}” needs an answer from you", s.title)),
                _ => None,
            })
        })
    }

    fn need_mu(&self) -> Step {
        if !mu_is_up() {
            self.note("Starting mu");
            launch(&mu_exe().ok_or("I can't find mu on this PC.".to_string())?)?;
        }
        for _ in 0..60 {
            if mu_is_up() && !world().mu.exe.is_empty() && ask_mu("hello", json!({})).is_ok() {
                return Ok(());
            }
            self.pause(2)?;
        }
        Err(Stop::Failed("mu didn't start.".into()))
    }

    fn last_answer(&self, session: &str) -> Step<String> {
        let v = ask_mu("last", json!({"session": session}))?;
        if let Some(e) = v["failed"].as_str() {
            return Err(Stop::Failed(format!("The session stopped with an error: {e}")));
        }
        Ok(v["text"].as_str().unwrap_or_default().to_string())
    }

    fn quiet(&self, minutes: u32) -> Step {
        let mut since = Instant::now();
        let mut before = (watch::cpu(), Instant::now());
        let mut last = Vec::new();
        self.note("Looking at what is still working");
        self.pause(20)?;
        loop {
            let now = (watch::cpu(), Instant::now());
            let secs = (now.1 - before.1).as_secs_f64();
            let mu = if mu_is_up() { world().mu_working() } else { vec![] };
            let busy = watch::working(&mu, Some((&before.0, &now.0, secs)));
            before = now;
            if busy.is_empty() {
                let left = (u64::from(minutes) * 60).saturating_sub(since.elapsed().as_secs());
                if left == 0 {
                    return Ok(());
                }
                self.note(&format!("Everything is quiet, {} more min to be sure", left.div_ceil(60)));
            } else {
                since = Instant::now();
                self.note(&format!("Still working: {}", busy.join(", ")));
            }
            if busy != last {
                self.edit(|j| j.log(if busy.is_empty() { "Everything is quiet".into() } else { format!("Still working: {}", busy.join(", ")) }));
                last = busy;
            }
            self.pause(30)?;
        }
    }

    fn command(&self, job: &Job, command: &str, folder: &str) -> Step {
        if job.begun {
            return Err(Stop::Failed("I was restarted while this command was running, so I don't know if it finished.".into()));
        }
        if !folder.is_empty() && !Path::new(folder).is_dir() {
            return Err(Stop::Failed(format!("The folder {folder} doesn't exist.")));
        }
        self.edit(|j| {
            j.begun = true;
            j.note = "Running a program".into();
        });
        let script = format!(
            "$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; $LASTEXITCODE=$null\n{command}\n$ok=$?; if ($null -ne $LASTEXITCODE) {{ exit $LASTEXITCODE }} elseif (-not $ok) {{ exit 1 }}"
        );
        let logs = super::dir().join("logs");
        let _ = std::fs::create_dir_all(&logs);
        let log = logs.join(format!("{}-{}.txt", job.id, job.at + 1));
        let file = std::fs::File::create(&log).map_err(|e| e.to_string())?;
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &script])
            // Never pasted into the command itself: it can hold anything.
            .env("MU_OUTPUT", &job.output)
            .stdin(std::process::Stdio::null())
            .stderr(file.try_clone().map_err(|e| e.to_string())?)
            .stdout(file);
        if !folder.is_empty() {
            c.current_dir(folder);
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
        let mut child = c.spawn().map_err(|e| format!("I couldn't start it: {e}"))?;
        let started = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
                break s;
            }
            let quick = started.elapsed() < Duration::from_secs(10);
            if let Err(gone) = self.pause(if quick { 1 } else { 4 }) {
                crate::backend::kill_pid_tree_sync(child.id());
                return Err(gone);
            }
        };
        let bytes = std::fs::read(&log).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let last: String = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(4000).collect();
        self.edit(|j| j.output = last.clone());
        match status.code() {
            Some(0) => Ok(()),
            Some(NOTHING_TO_DO) => Err(Stop::Nothing(if last.is_empty() { "There was nothing to do".into() } else { last.chars().take(200).collect() })),
            code => Err(Stop::Failed(format!("The command ended with code {}: {}", code.unwrap_or(-1), last.chars().take(200).collect::<String>()))),
        }
    }

    fn restart_mu(&self, install: &str) -> Step {
        if !install.is_empty() {
            let ok = std::fs::File::open(install).is_ok_and(|mut f| {
                let mut mz = [0; 2];
                std::io::Read::read_exact(&mut f, &mut mz).is_ok() && &mz == b"MZ"
            });
            if !ok {
                return Err(Stop::Failed(format!("{install} isn't a program I can install.")));
            }
        }
        let exe = mu_exe().ok_or("I can't find mu on this PC.".to_string())?;
        if mu_is_up() {
            // mu lets its sessions finish their step first, and goes on with them by itself later.
            self.note("Closing mu");
            ask_mu("quit", json!({}))?;
            let mut tries = 0;
            // The window goes first, the program a moment later.
            while mu_is_up() || in_use(&exe) {
                tries += 1;
                if tries > 120 {
                    return Err(Stop::Failed("mu didn't close.".into()));
                }
                self.pause(1)?;
            }
        }
        if !install.is_empty() {
            self.note("Putting the new mu in place");
            let (new, old) = (exe.with_extension("exe.new"), exe.with_extension("exe.bak"));
            std::fs::copy(install, &new).map_err(|e| format!("I couldn't copy the new mu: {e}"))?;
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&exe, &old).map_err(|e| format!("I couldn't replace mu: {e}"))?;
            if let Err(e) = std::fs::rename(&new, &exe) {
                let _ = std::fs::rename(&old, &exe);
                return Err(Stop::Failed(format!("I couldn't replace mu: {e}")));
            }
        }
        world().mu = Mu { exe: exe.display().to_string(), ..Default::default() };
        self.need_mu()?;
        Ok(())
    }

    fn sleep_pc(&self) -> Step {
        const AWAY: u64 = 10 * 60;
        let started = Instant::now();
        loop {
            if started.elapsed() > Duration::from_secs(12 * 3600) {
                return Err(Stop::Nothing("You stayed at the PC, so I left it on".into()));
            }
            let mu = if mu_is_up() { world().mu_working() } else { vec![] };
            let busy = watch::working(&mu, None);
            if !busy.is_empty() {
                self.note(&format!("Not sleeping yet, still working: {}", busy.join(", ")));
                self.pause(60)?;
                continue;
            }
            let idle = idle_secs();
            if idle < AWAY {
                self.note("I'll put the PC to sleep once you're away");
                self.pause((AWAY - idle).clamp(15, 60))?;
                continue;
            }
            let mut left = 60;
            while left > 0 && idle_secs() >= AWAY {
                self.note(&format!("Going to sleep in {left} seconds. Move the mouse to stop it."));
                self.pause(5)?;
                left -= 5;
            }
            if left == 0 {
                return Ok(());
            }
            self.edit(|j| j.log("You came back, so the PC stays on for now"));
        }
    }

    fn step(&self, job: &Job, action: &Action) -> Step {
        let resolve = |s: &str| if s == LAST { job.session.clone() } else { s.to_string() };
        let fill = |t: &str| t.replace("{output}", &job.output);
        match action {
            Action::WaitApp { app } => self.wait_until_clear(15, || {
                let busy = watch::app(app);
                Ok((!busy.is_empty()).then(|| format!("{} is still working", busy.join(", "))))
            }),
            Action::WaitSession { session } => self.wait_session(&resolve(session)),
            Action::WaitQuiet { minutes } => self.quiet(*minutes),
            Action::WaitUntil { time } => {
                let at = next_run(&[time.clone()], &[], Local::now()).ok_or("That isn't a time.".to_string())?;
                self.note(&format!("Waiting until {time}"));
                while Local::now() < at {
                    self.pause((at - Local::now()).num_seconds().clamp(1, 60) as u64)?;
                }
                Ok(())
            }
            Action::WaitMinutes { minutes } => {
                self.note(&format!("Waiting until {}", (Local::now() + chrono::Duration::minutes(i64::from(*minutes))).format("%H:%M")));
                self.pause(u64::from(*minutes) * 60)
            }
            Action::WaitProgram { name } => self.wait_until_clear(10, || Ok(watch::program_running(name).then(|| format!("{name} is still open")))),
            Action::WaitFile { path, minutes } => self.wait_until_clear(15, || {
                let quiet = watch::file_quiet_for(path);
                Ok(match quiet {
                    Some(q) if q >= Duration::from_secs(u64::from(*minutes) * 60) => None,
                    Some(_) => Some(format!("{path} is still changing")),
                    None => Some(format!("{path} doesn't exist yet")),
                })
            }),
            Action::WaitTask { name } => {
                // A routine often starts in the same minute as the task it follows.
                for _ in 0..9 {
                    if watch::task_running(name)? {
                        break;
                    }
                    self.note(&format!("Waiting for {name} to start"));
                    self.pause(10)?;
                }
                self.wait_until_clear(15, || Ok(watch::task_running(name)?.then(|| format!("{name} is running"))))
            }
            Action::StartTask { name } => Ok(watch::start_task(name)?),
            Action::Run { command, folder } => self.command(job, command, folder),
            Action::Ask { session, folder, text, model, setup } => {
                let mut to = resolve(session);
                if !job.begun {
                    self.need_mu()?;
                    if to.is_empty() {
                        let v = ask_mu("new", json!({"folder": folder, "model": model, "setup": setup, "title": format!("{}, {}", job.title, Local::now().format("%a %-d %b"))}))?;
                        to = v["session_id"].as_str().unwrap_or_default().to_string();
                    }
                    ask_mu("send", json!({"session": to, "text": fill(text)}))?;
                    self.edit(|j| {
                        j.session = to.clone();
                        j.begun = true;
                    });
                } else {
                    to = job.session.clone();
                }
                self.wait_session(&to)?;
                self.last_answer(&to).map(|_| ())
            }
            Action::Check { question } => {
                self.need_mu()?;
                for round in job.tries..=3 {
                    self.note("Reading the answer");
                    let answer = self.last_answer(&job.session)?;
                    let bot = bot_of(&job.bot);
                    let mut verdict = brain::check(&bot, question, &answer);
                    for _ in 0..3 {
                        if verdict.is_ok() {
                            break;
                        }
                        self.pause(300)?;
                        verdict = brain::check(&bot, question, &answer);
                    }
                    let Some(reply) = verdict? else { return Ok(()) };
                    if round == 3 {
                        break;
                    }
                    self.edit(|j| {
                        j.tries = round + 1;
                        j.log(format!("Sent back: {reply}"));
                    });
                    ask_mu("send", json!({"session": job.session, "text": reply}))?;
                    self.wait_session(&job.session)?;
                }
                Err(Stop::Failed(format!("After three tries this still isn't true: {question}")))
            }
            Action::RestartMu { install } => self.restart_mu(install),
            Action::Repeat { .. } => Ok(()),
            Action::Notify { text } => {
                crate::notify::send_desktop_notification(&job.title, &fill(text), &job.session);
                Ok(())
            }
            Action::SleepPc => self.sleep_pc(),
        }
    }

    fn go(&self) {
        loop {
            let Some(job) = world().job(&self.0).filter(|j| j.state == State::Running).cloned() else { return };
            let Some(step) = job.steps.get(job.at).cloned() else { return };
            let title = { let w = world(); step.action.describe(&|id| w.title_of(id)) };
            let result = self.step(&job, &step.action);
            let now = Local::now();
            let sleep = step.action == Action::SleepPc && result.is_ok();
            let mut tell = None;
            self.edit(|j| {
                if j.state != State::Running {
                    return;
                }
                match result {
                    Ok(()) => {
                        j.log(format!("Done: {title}"));
                        match &step.action {
                            Action::Repeat { from } if j.rounds < 30 && j.winding_down.is_none() => {
                                j.rounds += 1;
                                j.at = from - 1;
                                j.begun = false;
                            }
                            _ => j.advance(now),
                        }
                    }
                    Err(Stop::Gone) => {}
                    Err(Stop::Nothing(why)) => j.wind_down(State::Done, &why, now),
                    Err(Stop::Failed(why)) => {
                        tell = Some(why.clone());
                        // With closing steps ahead nobody has to be home. Otherwise ask.
                        if j.winding_down.is_some() || j.steps[j.at + 1..].iter().any(|s| s.always) {
                            j.wind_down(State::Failed, &why, now);
                        } else {
                            j.log(&why);
                            j.note = why;
                            j.state = State::NeedsYou;
                        }
                    }
                }
            });
            {
                let mut w = world();
                let ended = w.job(&self.0).filter(|j| j.state != State::Running).cloned();
                let failed = tell.is_some() || job.winding_down == Some(State::Failed);
                if let Some(j) = ended.filter(|j| j.state != State::NeedsYou && !sleep) {
                    let how = if failed { "didn't work out" } else { "is done" };
                    w.news = Some(News { bot: j.bot, text: format!("{} {how}", j.title), good: !failed, session: j.session });
                }
            }
            awaken();
            if let Some(why) = tell {
                crate::notify::send_desktop_notification(&format!("{} needs a look", job.title), &why, &job.session);
            }
            if sleep {
                sleep_now();
            }
        }
    }
}

fn in_use(exe: &Path) -> bool {
    exe.exists() && std::fs::OpenOptions::new().write(true).open(exe).is_err()
}

#[cfg(windows)]
fn idle_secs() -> u64 {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: `i` has its size set as required.
    unsafe { if GetLastInputInfo(&mut i).as_bool() { u64::from(GetTickCount().wrapping_sub(i.dwTime)) / 1000 } else { 0 } }
}
#[cfg(windows)]
fn sleep_now() {
    if std::env::var_os("MU_BOTS_TEST").is_some() {
        return;
    }
    // SAFETY: no pointers involved.
    unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) };
}
#[cfg(not(windows))]
fn idle_secs() -> u64 { 0 }
#[cfg(not(windows))]
fn sleep_now() {}

fn spawn(id: &str) {
    let run = Run(id.to_string());
    std::thread::spawn(move || run.go());
}

/// Shows a job prepared as a file, waiting for the user's OK.
pub fn take_prepared_job() {
    let bot = bot_of("").id;
    if let Some(job) = super::take_prepared_job(&bot) {
        change(|w| {
            w.saved.jobs.retain(|j| !(j.bot == bot && j.state == State::Draft));
            w.saved.jobs.push(job);
        });
    }
}

/// Carries on with what was running when the bots process ended.
pub fn resume() {
    let ids: Vec<String> = world().saved.jobs.iter().filter(|j| j.state == State::Running).map(|j| j.id.clone()).collect();
    ids.iter().for_each(|id| spawn(id));
}

/// Starts routines whose time has come. One missed by more than two hours (the PC was off) waits for its next time.
pub fn start_due() {
    let now = Local::now();
    if !world().saved.jobs.iter().any(|j| j.state == State::Scheduled && j.next.is_some_and(|n| n <= now)) {
        return;
    }
    let mut begin = vec![];
    change(|w| {
        for j in w.saved.jobs.iter_mut().filter(|j| j.state == State::Scheduled) {
            let Some(at) = j.next.filter(|n| *n <= now) else { continue };
            if now - at > chrono::Duration::hours(2) {
                j.log(format!("Missed {}, the PC was off", at.format("%a %H:%M")));
                j.next = next_run(&j.times, &j.days, now);
            } else {
                j.start();
                begin.push(j.id.clone());
            }
        }
    });
    begin.iter().for_each(|id| spawn(id));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Start,
    RunNow,
    Again,
    Skip,
    Stop,
    Remove,
}

/// A button on a job's card.
pub fn press(id: &str, what: Press) {
    let now = Local::now();
    let go = change(|w| {
        if what == Press::Remove {
            w.saved.jobs.retain(|j| j.id != id);
            return false;
        }
        let Some(j) = w.job(id) else { return false };
        match what {
            Press::Start if j.state == State::Draft => {
                if j.is_routine() {
                    j.state = State::Scheduled;
                    j.next = next_run(&j.times, &j.days, now);
                    return false;
                }
                j.start();
                true
            }
            Press::RunNow if j.state == State::Scheduled => {
                j.start();
                true
            }
            Press::Again if j.state == State::NeedsYou => {
                j.state = State::Running;
                j.begun = false;
                j.note.clear();
                true
            }
            Press::Skip if j.state == State::NeedsYou => {
                j.state = State::Running;
                j.log("You skipped this step");
                j.advance(now);
                j.state == State::Running
            }
            Press::Stop if j.is_live() => {
                j.log("You stopped it");
                j.finish(State::Stopped, now);
                false
            }
            _ => false,
        }
    });
    if go {
        spawn(id);
    }
}

fn bot_of(id: &str) -> Bot {
    let w = world();
    w.cfg.bots.iter().find(|b| b.id == id).or(w.cfg.bots.first()).cloned().unwrap_or_default()
}

/// The user said something to a bot.
pub fn hear_user(bot: &str, text: &str) {
    let bot = bot_of(bot);
    change(|w| {
        w.say(&bot.id, true, text);
        w.thinking.insert(bot.id.clone());
    });
    std::thread::spawn(move || {
        let (mut facts, chat, ids) = {
            let w = world();
            let sessions: Vec<Value> = w.mu.sessions.iter().take(40).map(|s| json!({"id": s.id, "title": s.title, "folder": s.folder, "state": s.state})).collect();
            let jobs: Vec<Value> = w.saved.jobs.iter().map(|j| json!({"id": j.id, "title": j.title, "state": j.state, "now": j.note, "when": j.is_routine().then(|| j.when()), "log": j.log.iter().rev().take(12).collect::<Vec<_>>()})).collect();
            let chat: Vec<String> = w.saved.chat.iter().filter(|s| s.bot == bot.id).rev().take(12).map(|s| format!("{}: {}", if s.mine { "User" } else { "You" }, s.text)).collect();
            let ids: HashSet<String> = w.mu.sessions.iter().map(|s| s.id.clone()).collect();
            (json!({"mu_sessions": sessions, "your_jobs": jobs}), chat.into_iter().rev().collect::<Vec<_>>().join("\n"), ids)
        };
        let up = mu_is_up();
        let mu = if up { world().mu_working() } else { vec![] };
        facts["now"] = json!(Local::now().format("%A %Y-%m-%d %H:%M").to_string());
        facts["mu_is_open"] = json!(up);
        facts["working_right_now"] = json!(watch::working(&mu, None));
        facts["windows_tasks"] = json!(watch::task_names());
        let answer = brain::ask(&bot, &facts, &chat, &|id| ids.contains(id));
        change(|w| {
            w.thinking.remove(&bot.id);
            match answer {
                Ok(a) => {
                    if !a.say.is_empty() {
                        w.say(&bot.id, false, a.say);
                    }
                    if let Some(id) = a.stop {
                        if let Some(j) = w.job(&id).filter(|j| j.is_live()) {
                            j.log("You asked to stop it");
                            j.times.clear();
                            j.finish(State::Stopped, Local::now());
                        } else {
                            w.saved.jobs.retain(|j| j.id != id);
                        }
                    }
                    if let Some(job) = a.job {
                        // A new plan replaces the one that was never started.
                        w.saved.jobs.retain(|j| !(j.bot == bot.id && j.state == State::Draft));
                        w.saved.jobs.push(job);
                    }
                    let done: Vec<String> = w.saved.jobs.iter().filter(|j| matches!(j.state, State::Done | State::Failed | State::Stopped)).map(|j| j.id.clone()).collect();
                    for id in done.iter().take(done.len().saturating_sub(10)) {
                        w.saved.jobs.retain(|j| &j.id != id);
                    }
                }
                Err(e) => w.say(&bot.id, false, e),
            }
        });
    });
}
