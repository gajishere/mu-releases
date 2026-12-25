//! Jobs: a list of exact steps the user approves once. Waiting steps only look at files, programs
//! and the clock; AI work always happens in mu sessions, where mu's own approvals apply.

use chrono::{DateTime, Datelike, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

/// A program that ends with this code found nothing to do: skip to the `always` steps.
pub const NOTHING_TO_DO: i32 = 10;
/// The session an earlier step of the same job used.
pub const LAST: &str = "last";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    /// Another agent app: "antigravity", "codex" or "claude_code".
    WaitApp { app: String },
    WaitSession { session: String },
    /// Nothing on this PC is working any more, for `minutes` in a row.
    WaitQuiet { #[serde(default = "ten")] minutes: u32 },
    WaitUntil { time: String },
    WaitMinutes { minutes: u32 },
    WaitProgram { name: String },
    WaitFile { path: String, #[serde(default = "two")] minutes: u32 },
    WaitTask { name: String },
    StartTask { name: String },
    Run { command: String, #[serde(default)] folder: String },
    /// Sends `text` to a mu session (a new one in `folder`, with the saved setup named `setup`, when `session` is empty) and waits for the answer.
    Ask { #[serde(default)] session: String, #[serde(default)] folder: String, text: String, #[serde(default)] model: String, #[serde(default)] setup: String },
    /// Reads that session's last answer and sends it back to work, up to three times, until this holds.
    Check { question: String },
    /// Closes mu, optionally puts a new mu.exe in place, starts it and continues what was running.
    RestartMu { #[serde(default)] install: String },
    /// Back to step `from` (counting from 1) until a program there finds nothing to do.
    Repeat { from: usize },
    Notify { text: String },
    SleepPc,
}
fn ten() -> u32 { 10 }
fn two() -> u32 { 2 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(flatten)]
    pub action: Action,
    /// Also runs when an earlier step failed, was skipped, or found nothing to do.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Shown to the user, not approved yet.
    Draft,
    /// Approved, waiting for its next time.
    Scheduled,
    Running,
    NeedsYou,
    Done,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: String,
    pub bot: String,
    pub title: String,
    pub steps: Vec<Step>,
    /// "HH:MM" times. Empty: runs once, right after approval.
    pub times: Vec<String>,
    /// 0 = Monday. Empty: every day.
    pub days: Vec<u8>,
    pub state: State,
    /// Index of the current step.
    pub at: usize,
    /// What it is doing or why it stopped, in words for the user.
    pub note: String,
    /// The mu session its last `ask` used.
    pub session: String,
    /// Output of its last `run`, for `{output}` in later texts.
    pub output: String,
    /// The current step already did its one-time part (sent the prompt, started the program).
    pub begun: bool,
    /// Something went wrong or there was nothing to do: only `always` steps are left.
    pub winding_down: Option<State>,
    /// How often `repeat` went back.
    pub rounds: u32,
    /// How often the current `check` sent the session back to work.
    pub tries: u32,
    pub next: Option<DateTime<Local>>,
    pub log: Vec<String>,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            bot: String::new(),
            title: String::new(),
            steps: vec![],
            times: vec![],
            days: vec![],
            state: State::Draft,
            at: 0,
            note: String::new(),
            session: String::new(),
            output: String::new(),
            begun: false,
            winding_down: None,
            rounds: 0,
            tries: 0,
            next: None,
            log: vec![],
        }
    }
}

fn app_name(app: &str) -> &str {
    match app {
        "antigravity" => "Antigravity",
        "codex" => "Codex",
        "claude_code" => "Claude Code",
        other => other,
    }
}

fn mins(n: u32) -> String {
    if n == 1 { "1 minute".into() } else { format!("{n} minutes") }
}

impl Job {
    /// Still has something ahead of it.
    pub fn live(&self) -> bool {
        matches!(self.state, State::Draft | State::Scheduled | State::Running | State::NeedsYou)
    }
}

impl Action {
    /// What the user approves. Always made from the step itself, never from words the model chose.
    /// `title_of` turns a session id into its title.
    pub fn describe(&self, title_of: &dyn Fn(&str) -> Option<String>) -> String {
        let session = |s: &str| match s {
            LAST => "that session".to_string(),
            id => title_of(id).map_or_else(|| "a session that no longer exists".into(), |t| format!("“{t}”")),
        };
        match self {
            Action::WaitApp { app } => format!("Wait until {} is finished", app_name(app)),
            Action::WaitSession { session: s } => format!("Wait until {} is finished", session(s)),
            Action::WaitQuiet { minutes } => format!("Wait until nothing on this PC is working for {}", mins(*minutes)),
            Action::WaitUntil { time } => format!("Wait until {time}"),
            Action::WaitMinutes { minutes } => format!("Wait {}", mins(*minutes)),
            Action::WaitProgram { name } => format!("Wait until {name} closes"),
            Action::WaitFile { path, minutes } => format!("Wait until {path} is unchanged for {}", mins(*minutes)),
            Action::WaitTask { name } => format!("Wait until the Windows task {name} is finished"),
            Action::StartTask { name } => format!("Start the Windows task {name}"),
            Action::Run { command, folder } if folder.is_empty() => format!("Run: {command}"),
            Action::Run { command, folder } => format!("Run in {folder}: {command}"),
            Action::Ask { session: s, folder, text, model, setup } => {
                let to = if s.is_empty() {
                    let place = if folder.is_empty() { String::new() } else { format!(" in {folder}") };
                    let with = if model.is_empty() { String::new() } else { format!(" with {model}") };
                    let setup = if setup.is_empty() { String::new() } else { format!(", setup “{setup}”") };
                    format!("a new mu session{place}{with}{setup}")
                } else {
                    session(s)
                };
                format!("Tell {to}: {text}")
            }
            Action::Check { question } => format!("Check the answer, and send it back if this isn't true: {question}"),
            Action::RestartMu { install } if install.is_empty() => "Restart mu and continue what was running".into(),
            Action::RestartMu { install } => format!("Close mu, install {install}, start it and continue what was running"),
            Action::Repeat { from } => format!("Go back to step {from} until there is nothing left"),
            Action::Notify { text } => format!("Tell you: {text}"),
            Action::SleepPc => "Put the PC to sleep once you're away from it".into(),
        }
    }

    pub fn is_wait(&self) -> bool {
        matches!(
            self,
            Action::WaitApp { .. } | Action::WaitSession { .. } | Action::WaitQuiet { .. } | Action::WaitUntil { .. }
                | Action::WaitMinutes { .. } | Action::WaitProgram { .. } | Action::WaitFile { .. } | Action::WaitTask { .. }
        )
    }
}

pub fn clock(t: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(t.trim(), "%H:%M").ok()
}

/// The first time after `from` that this routine should run.
pub fn next_run(times: &[String], days: &[u8], from: DateTime<Local>) -> Option<DateTime<Local>> {
    let times: Vec<NaiveTime> = times.iter().filter_map(|t| clock(t)).collect();
    (0..8)
        .flat_map(|d| {
            let day = from.date_naive() + chrono::Days::new(d);
            times.iter().map(move |t| day.and_time(*t))
        })
        .filter(|at| days.is_empty() || days.contains(&(at.weekday().num_days_from_monday() as u8)))
        .filter_map(|at| Local.from_local_datetime(&at).earliest())
        .filter(|at| *at > from)
        .min()
}

impl Job {
    pub fn is_routine(&self) -> bool {
        !self.times.is_empty()
    }

    pub fn is_live(&self) -> bool {
        matches!(self.state, State::Running | State::NeedsYou)
    }

    pub fn log(&mut self, text: impl AsRef<str>) {
        self.log.push(format!("{} {}", Local::now().format("%a %H:%M"), text.as_ref()));
        let extra = self.log.len().saturating_sub(60);
        self.log.drain(..extra);
    }

    /// Checks a plan the model wrote. The message is for the model as much as for the user.
    pub fn check(&self, session_exists: &dyn Fn(&str) -> bool) -> Result<(), String> {
        if self.steps.is_empty() || self.steps.len() > 30 {
            return Err("a job needs 1 to 30 steps".into());
        }
        if self.times.len() > 24 || self.times.iter().any(|t| clock(t).is_none()) {
            return Err("times must look like 18:15".into());
        }
        if self.days.iter().any(|d| *d > 6) {
            return Err("days go from 0 (Monday) to 6 (Sunday)".into());
        }
        let mut asked = false;
        for (i, step) in self.steps.iter().enumerate() {
            let n = i + 1;
            let known = |s: &str| if s == LAST { asked } else { session_exists(s) };
            let ok = match &step.action {
                Action::WaitApp { app } => matches!(app.as_str(), "antigravity" | "codex" | "claude_code"),
                Action::WaitSession { session } => known(session),
                Action::WaitUntil { time } => clock(time).is_some(),
                Action::WaitQuiet { minutes } | Action::WaitMinutes { minutes } | Action::WaitFile { minutes, .. } if !(1..=1440).contains(minutes) => false,
                Action::Run { command, .. } => !command.trim().is_empty(),
                Action::WaitProgram { name } | Action::WaitTask { name } | Action::StartTask { name } => !name.trim().is_empty(),
                Action::Ask { session, text, .. } => {
                    let ok = !text.trim().is_empty() && (session.is_empty() || known(session));
                    asked = true;
                    ok
                }
                Action::Check { question } => asked && !question.trim().is_empty(),
                Action::Repeat { from } => (1..n).contains(from),
                _ => true,
            };
            if !ok {
                return Err(format!("step {n} is incomplete or names something that doesn't exist"));
            }
        }
        Ok(())
    }

    pub fn start(&mut self) {
        self.state = State::Running;
        self.at = 0;
        self.begun = false;
        self.winding_down = None;
        self.rounds = 0;
        self.tries = 0;
        self.session.clear();
        self.output.clear();
        self.note.clear();
        self.log("Started");
    }

    /// The current step is over: go to the next one that still applies, or finish.
    pub fn advance(&mut self, now: DateTime<Local>) {
        self.begun = false;
        self.tries = 0;
        self.note.clear();
        self.at += 1;
        while self.winding_down.is_some() && self.steps.get(self.at).is_some_and(|s| !s.always) {
            self.at += 1;
        }
        if self.at < self.steps.len() {
            return;
        }
        let end = self.winding_down.unwrap_or(State::Done);
        self.log(match end {
            State::Done => "Finished",
            _ => "Ended",
        });
        self.finish(end, now);
    }

    /// Leaves out the rest, except the steps that must always run.
    pub fn wind_down(&mut self, end: State, why: &str, now: DateTime<Local>) {
        self.log(why);
        self.winding_down.get_or_insert(end);
        self.advance(now);
        if self.state != State::Running {
            self.note = why.to_string();
        }
    }

    pub fn finish(&mut self, end: State, now: DateTime<Local>) {
        self.begun = false;
        self.state = end;
        if self.is_routine() {
            self.next = next_run(&self.times, &self.days, now);
            self.state = State::Scheduled;
        }
    }

    pub fn when(&self) -> String {
        let days = match self.days.as_slice() {
            [] => "Every day".to_string(),
            d => d.iter().map(|d| ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][*d as usize % 7]).collect::<Vec<_>>().join(", "),
        };
        format!("{days} at {}", self.times.join(" and "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Local> {
        Local.from_local_datetime(&chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()).unwrap()
    }
    fn job(steps: &str) -> Job {
        Job { steps: serde_json::from_str(steps).unwrap(), title: "t".into(), ..Default::default() }
    }

    #[test]
    fn a_routine_runs_at_the_next_of_its_times() {
        let t = vec!["18:15".to_string(), "21:00".to_string()];
        assert_eq!(next_run(&t, &[], at("2026-12-23 08:00")), Some(at("2026-12-23 18:15")));
        assert_eq!(next_run(&t, &[], at("2026-12-23 18:15")), Some(at("2026-12-23 21:00")));
        assert_eq!(next_run(&t, &[], at("2026-12-23 22:00")), Some(at("2026-12-24 18:15")));
        // 23 Dec 2026 is a Wednesday; Mondays only.
        assert_eq!(next_run(&t, &[0], at("2026-12-23 08:00")), Some(at("2026-12-28 18:15")));
        assert_eq!(next_run(&[], &[], at("2026-12-23 08:00")), None);
    }

    #[test]
    fn nothing_to_do_or_a_failure_still_runs_the_always_steps() {
        let mut j = job(r#"[{"do":"run","command":"fetch"},{"do":"ask","text":"{output}"},{"do":"wait_quiet","minutes":10,"always":true},{"do":"sleep_pc","always":true}]"#);
        let now = at("2026-12-23 18:20");
        j.start();
        j.wind_down(State::Done, "No request", now);
        assert_eq!((j.at, j.state), (2, State::Running));
        j.advance(now);
        assert_eq!(j.at, 3);
        j.advance(now);
        assert_eq!(j.state, State::Done);
        j.start();
        j.wind_down(State::Failed, "It broke", now);
        assert_eq!(j.at, 2);
        j.advance(now);
        j.advance(now);
        assert_eq!(j.state, State::Failed);
    }

    #[test]
    fn every_check_has_its_own_tries_however_often_the_job_repeats() {
        let mut j = job(r#"[{"do":"ask","text":"x"},{"do":"check","question":"done"},{"do":"repeat","from":1}]"#);
        j.start();
        (j.at, j.rounds, j.tries) = (1, 5, 3);
        j.advance(at("2026-12-23 18:20"));
        assert_eq!((j.at, j.rounds, j.tries), (2, 5, 0));
    }

    #[test]
    fn a_routine_goes_back_to_waiting_for_its_next_time() {
        let mut j = job(r#"[{"do":"notify","text":"hi"}]"#);
        j.times = vec!["18:15".into(), "21:00".into()];
        j.start();
        j.advance(at("2026-12-23 18:16"));
        assert_eq!((j.state, j.next), (State::Scheduled, Some(at("2026-12-23 21:00"))));
    }

    #[test]
    fn plans_that_cannot_work_are_refused() {
        let any = |_: &str| false;
        assert!(job("[]").check(&any).is_err());
        assert!(job(r#"[{"do":"wait_session","session":"gone"}]"#).check(&any).is_err());
        assert!(job(r#"[{"do":"check","question":"tests pass"}]"#).check(&any).is_err());
        assert!(job(r#"[{"do":"repeat","from":1}]"#).check(&any).is_err());
        assert!(job(r#"[{"do":"wait_app","app":"notepad"}]"#).check(&any).is_err());
        assert!(job(r#"[{"do":"ask","text":"build"},{"do":"wait_session","session":"last"},{"do":"check","question":"tests pass"},{"do":"repeat","from":1}]"#).check(&any).is_ok());
        let mut bad = job(r#"[{"do":"sleep_pc"}]"#);
        bad.times = vec!["25:00".into()];
        assert!(bad.check(&any).is_err());
    }

    #[test]
    fn the_approved_text_shows_the_real_command() {
        let none = |_: &str| None;
        let run = Action::Run { command: "git push".into(), folder: r"C:\x".into() };
        assert_eq!(run.describe(&none), r"Run in C:\x: git push");
        assert!(Action::WaitSession { session: "x".into() }.describe(&none).contains("no longer exists"));
    }
}
