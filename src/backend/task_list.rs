//! The list of tasks a lead hands out: what each one waits for, whether the list makes sense, and
//! which task may start next. Nothing in here runs anything.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Deserializer};
use tokio::sync::watch;

/// More than this in one list is a mistake, not a plan.
pub const MAX_TASKS: usize = 24;

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct DelegatedTask {
    #[serde(default)]
    pub role: Option<String>,
    pub task: String,
    /// Short name other tasks can wait for.
    #[serde(default)]
    pub id: Option<String>,
    /// `build` (its end) or `build:first-screen` (a part it announces while it goes on).
    #[serde(default, deserialize_with = "one_or_many")]
    pub after: Vec<String>,
    /// `now`: the lead hears about it as soon as it ends.
    #[serde(default)]
    pub report: Option<String>,
    /// Counted from the start of the task, not from waiting.
    #[serde(default)]
    pub max_minutes: Option<f64>,
}

impl DelegatedTask {
    pub fn name(&self) -> Option<&str> {
        self.id.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }

    pub fn reports_now(&self) -> bool {
        self.report.as_deref().is_some_and(|r| r.trim().eq_ignore_ascii_case("now"))
    }
}

fn one_or_many<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Option::<Either>::deserialize(d)? {
        None => Vec::new(),
        Some(Either::One(s)) => vec![s],
        Some(Either::Many(v)) => v,
    })
}

/// The tasks in the last ```` ```mu_delegate ```` block of a reply. No block: no tasks. A block that
/// can't be read is an error the lead gets back.
pub fn parse_mu_delegate_block(text: &str) -> Result<Vec<DelegatedTask>, String> {
    let marker = "```mu_delegate";
    let Some(start) = text.rfind(marker) else {
        return Ok(Vec::new());
    };
    let body = text[start + marker.len()..].trim_start();
    if body.is_empty() || body.starts_with("```") {
        return Ok(Vec::new());
    }
    // One JSON value, wherever it ends: a task's own text may hold a fence.
    let value = serde_json::Deserializer::from_str(body).into_iter::<serde_json::Value>().next();
    let tasks = match value {
        Some(Ok(v)) => tasks_from_json(v),
        Some(Err(e)) => Err(format!("it is not valid JSON ({e})")),
        None => Ok(Vec::new()),
    };
    // Prose that only mentions the block is not one.
    let own_line = text[..start].rsplit('\n').next().is_none_or(|before| before.trim().is_empty());
    match tasks {
        Err(_) if !own_line && !body.starts_with(['[', '{']) => Ok(Vec::new()),
        other => other,
    }
}

/// An array of tasks or a single one. Tasks without text are left out.
pub fn tasks_from_json(value: serde_json::Value) -> Result<Vec<DelegatedTask>, String> {
    let items = match value {
        serde_json::Value::Array(items) => items,
        single => vec![single],
    };
    let mut tasks = Vec::with_capacity(items.len());
    for (i, item) in items.into_iter().enumerate() {
        let task: DelegatedTask =
            serde_json::from_value(item).map_err(|e| format!("task {} can't be read ({e})", i + 1))?;
        if !task.task.trim().is_empty() {
            tasks.push(task);
        }
    }
    Ok(tasks)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dep {
    pub task: usize,
    pub part: Option<String>,
}

/// A checked list: who waits for what, and which parts others wait for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub names: Vec<String>,
    pub after: Vec<Vec<Dep>>,
    pub parts: Vec<Vec<String>>,
}

/// Checks a list. The error names everything that is wrong with it.
pub fn plan(tasks: &[DelegatedTask]) -> Result<Plan, String> {
    if tasks.len() > MAX_TASKS {
        return Err(format!("it has {} tasks, and one list can hold {MAX_TASKS}: send the rest later", tasks.len()));
    }
    let mut wrong: Vec<String> = Vec::new();
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for (i, t) in tasks.iter().enumerate() {
        let n = i + 1;
        if let Some(name) = t.name() {
            if name.contains(':') {
                wrong.push(format!("the id \"{name}\" has a \":\" in it, which separates a task from its part"));
            }
            if let Some(first) = by_name.insert(name, i) {
                by_name.insert(name, first);
                wrong.push(format!("the id \"{name}\" is used by tasks {} and {n}", first + 1));
            }
        }
        if let Some(r) = t.report.as_deref().map(str::trim)
            && !["", "now", "end"].iter().any(|ok| r.eq_ignore_ascii_case(ok))
        {
            wrong.push(format!("task {n} has \"report\": \"{r}\"; only \"now\" is possible"));
        }
        if let Some(m) = t.max_minutes
            && !(m > 0. && m <= 7. * 24. * 60.)
        {
            wrong.push(format!("task {n} has \"max_minutes\": {m}, which is not a usable time"));
        }
    }
    let mut out = Plan {
        names: tasks.iter().enumerate().map(|(i, t)| t.name().map_or_else(|| format!("task {}", i + 1), str::to_string)).collect(),
        after: vec![Vec::new(); tasks.len()],
        parts: vec![Vec::new(); tasks.len()],
    };
    for (i, t) in tasks.iter().enumerate() {
        for want in &t.after {
            let (name, part) = match want.split_once(':') {
                Some((name, part)) => (name.trim(), Some(part.trim().to_lowercase())),
                None => (want.trim(), None),
            };
            let Some(&task) = by_name.get(name) else {
                wrong.push(format!("{} waits for \"{name}\", and no task has that id", out.names[i]));
                continue;
            };
            if part.as_deref() == Some("") {
                wrong.push(format!("{} waits for \"{want}\", which names no part after the \":\"", out.names[i]));
                continue;
            }
            if let Some(p) = &part
                && !out.parts[task].contains(p)
            {
                out.parts[task].push(p.clone());
            }
            let dep = Dep { task, part };
            if !out.after[i].contains(&dep) {
                out.after[i].push(dep);
            }
        }
    }
    if let Some(circle) = circle(&out.after) {
        let names: Vec<String> = circle.iter().map(|&i| format!("\"{}\"", out.names[i])).collect();
        wrong.push(format!("these tasks wait for each other in a circle: {}", names.join(" waits for ")));
    }
    if wrong.is_empty() { Ok(out) } else { Err(wrong.join("; ")) }
}

/// One circle of tasks waiting for each other, its first task repeated at the end.
fn circle(after: &[Vec<Dep>]) -> Option<Vec<usize>> {
    fn walk(i: usize, after: &[Vec<Dep>], path: &mut Vec<usize>, clear: &mut HashSet<usize>) -> Option<Vec<usize>> {
        if let Some(at) = path.iter().position(|&p| p == i) {
            return Some(path[at..].iter().copied().chain([i]).collect());
        }
        if clear.contains(&i) {
            return None;
        }
        path.push(i);
        let found = after[i].iter().find_map(|d| walk(d.task, after, path, clear));
        path.pop();
        clear.insert(i);
        found
    }
    let mut clear = HashSet::new();
    (0..after.len()).find_map(|i| walk(i, after, &mut Vec::new(), &mut clear))
}

/// The part a line announces: `mu_ready: first-screen`, also as a list item, bold or in backticks.
pub fn announced_part(line: &str) -> Option<String> {
    let line = line.trim().trim_matches(['*', '`', '-', '>', '_', ' ']);
    let (key, part) = line.split_once(':')?;
    let part = part.trim().trim_matches(['*', '`', '"', ' ']).trim_end_matches('.');
    (key.trim().trim_matches(['*', '`']).eq_ignore_ascii_case("mu_ready") && !part.is_empty()).then(|| part.to_lowercase())
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Waiting,
    Running,
    Done,
    /// With what the tasks waiting for it are told ("`build` failed").
    Bad(String),
}

/// Where a list stands.
#[derive(Debug)]
pub struct Schedule {
    plan: Plan,
    state: Vec<State>,
    reached: HashSet<(usize, String)>,
}

impl Schedule {
    pub fn new(plan: Plan) -> Self {
        Self { state: vec![State::Waiting; plan.after.len()], reached: HashSet::new(), plan }
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    fn met(&self, d: &Dep) -> bool {
        self.state[d.task] == State::Done || d.part.as_ref().is_some_and(|p| self.reached.contains(&(d.task, p.clone())))
    }

    /// Starts the first task in the list that is ready and gets a worker from `take`.
    pub fn next_ready<T>(&mut self, mut take: impl FnMut(usize) -> Option<T>) -> Option<(usize, T)> {
        let (i, got) = (0..self.state.len())
            .filter(|&i| self.is_waiting(i) && self.plan.after[i].iter().all(|d| self.met(d)))
            .find_map(|i| take(i).map(|t| (i, t)))?;
        self.state[i] = State::Running;
        Some((i, got))
    }

    pub fn is_waiting(&self, i: usize) -> bool {
        self.state[i] == State::Waiting
    }

    pub fn all_over(&self) -> bool {
        self.state.iter().all(|s| matches!(s, State::Done | State::Bad(_)))
    }

    /// What a waiting task still waits for: `build`, `build (first-screen)`.
    pub fn waits_for(&self, i: usize) -> Option<String> {
        let left: Vec<String> = self.plan.after[i]
            .iter()
            .filter(|d| !self.met(d))
            .map(|d| match &d.part {
                Some(p) => format!("{} ({p})", self.plan.names[d.task]),
                None => self.plan.names[d.task].clone(),
            })
            .collect();
        (self.is_waiting(i) && !left.is_empty()).then(|| left.join(", "))
    }

    pub fn reach(&mut self, i: usize, part: &str) {
        self.reached.insert((i, part.to_string()));
    }

    /// Ends a task. `bad`: what became of it if it did not work out ("failed", "was stopped").
    /// Returns the tasks that now never start, each with the reason.
    pub fn end(&mut self, i: usize, bad: Option<&str>) -> Vec<(usize, String)> {
        self.state[i] = match bad {
            None => State::Done,
            Some(what) => State::Bad(format!("`{}` {what}", self.plan.names[i])),
        };
        let mut never = Vec::new();
        loop {
            let next = (0..self.state.len()).filter(|&j| self.is_waiting(j)).find_map(|j| {
                self.plan.after[j].iter().filter(|d| !self.met(d)).find_map(|d| match &self.state[d.task] {
                    State::Bad(why) => Some((j, why.clone())),
                    _ => None,
                })
            });
            let Some((j, why)) = next else { return never };
            self.state[j] = State::Bad(why.clone());
            never.push((j, why));
        }
    }
}

/// The workers of a session that are busy, so that lists running side by side share the limits.
#[derive(Debug)]
pub struct Slots {
    busy: Mutex<HashMap<String, usize>>,
    changed: watch::Sender<u64>,
}

impl Default for Slots {
    fn default() -> Self {
        Self { busy: Mutex::default(), changed: watch::channel(0).0 }
    }
}

/// One busy worker. Free again when dropped.
#[derive(Debug)]
pub struct Slot {
    slots: Arc<Slots>,
    role: String,
}

impl Slots {
    pub fn take(self: &Arc<Self>, role: &str, role_max: usize, all_max: usize) -> Option<Slot> {
        let mut busy = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        if busy.values().sum::<usize>() >= all_max.max(1) || busy.get(role).copied().unwrap_or(0) >= role_max.max(1) {
            return None;
        }
        *busy.entry(role.to_string()).or_default() += 1;
        Some(Slot { slots: Arc::clone(self), role: role.to_string() })
    }

    /// How many could start right now: in all, and of each role (`(name, its maximum)`).
    pub fn free(&self, roles: &[(&str, usize)], all_max: usize) -> (usize, Vec<usize>) {
        let busy = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        let all = all_max.max(1).saturating_sub(busy.values().sum());
        let of = |(role, max): &(&str, usize)| (*max).max(1).saturating_sub(busy.get(*role).copied().unwrap_or(0)).min(all);
        (all, roles.iter().map(of).collect())
    }

    /// Changes whenever a worker gets free.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(n) = self.slots.busy.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&self.role) {
            *n = n.saturating_sub(1);
        }
        self.slots.changed.send_modify(|n| *n += 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(json: &str) -> Result<Vec<DelegatedTask>, String> {
        parse_mu_delegate_block(&format!("On it.\n\n```mu_delegate\n{json}\n```"))
    }

    fn planned(json: &str) -> Result<Plan, String> {
        plan(&block(json).unwrap())
    }

    #[test]
    fn old_blocks_read_as_before() {
        let two = block(r#"[{"role":"A","task":"x"},{"task":"y"},{"task":"  "}]"#).unwrap();
        assert_eq!(two.len(), 2);
        assert_eq!((two[0].role.as_deref(), two[1].role.as_deref()), (Some("A"), None));
        assert!(two.iter().all(|t| t.id.is_none() && t.after.is_empty() && !t.reports_now() && t.max_minutes.is_none()));
        let p = plan(&two).unwrap();
        assert!(p.after.iter().all(Vec::is_empty) && p.parts.iter().all(Vec::is_empty));
        assert_eq!(block(r#"{"task":"single"}"#).unwrap()[0].task, "single");
        assert_eq!(parse_mu_delegate_block("no block").unwrap(), vec![]);
        assert_eq!(block("").unwrap(), vec![]);
        assert_eq!(block("[]").unwrap(), vec![]);
        assert_eq!(parse_mu_delegate_block("I use a ```mu_delegate``` block for that").unwrap(), vec![]);
        assert_eq!(parse_mu_delegate_block("end your reply with a ```mu_delegate block and stop").unwrap(), vec![]);
        // Never closed, and a fence inside the task's text.
        assert_eq!(parse_mu_delegate_block("```mu_delegate\n[{\"task\":\"x\"}]").unwrap().len(), 1);
        assert_eq!(block(r#"[{"task":"write ```js\n1\n``` there"}]"#).unwrap()[0].task, "write ```js\n1\n``` there");
    }

    #[test]
    fn new_fields_are_read() {
        let t = block(r#"[{"id":"build","task":"b"},{"id":"m","task":"c","after":["build:First-Screen"],"report":"now","max_minutes":1.5},{"task":"d","after":"build"}]"#).unwrap();
        assert!(t[1].reports_now() && t[1].max_minutes == Some(1.5));
        let p = plan(&t).unwrap();
        assert_eq!(p.parts, vec![vec!["first-screen".to_string()], vec![], vec![]]);
        assert_eq!(p.after[1], vec![Dep { task: 0, part: Some("first-screen".into()) }]);
        assert_eq!(p.after[2], vec![Dep { task: 0, part: None }]);
        assert_eq!(p.names, ["build", "m", "task 3"]);
    }

    #[test]
    fn a_broken_block_is_an_error_that_says_what_is_wrong() {
        assert!(block(r#"[{"task":"x"},]"#).unwrap_err().contains("not valid JSON"));
        assert!(block(r#"[{"role":"A"}]"#).unwrap_err().contains("task 1"));
        assert!(block("build it please").unwrap_err().contains("not valid JSON"));
        for (json, says) in [
            (r#"[{"id":"a","task":"x"},{"id":"a","task":"y"}]"#, "\"a\" is used by tasks 1 and 2"),
            (r#"[{"id":"a","task":"x","after":["b"]}]"#, "a waits for \"b\", and no task has that id"),
            (r#"[{"id":"a","task":"x","after":["a"]}]"#, "\"a\" waits for \"a\""),
            (r#"[{"id":"a","task":"x","after":["b"]},{"id":"b","task":"y","after":["c:part"]},{"id":"c","task":"z","after":["a"]}]"#, "\"a\" waits for \"b\" waits for \"c\" waits for \"a\""),
            (r#"[{"id":"a:b","task":"x"}]"#, "has a \":\""),
            (r#"[{"id":"a","task":"x"},{"task":"y","after":["a:"]}]"#, "names no part"),
            (r#"[{"task":"x","report":"later"}]"#, "only \"now\""),
            (r#"[{"task":"x","max_minutes":0}]"#, "not a usable time"),
        ] {
            let err = planned(json).unwrap_err();
            assert!(err.contains(says), "{json}: {err}");
        }
        // Everything wrong is said at once.
        let both = planned(r#"[{"id":"a","task":"x","after":["zz"]},{"id":"a","task":"y"}]"#).unwrap_err();
        assert!(both.contains("zz") && both.contains("used by tasks"));
        let many = vec![DelegatedTask { task: "x".into(), ..Default::default() }; MAX_TASKS + 1];
        assert!(plan(&many).unwrap_err().contains("25 tasks"));
        assert!(plan(&many[1..]).is_ok());
    }

    #[test]
    fn only_a_line_of_its_own_announces_a_part() {
        for line in ["mu_ready: first-screen", "  `mu_ready: First-Screen`", "**mu_ready: first-screen**", "- mu_ready:first-screen."] {
            assert_eq!(announced_part(line).as_deref(), Some("first-screen"), "{line}");
        }
        for line in ["I will write mu_ready: first-screen later", "mu_ready:", "ready: first-screen", "mu_ready first-screen"] {
            assert_eq!(announced_part(line), None, "{line}");
        }
    }

    fn names(never: Vec<(usize, String)>) -> Vec<usize> {
        never.into_iter().map(|(i, _)| i).collect()
    }

    #[test]
    fn a_failure_reaches_only_the_tasks_that_wait_for_it() {
        let p = planned(r#"[{"id":"a","task":"x"},{"id":"b","task":"x","after":["a"]},{"id":"c","task":"x","after":["b"]},{"id":"d","task":"x"},{"id":"e","task":"x","after":["a:part"]}]"#).unwrap();
        let mut s = Schedule::new(p.clone());
        assert_eq!(s.next_ready(|_| Some(())), Some((0, ())));
        assert_eq!(s.next_ready(|_| Some(())), Some((3, ())));
        assert_eq!(s.next_ready(|_| Some(())), None);
        assert_eq!((s.waits_for(1), s.waits_for(4)), (Some("a".into()), Some("a (part)".into())));
        let never = s.end(0, Some("failed"));
        assert!(never.iter().all(|(_, why)| why == "`a` failed"));
        assert_eq!(names(never), [1, 2, 4]);
        assert!(!s.all_over());
        assert!(s.end(3, None).is_empty() && s.all_over());

        // A part that was reached stays reached.
        let mut s = Schedule::new(p);
        s.next_ready(|_| Some(()));
        s.reach(0, "part");
        assert_eq!(names(s.end(0, Some("was stopped"))), [1, 2]);
        assert_eq!(s.next_ready(|i| (i == 4).then_some(())), Some((4, ())));
    }

    #[test]
    fn limits_count_per_role_and_in_all() {
        let slots = Arc::new(Slots::default());
        let a = slots.take("a", 1, 3).unwrap();
        assert!(slots.take("a", 1, 3).is_none(), "the role's own limit");
        let _b = (slots.take("b", 5, 3).unwrap(), slots.take("b", 5, 3).unwrap());
        assert_eq!(slots.free(&[("a", 2), ("c", 1)], 4), (1, vec![1, 1]));
        assert_eq!(slots.free(&[("b", 5)], 3), (0, vec![0]));
        assert!(slots.take("c", 5, 3).is_none(), "the limit for all");
        let seen = slots.watch();
        drop(a);
        assert!(seen.has_changed().unwrap());
        assert!(slots.take("a", 1, 3).is_some());
    }
}
