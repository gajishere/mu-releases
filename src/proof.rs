//! Checks finished work by running the project's own tests, so "done" rests on what really ran and
//! not on what an agent says.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::BufReader;
use tokio::sync::watch;

/// A check that takes longer than this hangs or waits for something.
const TIME_LIMIT: Duration = Duration::from_secs(30 * 60);
/// Output lines kept in memory.
const KEEP_LINES: usize = 400;
/// Output lines handed to the agent.
const TAIL_LINES: usize = 60;
/// Output lines shown.
const SHOW_LINES: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub passed: bool,
    /// "1161 tests passed", or the last thing it said.
    pub headline: String,
    pub tail: Vec<String>,
}

/// The project's own check and the folder it runs in: `dir`, or a folder above it in the same project.
pub fn find_command(dir: &Path) -> Option<(PathBuf, String)> {
    for d in dir.ancestors() {
        if let Some(cmd) = command_in(d) {
            return Some((d.to_path_buf(), cmd));
        }
        if d.join(".git").exists() {
            break;
        }
    }
    None
}

fn command_in(dir: &Path) -> Option<String> {
    let has = |name: &str| dir.join(name).is_file();
    if let Ok(text) = std::fs::read_to_string(dir.join("package.json"))
        && let Ok(pkg) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
    {
        let script = |n: &str| pkg["scripts"][n].as_str().is_some_and(|s| !s.trim().is_empty() && !s.contains("no test specified"));
        if let Some(name) = ["test", "typecheck", "check", "lint", "build"].into_iter().find(|n| script(n)) {
            let runner = if has("pnpm-lock.yaml") {
                "pnpm"
            } else if has("yarn.lock") {
                "yarn"
            } else if has("bun.lock") || has("bun.lockb") {
                "bun"
            } else {
                "npm"
            };
            return Some(format!("{runner} run {name}"));
        }
    }
    if has("Cargo.toml") {
        return Some("cargo test".into());
    }
    if has("go.mod") {
        return Some("go test ./...".into());
    }
    if has("pytest.ini") || has("conftest.py") || (has("pyproject.toml") && dir.join("tests").is_dir()) {
        return Some("python -m pytest -q".into());
    }
    if has("gradlew.bat") && cfg!(windows) {
        return Some("gradlew.bat test".into());
    }
    let dotnet = std::fs::read_dir(dir).ok()?.flatten().any(|e| {
        e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| ["sln", "slnx", "csproj"].contains(&x.to_ascii_lowercase().as_str()))
    });
    dotnet.then(|| "dotnet test".into())
}

/// Tells whether the changes are still the ones that were checked.
pub fn fingerprint(diffs: &[crate::model::FileDiff]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    for d in diffs {
        d.path.hash(&mut h);
        for l in &d.lines {
            (l.kind as u8, &l.text).hash(&mut h);
        }
    }
    h.finish()
}

/// Runs `command` in `dir` to its end. `Err` when it could not run, was stopped or took too long.
pub async fn run(dir: &Path, command: &str, mut cancel: watch::Receiver<bool>) -> Result<Outcome, String> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = crate::backend::build_cli_command("cmd");
        // `/S` keeps everything between the outer quotes as it is.
        c.args(["/D", "/S", "/C"]).raw_arg(format!("\"({command}) 2>&1\""));
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = crate::backend::build_cli_command("sh");
        c.arg("-c").arg(format!("({command}) 2>&1"));
        c
    };
    // `CI` makes test tools run once instead of watching for changes.
    cmd.current_dir(dir).env("CI", "true").env("NO_COLOR", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("It could not start: {e}"))?;
    let out = child.stdout.take().ok_or("It could not start")?;
    let lines = Arc::new(Mutex::new(VecDeque::new()));
    let sink = lines.clone();
    let mut reader = tokio::spawn(async move {
        let mut r = crate::backend::LossyLines::new(BufReader::new(out));
        while let Ok(Some(l)) = r.next_line().await {
            let l = crate::pty::strip_ansi_codes(&l).trim_end().to_string();
            if !l.trim().is_empty() {
                let mut q = sink.lock().unwrap_or_else(|e| e.into_inner());
                if q.len() == KEEP_LINES {
                    q.pop_front();
                }
                q.push_back(l);
            }
        }
    });
    let ended = tokio::select! {
        s = child.wait() => s.map_err(|e| e.to_string()),
        _ = tokio::time::sleep(TIME_LIMIT) => Err(format!("It was stopped after {} minutes", TIME_LIMIT.as_secs() / 60)),
        _ = cancel.changed() => Err("Stopped".into()),
    };
    if ended.is_err() {
        crate::backend::kill_process_tree(&mut child).await;
    }
    // Something it left running can keep the output open.
    if tokio::time::timeout(Duration::from_secs(2), &mut reader).await.is_err() {
        reader.abort();
    }
    let status = ended?;
    let lines: Vec<String> = lines.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect();
    Ok(outcome(status.success(), &lines))
}

impl Outcome {
    /// The last lines that say something: no call stacks, no lone brackets.
    pub fn shown(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .tail
            .iter()
            .rev()
            .map(|l| l.trim())
            // Call stacks, and what node adds to every failed comparison.
            .filter(|l| !["at ", "generatedMessage:", "code:", "operator:", "diff:"].iter().any(|n| l.starts_with(n)))
            .filter(|l| l.chars().filter(|c| c.is_alphanumeric()).count() > 2)
            .take(SHOW_LINES)
            .collect();
        v.reverse();
        v
    }
}

fn outcome(passed: bool, lines: &[String]) -> Outcome {
    let word = if passed { "passed" } else { "failed" };
    let headline = match tests_counted(lines, word) {
        Some(0) if passed => "It ran no tests".to_string(),
        Some(1) => format!("1 test {word}"),
        Some(n) if n > 1 => format!("{n} tests {word}"),
        _ if passed => "It finished without errors".to_string(),
        _ => lines
            .iter()
            .rev()
            .find(|l| {
                let l = l.to_ascii_lowercase();
                l.contains("failed") || l.contains("error")
            })
            .map(|l| l.trim().chars().take(140).collect())
            .unwrap_or_else(|| "It ended with an error".to_string()),
    };
    Outcome { passed, headline, tail: lines[lines.len().saturating_sub(TAIL_LINES)..].to_vec() }
}

/// How many tests "passed" or "failed", when the tool says so: the number before that word (cargo,
/// pytest, Jest, Vitest, Playwright), after "Passed:" (dotnet) or after "# pass" (node).
fn tests_counted(lines: &[String], word: &str) -> Option<usize> {
    let (before, dotnet, node) = (format!(" {word}"), if word == "passed" { "Passed:" } else { "Failed:" }, &word[..4]);
    let num = |s: &str| s.trim_matches(|c: char| !c.is_ascii_digit()).replace(',', "").parse::<usize>().ok();
    let count = |l: &str| -> Option<usize> {
        if let Some(rest) = l.trim().strip_prefix(['#', '\u{2139}']).and_then(|r| r.trim_start().strip_prefix(node)?.strip_prefix(' ')) {
            return num(rest);
        }
        if let Some((_, rest)) = l.split_once(dotnet) {
            return num(rest.trim_start().split([',', ' ']).next()?);
        }
        num(l.split_once(&before)?.0.split_whitespace().last()?)
    };
    // cargo and dotnet print one line per part; the others print one total, Jest and Vitest after a line about files.
    let parts: Vec<usize> = lines.iter().filter(|l| l.starts_with("test result:") || l.contains(dotnet)).filter_map(|l| count(l)).collect();
    if !parts.is_empty() {
        return Some(parts.iter().sum());
    }
    lines.iter().rev().find_map(|l| count(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(files: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mu-proof-{}", uuid::Uuid::new_v4()));
        for (name, text) in files {
            let f = d.join(name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        d
    }

    #[test]
    fn finds_the_projects_own_check() {
        let empty = r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1","build":"vite build"}}"#;
        let d = dir(&[
            (".git/HEAD", ""),
            ("Cargo.toml", ""),
            ("src/deep/a.rs", ""),
            ("web/package.json", r#"{"scripts":{"test":"vitest"}}"#),
            ("web/pnpm-lock.yaml", ""),
            ("site/package.json", empty),
        ]);
        assert_eq!(find_command(&d.join("src/deep")), Some((d.clone(), "cargo test".into())));
        assert_eq!(find_command(&d.join("web")).unwrap().1, "pnpm run test");
        assert_eq!(find_command(&d.join("site")).unwrap().1, "npm run build");
        let none = dir(&[(".git/HEAD", ""), ("notes.md", "")]);
        assert_eq!(find_command(&none), None);
        for d in [d, none] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn counts_what_passed() {
        let count = |t: &str, word: &str| tests_counted(&t.lines().map(str::to_string).collect::<Vec<_>>(), word);
        let n = |t: &str| count(t, "passed");
        let bad = |t: &str| count(t, "failed");
        assert_eq!(bad("\u{2139} pass 1\n\u{2139} fail 2\nAssertionError: 1 == 2"), Some(2));
        assert_eq!(bad("test result: FAILED. 3 passed; 1 failed; 0 ignored\nerror: test failed, to rerun pass `--lib`"), Some(1));
        assert_eq!(bad("Failed!  - Failed:     2, Passed:     7, Total: 9"), Some(2));
        assert_eq!(outcome(false, &["src/a.ts(1,2): error TS1".into(), "bye".into()]).headline, "src/a.ts(1,2): error TS1");
        assert_eq!(n("test result: ok. 1161 passed; 0 failed; 8 ignored\ntest result: ok. 4 passed; 0 failed"), Some(1165));
        assert_eq!(n("Test Suites: 2 passed, 2 total\nTests:       5 passed, 5 total\nTime: 1 s"), Some(5));
        assert_eq!(n(" Test Files  2 passed (2)\n      Tests  9 passed (9)\n   Duration  1s"), Some(9));
        assert_eq!(n("===== 12 passed, 1 warning in 0.5s ====="), Some(12));
        assert_eq!(n("Passed!  - Failed:     0, Passed:     7, Skipped: 0, Total: 7"), Some(7));
        assert_eq!(n("# tests 3\n# pass 3\n# fail 0"), Some(3));
        assert_eq!(n("built in 2s"), None);
        assert_eq!(outcome(true, &["test result: ok. 0 passed; 0 failed".into()]).headline, "It ran no tests");
        let bad = outcome(false, &["1 failed, 3 passed".into(), "    at run (a.js:1)".into(), "  diff: 'simple'".into(), "  }".into(), "bye".into()]);
        assert_eq!((bad.headline.as_str(), bad.shown()), ("1 test failed", vec!["1 failed, 3 passed", "bye"]));
    }

    #[tokio::test]
    async fn runs_a_command_and_can_be_stopped() {
        let d = std::env::temp_dir();
        let (tx, rx) = watch::channel(false);
        let ok = run(&d, "echo \"a b\" && echo 3 passed", rx.clone()).await.unwrap();
        assert!(ok.passed && ok.headline == "3 tests passed" && ok.tail[0].contains("a b"), "{ok:?}");
        assert!(!run(&d, "echo it failed && exit 3", rx.clone()).await.unwrap().passed);
        let slow = if cfg!(windows) { "ping -n 30 127.0.0.1" } else { "sleep 30" };
        let t = std::time::Instant::now();
        let stop = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let _ = tx.send(true);
        };
        let (r, _) = tokio::join!(run(&d, slow, rx), stop);
        assert_eq!(r, Err("Stopped".into()));
        assert!(t.elapsed() < Duration::from_secs(15));
    }
}
