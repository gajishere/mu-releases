use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

use crate::config::MuConfig;

fn default_created_at() -> DateTime<Local> {
    Local::now()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationJob {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub working_dir: String,
    pub interval_mins: u64,
    pub enabled: bool,
    /// Runs in Research mode, straight to the researchers: nobody is there to approve a plan.
    #[serde(default)]
    pub research: bool,
    #[serde(default = "default_created_at")]
    pub created_at: DateTime<Local>,
    #[serde(default)]
    pub last_run: Option<DateTime<Local>>,
    #[serde(default)]
    pub last_status: String,
}

impl AutomationJob {
    pub fn new(name: String, prompt: String, working_dir: String, interval_mins: u64) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name,
            prompt,
            working_dir,
            interval_mins: interval_mins.max(1),
            enabled: true,
            research: false,
            created_at: Local::now(),
            last_run: None,
            last_status: "Scheduled".into(),
        }
    }

    pub fn is_due(&self, now: DateTime<Local>) -> bool {
        if !self.enabled {
            return false;
        }
        let anchor = self.last_run.unwrap_or(self.created_at);
        let elapsed = now.signed_duration_since(anchor).num_minutes();
        elapsed >= self.interval_mins.max(1) as i64
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AutomationsStore {
    #[serde(default)]
    jobs: Vec<AutomationJob>,
}

/// Minutes in `30`, `30m`, `6h`, `1d` or `2w`. None for anything else: a guess would run at the wrong time.
pub fn parse_interval(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_lowercase();
    let digits = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let unit = match t[digits..].trim() {
        "" | "m" | "min" => 1,
        "h" => 60,
        "d" => 24 * 60,
        "w" => 7 * 24 * 60,
        _ => return None,
    };
    // Up to a year: more would overflow the scheduler's clock before it ever ran.
    t[..digits].parse::<u64>().ok()?.checked_mul(unit).filter(|m| (1..=366 * 24 * 60).contains(m))
}

/// `6h` for 360 minutes: the largest unit that says it exactly.
pub fn interval_text(mins: u64) -> String {
    for (unit, name) in [(7 * 24 * 60, "w"), (24 * 60, "d"), (60, "h")] {
        if mins >= unit && mins.is_multiple_of(unit) {
            return format!("{}{name}", mins / unit);
        }
    }
    format!("{mins}m")
}

pub fn automations_path() -> PathBuf {
    MuConfig::config_dir().join("automations.toml")
}

pub fn load_automations() -> Vec<AutomationJob> {
    load_automations_from(&automations_path())
}

/// A missing file is simply "no jobs"; an unreadable or corrupt one is backed up before defaults are used.
fn load_automations_from(path: &std::path::Path) -> Vec<AutomationJob> {
    let mut jobs = crate::storage::read_toml_or_backup::<AutomationsStore>(path)
        .map(|s| s.jobs)
        .unwrap_or_default();
    for job in &mut jobs {
        job.interval_mins = job.interval_mins.max(1);
    }
    jobs
}

pub fn save_automations(jobs: &[AutomationJob]) -> anyhow::Result<()> {
    let path = automations_path();
    let raw = toml::to_string_pretty(&AutomationsStore {
        jobs: jobs.to_vec(),
    })?;
    crate::storage::atomic_write(&path, raw)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_logic_respects_enabled_and_interval() {
        let mut job = AutomationJob::new("Test".into(), "Run cargo test".into(), ".".into(), 15);
        let now = Local::now();
        assert!(!job.is_due(now));
        // Fires automatically after interval_mins even if never run before
        assert!(job.is_due(now + chrono::Duration::minutes(16)));
        job.last_run = Some(now - chrono::Duration::minutes(20));
        assert!(job.is_due(now));
        job.enabled = false;
        assert!(!job.is_due(now));
    }

    #[test]
    fn intervals_are_read_and_shown_in_the_largest_unit() {
        for (text, mins, shown) in [("30", 30, "30m"), (" 90 min", 90, "90m"), ("6H", 360, "6h"), ("1440", 1440, "1d"), ("2w", 20160, "2w")] {
            assert_eq!(parse_interval(text), Some(mins), "{text}");
            assert_eq!(interval_text(mins), shown);
            assert_eq!(parse_interval(shown), Some(mins));
        }
        for bad in ["", "0", "h", "6 hours a day", "-5", "1.5h", "99999999999999999999", "9999999999999999999w", "60w"] {
            assert_eq!(parse_interval(bad), None, "{bad}");
        }
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mu-sched-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn corrupt_automations_file_is_backed_up_before_defaults() {
        let dir = temp_dir();
        let path = dir.join("automations.toml");
        std::fs::write(&path, "jobs = [ this is not toml").unwrap();

        assert!(load_automations_from(&path).is_empty());

        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read_to_string(backups[0].path()).unwrap(),
            "jobs = [ this is not toml"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_automations_file_is_empty_without_backup() {
        let dir = temp_dir();
        assert!(load_automations_from(&dir.join("automations.toml")).is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_or_jobless_automations_file_is_empty_without_backup() {
        for content in ["", "# just a comment\n", "unrelated = 1\n"] {
            let dir = temp_dir();
            let path = dir.join("automations.toml");
            std::fs::write(&path, content).unwrap();
            assert!(load_automations_from(&path).is_empty(), "{content:?}");
            let backups = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
                .count();
            assert_eq!(backups, 0, "{content:?} must not be treated as corrupt");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn zero_interval_is_clamped_on_load_and_in_is_due() {
        let dir = temp_dir();
        let path = dir.join("automations.toml");
        std::fs::write(
            &path,
            "[[jobs]]\nid = \"a\"\nname = \"n\"\nprompt = \"p\"\nworking_dir = \".\"\ninterval_mins = 0\nenabled = true\n",
        )
        .unwrap();
        let jobs = load_automations_from(&path);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].interval_mins, 1);

        let mut job = jobs[0].clone();
        job.interval_mins = 0;
        let now = Local::now();
        job.last_run = Some(now);
        assert!(!job.is_due(now), "interval 0 must not fire every tick");
        assert!(job.is_due(now + chrono::Duration::minutes(1)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
