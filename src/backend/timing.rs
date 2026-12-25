//! Stage latency formatting and best-effort `timings.log` writer.
//!
//! Nothing here ever includes prompt text: only ids, role labels, model names and durations.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{PoolState, PreTurnTiming, StageTiming};

/// Serialises appends so concurrent stages cannot interleave or double-rotate the log.
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn secs(ms: u64) -> String {
    format!("{:.1}s", ms as f64 / 1000.0)
}

/// Compact one-stage summary for the UI, e.g. `start 1.4s · first text 3.2s · total 41.2s · warm`.
/// Fields that were never observed are omitted.
pub fn format_stage_timing(t: &StageTiming) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(ms) = t.spawned_ms {
        parts.push(format!("start {}", secs(ms)));
    }
    if let Some(ms) = t.first_text_ms {
        parts.push(format!("first text {}", secs(ms)));
    }
    parts.push(format!("total {}", secs(t.total_ms)));
    match t.pool {
        PoolState::NotPooled => {}
        PoolState::Warm => parts.push("warm".to_string()),
        PoolState::Cold => match t.handshake_ms {
            Some(ms) => parts.push(format!("cold (handshake {})", secs(ms))),
            None => parts.push("cold".to_string()),
        },
    }
    parts.join(" \u{b7} ")
}

/// One-line per-run summary: `timing · git 0.9s · Lead: … | Worker #1: …`.
pub fn format_run_timing_line(
    pre: Option<&PreTurnTiming>,
    rows: &[(String, StageTiming)],
) -> String {
    let mut line = String::from("timing");
    if let Some(p) = pre {
        line.push_str(&format!(" \u{b7} git {}", secs(p.wall_ms)));
    }
    if !rows.is_empty() {
        let stages: Vec<String> = rows
            .iter()
            .map(|(label, t)| format!("{}: {}", label, format_stage_timing(t)))
            .collect();
        line.push_str(" \u{b7} ");
        line.push_str(&stages.join(" | "));
    }
    line
}

fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Single-line and with `"` replaced, so a role/model name cannot close the quoted field.
fn quote_safe(s: &str) -> String {
    one_line(s).replace('"', "'")
}

/// `timings.log` record (no prompt content). Session id is truncated to 8 chars.
pub fn format_log_line(session_id: &str, label: &str, model: &str, t: &StageTiming) -> String {
    let sid: String = session_id.chars().take(8).collect();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut line = format!(
        "ts={} session={} stage=\"{}\" model=\"{}\"",
        ts,
        sid,
        quote_safe(label),
        quote_safe(model)
    );
    let mut push = |name: &str, v: Option<u64>| {
        if let Some(ms) = v {
            line.push_str(&format!(" {name}={ms}"));
        }
    };
    push("spawn_ms", t.spawned_ms);
    push("first_line_ms", t.first_line_ms);
    push("first_text_ms", t.first_text_ms);
    line.push_str(&format!(" total_ms={}", t.total_ms));
    line.push_str(match t.pool {
        PoolState::NotPooled => " pool=none",
        PoolState::Warm => " pool=warm",
        PoolState::Cold => " pool=cold",
    });
    let mut push = |name: &str, v: Option<u64>| {
        if let Some(ms) = v {
            line.push_str(&format!(" {name}={ms}"));
        }
    };
    push("handshake_ms", t.handshake_ms);
    push("cli_ms", t.cli_duration_ms);
    push("cli_api_ms", t.cli_api_ms);
    line
}

fn rotated_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".1");
    path.with_file_name(name)
}

/// Appends `line` (plus newline) to `path`, rotating to `<name>.1` once the file reaches
/// `cap_bytes`. Serialised by a global lock.
pub fn append_line_to(path: &Path, line: &str, cap_bytes: u64) -> io::Result<()> {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut truncate = false;
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= cap_bytes {
            let rotated = rotated_path(path);
            let mut ok = std::fs::rename(path, &rotated).is_ok();
            if !ok {
                // Some platforms refuse to rename over an existing file: clear `.1`, retry.
                let _ = std::fs::remove_file(&rotated);
                ok = std::fs::rename(path, &rotated).is_ok();
            }
            // Rotation failed (e.g. file held open elsewhere): reset the live file so it
            // cannot grow without bound.
            truncate = !ok;
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true);
    if truncate {
        opts.write(true).truncate(true);
    } else {
        opts.append(true);
    }
    // Best effort: a failed write must never surface to the caller.
    if let Ok(mut f) = opts.open(path) {
        let _ = f.write_all(line.as_bytes());
        let _ = f.write_all(b"\n");
    }
    Ok(())
}

/// Best-effort write to `<config dir>/timings.log` (~512 KiB cap). Never blocks the caller,
/// never panics, errors are ignored. No-op under `cfg(test)`.
pub fn log_timing_line(line: String) {
    #[cfg(test)]
    {
        let _ = line;
    }
    #[cfg(not(test))]
    {
        const CAP_BYTES: u64 = 512 * 1024;
        let work = move || {
            let path = crate::config::MuConfig::config_dir().join("timings.log");
            let _ = append_line_to(&path, &line, CAP_BYTES);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                drop(handle.spawn_blocking(work));
            }
            Err(_) => {
                let _ = std::thread::Builder::new()
                    .name("mu-timing-log".into())
                    .spawn(work);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::StageClock;
    use std::time::{Duration, Instant};

    #[test]
    fn stage_format_omits_none_fields() {
        let t = StageTiming {
            total_ms: 41_200,
            ..Default::default()
        };
        assert_eq!(format_stage_timing(&t), "total 41.2s");
    }

    #[test]
    fn stage_format_warm_and_cold() {
        let warm = StageTiming {
            spawned_ms: Some(1_400),
            first_text_ms: Some(3_200),
            total_ms: 41_200,
            pool: PoolState::Warm,
            ..Default::default()
        };
        assert_eq!(
            format_stage_timing(&warm),
            "start 1.4s \u{b7} first text 3.2s \u{b7} total 41.2s \u{b7} warm"
        );
        let cold = StageTiming {
            total_ms: 5_000,
            pool: PoolState::Cold,
            handshake_ms: Some(2_300),
            ..Default::default()
        };
        assert_eq!(
            format_stage_timing(&cold),
            "total 5.0s \u{b7} cold (handshake 2.3s)"
        );
        let cold_nohs = StageTiming {
            pool: PoolState::Cold,
            ..Default::default()
        };
        assert_eq!(format_stage_timing(&cold_nohs), "total 0.0s \u{b7} cold");
    }

    #[test]
    fn run_line_joins_pre_and_rows() {
        let pre = PreTurnTiming {
            fingerprint_ms: Some(100),
            checkpoint_ms: Some(800),
            wall_ms: 900,
        };
        let rows = vec![
            (
                "Lead".to_string(),
                StageTiming {
                    total_ms: 2_000,
                    ..Default::default()
                },
            ),
            (
                "Worker #1".to_string(),
                StageTiming {
                    total_ms: 3_000,
                    ..Default::default()
                },
            ),
        ];
        assert_eq!(
            format_run_timing_line(Some(&pre), &rows),
            "timing \u{b7} git 0.9s \u{b7} Lead: total 2.0s | Worker #1: total 3.0s"
        );
        assert_eq!(format_run_timing_line(None, &[]), "timing");
    }

    #[test]
    fn log_line_has_cli_fields_and_no_newlines() {
        let t = StageTiming {
            spawned_ms: Some(12),
            first_line_ms: Some(300),
            first_text_ms: Some(400),
            total_ms: 5_000,
            pool: PoolState::Cold,
            handshake_ms: Some(250),
            cli_duration_ms: Some(4_800),
            cli_api_ms: Some(4_500),
        };
        let line = format_log_line("abcdef0123456789", "Le\nad", "opus", &t);
        assert!(!line.contains('\n'));
        assert!(line.contains("session=abcdef01 "));
        assert!(!line.contains("abcdef012"));
        for needle in [
            "spawn_ms=12",
            "first_line_ms=300",
            "first_text_ms=400",
            "total_ms=5000",
            "pool=cold",
            "handshake_ms=250",
            "cli_ms=4800",
            "cli_api_ms=4500",
            "stage=\"Le ad\"",
            "model=\"opus\"",
        ] {
            assert!(line.contains(needle), "missing {needle} in {line}");
        }
        let bare = format_log_line("s", "Lead", "m", &StageTiming::default());
        assert!(!bare.contains("spawn_ms") && !bare.contains("cli_ms"));
        assert!(bare.contains("pool=none"));
    }

    #[test]
    fn clock_uses_synthetic_instants_and_first_mark_wins() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut c = StageClock::new_at(t0);
        c.mark_spawned_at(at(10));
        c.mark_spawned_at(at(99));
        c.mark_line_at(at(30));
        c.mark_line_at(at(31));
        c.mark_text_at(at(50));
        c.mark_text_at(at(60));
        let t = c.finish_at(at(200), PoolState::Warm, Some(7), (Some(150), Some(120)));
        assert_eq!(t.spawned_ms, Some(10));
        assert_eq!(t.first_line_ms, Some(30));
        assert_eq!(t.first_text_ms, Some(50));
        assert_eq!(t.total_ms, 200);
        assert_eq!(t.pool, PoolState::Warm);
        assert_eq!(t.handshake_ms, Some(7));
        assert_eq!(t.cli_duration_ms, Some(150));
        assert_eq!(t.cli_api_ms, Some(120));
        let empty = StageClock::new_at(t0).finish_at(at(5), PoolState::NotPooled, None, (None, None));
        assert_eq!(empty.spawned_ms, None);
        assert_eq!(empty.first_text_ms, None);
        assert_eq!(empty.total_ms, 5);
    }

    #[test]
    fn append_rotates_at_cap() {
        let dir = std::env::temp_dir().join(format!(
            "mu-timing-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("timings.log");
        // Each record is 10 bytes + newline = 11; cap 25 rotates on the 4th write.
        for i in 0..3 {
            append_line_to(&path, &format!("line-{:05}", i), 25).unwrap();
        }
        assert!(!rotated_path(&path).exists());
        append_line_to(&path, "line-00003", 25).unwrap();
        let rotated = std::fs::read_to_string(rotated_path(&path)).unwrap();
        assert_eq!(rotated.lines().count(), 3);
        let current = std::fs::read_to_string(&path).unwrap();
        assert_eq!(current, "line-00003\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_rotation_truncates_instead_of_growing() {
        let dir = std::env::temp_dir().join(format!(
            "mu-timing-rotfail-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("timings.log");
        // A non-empty directory at `<name>.1` makes both remove_file and rename fail.
        let blocker = rotated_path(&path);
        std::fs::create_dir_all(&blocker).unwrap();
        std::fs::write(blocker.join("keep"), b"x").unwrap();
        for i in 0..10 {
            append_line_to(&path, &format!("line-{:05}", i), 25).unwrap();
        }
        let len = std::fs::metadata(&path).unwrap().len();
        assert!(len <= 25 + 11, "log must stay bounded, was {len}");
        assert!(std::fs::read_to_string(&path).unwrap().ends_with("line-00009\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_line_cannot_forge_fields_via_quotes() {
        let t = StageTiming { total_ms: 5, ..Default::default() };
        let line = format_log_line("abcdef123456", "evil\" model=\"x", "m\"\n", &t);
        assert!(!line.contains('\n'));
        assert_eq!(line.matches('"').count(), 4);
        assert!(line.contains("stage=\"evil' model='x\""));
    }

    #[test]
    fn log_timing_line_is_noop_in_tests() {
        log_timing_line("should not be written".to_string());
    }
}
