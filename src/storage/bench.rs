use super::tests::save_sessions_delta_to;
use super::*;
use crate::model::{
    AgentNode, AgentRoleKind, EffortLevel, FlightEntry, ModelSpec, Session, SessionStatus,
    TokenUsage, ToolCallEntry,
};
use std::time::{Duration, Instant};

fn bench_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mu-bench-{tag}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Deterministic synthetic session with `num_entries` realistic entries
/// (Prompts, AgentTurns with markdown code blocks & tool calls, and SystemNotes).
pub(super) fn make_synthetic_session(title: &str, num_entries: usize) -> Session {
    let mut s = Session::new_blank(
        "C:/workspace/mu".into(),
        "main".into(),
        AgentNode::default_chain(),
        1,
    );
    s.title = title.into();
    s.entries = Vec::with_capacity(num_entries);
    let base_ts = chrono::Local::now();
    let models = [
        ModelSpec::opus_5_5(),
        ModelSpec::sonnet(),
        ModelSpec::gpt_6_2_sol(),
    ];

    for i in 0..num_entries {
        match i % 20 {
            19 => {
                s.entries.push(FlightEntry::SystemNote {
                    text: format!("Checkpoint #{i} recorded on branch main (clean working tree)."),
                    is_error: false,
                });
            }
            n if n % 2 == 0 => {
                s.entries.push(FlightEntry::Prompt {
                    id: format!("p-{i}"),
                    text: format!(
                        "Investigate storage throughput on turn {i} and verify round-trip safety with \"quotes\" and\nnewlines."
                    ),
                    timestamp: base_ts,
                    checkpoint: Some(format!("{:08x}", i.wrapping_mul(2654435761))),
                    badge: None,
                });
            }
            _ => {
                let model = models[(i / 2) % models.len()].clone();
                let tools = if i % 4 == 1 {
                    vec![ToolCallEntry {
                        id: format!("tc-{i}"),
                        verb: "Edit".into(),
                        target: format!("src/module_{}.rs", i % 16),
                        added: 4,
                        removed: 2,
                        lines: vec![
                            format!("@@ -{},2 +{},4 @@", i + 10, i + 10),
                            "-    let old = slow_path(&buf);".into(),
                            "+    let fast = streaming_path(&buf)?;".into(),
                            "+    verify_invariant(&fast);".into(),
                        ],
                        expanded: false,
                    }]
                } else {
                    Vec::new()
                };
                s.entries.push(FlightEntry::AgentTurn {
                    id: format!("t-{i}"),
                    role: "Lead".into(),
                    kind: AgentRoleKind::Lead,
                    model,
                    effort: EffortLevel::High,
                    ultracode: false,
                    worker_badge: if i % 6 == 3 {
                        Some("Worker 1".into())
                    } else {
                        None
                    },
                    body: format!(
                        "Turn {i}: profiled persistence path and verified atomicity.\n\n```rust\nfn step_{i}(buf: &[u8]) -> usize {{\n    buf.len().saturating_add({i})\n}}\n```\n\nAll invariants hold for entry {i}."
                    ),
                    duration_label: "1.8s".into(),
                    tokens: TokenUsage {
                        input_tokens: 4200 + (i as u64 % 500),
                        output_tokens: 310 + (i as u64 % 100),
                        cache_read_tokens: 3500,
                    },
                    tokens_per_sec: Some(46.5),
                    tools,
                    streaming: false,
                    thinking: false,
                    thinking_ms: 420,
                    thinking_started_at: None,
                    thought_text: format!(
                        "Checking invariants for turn {i}: compatibility, atomicity, and downgrade safety."
                    ),
                    details_expanded: false,
                    parsed_segments: Vec::new(),
                    parsed_body_len: 0,
                });
            }
        }
    }
    s
}

// ---- Faithful reference implementations of pre-optimization storage paths ----

type LegacyCache = Mutex<BTreeMap<String, Arc<str>>>;

fn legacy_serialize_each(sessions: &[Session]) -> Result<Vec<(String, Arc<str>)>> {
    sessions
        .iter()
        .map(|s| Ok((s.id.clone(), Arc::from(serde_json::to_string(s)?))))
        .collect()
}

fn legacy_assemble_sessions_file<'a>(parts: impl Iterator<Item = &'a str>) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 << 16);
    out.extend_from_slice(b"{\"sessions\":[");
    for (i, p) in parts.enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(p.as_bytes());
    }
    out.extend_from_slice(b"]}");
    out
}

fn legacy_save_full_to(
    path: &Path,
    sessions: &[Session],
    generation: u64,
    last: &Mutex<u64>,
    cache: &LegacyCache,
) -> Result<bool> {
    let mut guard = last.lock().unwrap_or_else(|e| e.into_inner());
    if generation <= *guard {
        return Ok(false);
    }
    let parts = legacy_serialize_each(sessions)?;
    atomic_write(
        path,
        legacy_assemble_sessions_file(parts.iter().map(|(_, j)| &**j)),
    )?;
    *guard = generation;
    let map: BTreeMap<String, Arc<str>> = parts.into_iter().collect();
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = map;
    Ok(true)
}

fn legacy_save_delta_to(
    path: &Path,
    order: &[String],
    dirty: &[Session],
    generation: u64,
    last: &Mutex<u64>,
    cache: &LegacyCache,
) -> Result<bool> {
    let mut guard = last.lock().unwrap_or_else(|e| e.into_inner());
    if generation <= *guard {
        return Ok(false);
    }
    let dirty_json: HashMap<&str, Arc<str>> = dirty
        .iter()
        .map(|s| Ok((s.id.as_str(), Arc::from(serde_json::to_string(s)?))))
        .collect::<Result<_>>()?;
    let mut parts: Vec<(&String, Arc<str>)> = Vec::with_capacity(order.len());
    {
        let cached = cache.lock().unwrap_or_else(|e| e.into_inner());
        for id in order {
            let json = match dirty_json.get(id.as_str()) {
                Some(j) => j.clone(),
                None => cached
                    .get(id)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("cache miss {id}"))?,
            };
            parts.push((id, json));
        }
    }
    atomic_write(
        path,
        legacy_assemble_sessions_file(parts.iter().map(|(_, j)| &**j)),
    )?;
    *guard = generation;
    let map: BTreeMap<String, Arc<str>> = parts
        .into_iter()
        .map(|(id, j)| (id.clone(), j))
        .collect();
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = map;
    Ok(true)
}

fn legacy_load_sessions_report_from(path: &Path, eager_markdown: bool) -> LoadedSessions {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LoadedSessions::default(),
        Err(e) => {
            return LoadedSessions {
                sessions: Vec::new(),
                notice: Some(format!("{e}")),
                save_blocked: true,
            };
        }
    };
    let value = match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(v) => v,
        Err(e) => return corrupt_top_level(path, &e.to_string()),
    };
    let Some(items) = value.get("sessions").and_then(|s| s.as_array()) else {
        return corrupt_top_level(path, "missing \"sessions\" array");
    };
    let mut sessions = Vec::with_capacity(items.len());
    for item in items {
        if let Ok(s) = serde_json::from_value::<Session>(item.clone()) {
            sessions.push(s);
        }
    }
    let catalog = crate::model::ModelSpec::catalog();
    for sess in &mut sessions {
        if matches!(sess.status, SessionStatus::Running | SessionStatus::NeedsApproval) {
            sess.status = SessionStatus::Idle;
        }
        sess.pending_approval = None;
        for node in &mut sess.nodes {
            if let Some(spec) = catalog
                .iter()
                .find(|c| c.cli_model_id.eq_ignore_ascii_case(&node.model.cli_model_id))
            {
                node.model.display_name = spec.display_name.clone();
                node.model.pi_model_id = spec.pi_model_id.clone();
                node.model.provider = spec.provider;
            }
        }
        for entry in &mut sess.entries {
            if let FlightEntry::AgentTurn {
                streaming,
                model,
                body,
                parsed_segments,
                parsed_body_len,
                ..
            } = entry
            {
                *streaming = false;
                if let Some(spec) = catalog.iter().find(|c| c.cli_model_id == model.cli_model_id) {
                    model.display_name = spec.display_name.clone();
                }
                if eager_markdown && !body.is_empty() {
                    *parsed_segments = crate::model::split_markdown_code_blocks(body);
                    *parsed_body_len = body.len();
                }
            }
        }
    }
    LoadedSessions {
        sessions,
        notice: None,
        save_blocked: false,
    }
}

fn median_ms(runs: usize, mut f: impl FnMut()) -> f64 {
    let mut samples: Vec<Duration> = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        f();
        samples.push(t0.elapsed());
    }
    samples.sort();
    samples[samples.len() / 2].as_secs_f64() * 1000.0
}

fn append_streaming_turn(sess: &mut Session, step: usize) {
    sess.entries.push(FlightEntry::AgentTurn {
        id: format!("stream-{step}"),
        role: "Lead".into(),
        kind: AgentRoleKind::Lead,
        model: ModelSpec::opus_5_5(),
        effort: EffortLevel::High,
        ultracode: false,
        worker_badge: None,
        body: format!("Appended streaming turn #{step} with incremental payload."),
        duration_label: "0.4s".into(),
        tokens: TokenUsage {
            input_tokens: 5000,
            output_tokens: 120,
            cache_read_tokens: 4000,
        },
        tokens_per_sec: Some(52.0),
        tools: Vec::new(),
        streaming: true,
        thinking: false,
        thinking_ms: 90,
        thinking_started_at: None,
        thought_text: "Finalizing incremental flush.".into(),
        details_expanded: false,
        parsed_segments: Vec::new(),
        parsed_body_len: 0,
    });
}

fn mutate_tail_turn(sess: &mut Session, step: usize) {
    if let Some(FlightEntry::AgentTurn { body, .. }) = sess.entries.last_mut() {
        body.push_str(&format!(" [chunk {step}]"));
    }
}

/// Reproducible synthetic 1k / 10k / 100k long-thread benchmark comparing the original (reference)
/// load/save paths against the optimized storage paths.
///
/// Run with:
/// `cargo test --locked --bin mu storage::bench::bench_storage_1k_10k_100k -- --ignored --nocapture`
#[test]
#[ignore = "synthetic 1k/10k/100k storage benchmark; run explicitly with --ignored --nocapture"]
fn bench_storage_1k_10k_100k() {
    let dir = bench_temp_dir("1k-10k-100k");

    println!("\n=== Single Long-Thread Storage Benchmark (Original Reference vs Optimized) ===");
    println!(
        "{:<8} {:>8} | {:>10} {:>10} {:>10} {:>7} | {:>9} | {:>10} {:>10} {:>7} | {:>10} {:>10} {:>7} | {:>10} {:>10} {:>7}",
        "Entries",
        "Size",
        "LegLoad",
        "LegNoMd",
        "OptLoad",
        "Speedup",
        "Snapshot",
        "LegCold",
        "OptCold",
        "Speedup",
        "LegWarmF",
        "OptWarmF",
        "Speedup",
        "LegDelta",
        "OptDelta",
        "Speedup",
    );
    println!("{}", "-".repeat(166));

    for &(n, runs) in &[(1_000usize, 7usize), (10_000, 5), (100_000, 3)] {
        let legacy_path = dir.join(format!("legacy_{n}.json"));
        let opt_path = dir.join(format!("opt_{n}.json"));
        let direct_path = dir.join(format!("direct_{n}.json"));

        let mut sess = make_synthetic_session(&format!("Thread {n}"), n);
        let order = vec![sess.id.clone()];

        // Snapshot cost (UI thread)
        let snap_ms = median_ms(runs, || {
            let snap = snapshot_for_save(&sess);
            assert_eq!(snap.entries.len(), n);
        });

        // Cold full save: Legacy vs Optimized (cache-populating) vs Uncached direct stream
        let leg_cold_ms = median_ms(runs, || {
            let last = Mutex::new(0u64);
            let cache: LegacyCache = Mutex::new(BTreeMap::new());
            assert!(legacy_save_full_to(&legacy_path, std::slice::from_ref(&sess), 1, &last, &cache).unwrap());
        });
        let opt_cold_ms = median_ms(runs, || {
            let last = Mutex::new(0u64);
            let cache: SessionCache = Default::default();
            assert!(save_sessions_full_to(&opt_path, std::slice::from_ref(&sess), 1, &last, Some(&cache)).unwrap());
        });
        let opt_direct_ms = median_ms(runs, || {
            save_sessions_to(&direct_path, std::slice::from_ref(&sess)).unwrap();
        });

        let leg_bytes = fs::read(&legacy_path).unwrap();
        let opt_bytes = fs::read(&opt_path).unwrap();
        let direct_bytes = fs::read(&direct_path).unwrap();
        assert_eq!(opt_bytes, leg_bytes, "cold full save bytes must match legacy at N={n}");
        assert_eq!(direct_bytes, leg_bytes, "direct save bytes must match legacy at N={n}");
        let size_mb = opt_bytes.len() as f64 / (1024.0 * 1024.0);
        drop(leg_bytes);
        drop(opt_bytes);
        drop(direct_bytes);

        // Load: Legacy (full) vs Legacy (no eager markdown, isolates Value+clone) vs Optimized
        let leg_load_ms = median_ms(runs, || {
            let loaded = legacy_load_sessions_report_from(&opt_path, true);
            assert_eq!(loaded.sessions[0].entries.len(), n);
        });
        let leg_load_nomd_ms = median_ms(runs, || {
            let loaded = legacy_load_sessions_report_from(&opt_path, false);
            assert_eq!(loaded.sessions[0].entries.len(), n);
        });
        let opt_load_ms = median_ms(runs, || {
            let loaded = load_sessions_report_from(&opt_path);
            assert_eq!(loaded.sessions[0].entries.len(), n);
            assert!(loaded.notice.is_none());
            assert!(!loaded.save_blocked);
        });

        // Warm caches once before warm-full and incremental-delta measurements
        let leg_last = Mutex::new(0u64);
        let leg_cache: LegacyCache = Mutex::new(BTreeMap::new());
        let opt_last = Mutex::new(0u64);
        let opt_cache: SessionCache = Default::default();
        let mut gen_ = 1u64;
        legacy_save_full_to(&legacy_path, std::slice::from_ref(&sess), gen_, &leg_last, &leg_cache).unwrap();
        save_sessions_full_to(&opt_path, std::slice::from_ref(&sess), gen_, &opt_last, Some(&opt_cache)).unwrap();

        // Warm full save after appending 1 turn (simulates `persist_sessions` / turn completion)
        let mut step = 0usize;
        let leg_warm_full_ms = median_ms(runs, || {
            step += 1;
            gen_ += 1;
            append_streaming_turn(&mut sess, step);
            assert!(legacy_save_full_to(&legacy_path, std::slice::from_ref(&sess), gen_, &leg_last, &leg_cache).unwrap());
        });
        // Bring opt cache up to the same state before measuring opt warm full
        save_sessions_full_to(&opt_path, std::slice::from_ref(&sess), gen_, &opt_last, Some(&opt_cache)).unwrap();
        let opt_warm_full_ms = median_ms(runs, || {
            step += 1;
            gen_ += 1;
            append_streaming_turn(&mut sess, step);
            assert!(save_sessions_full_to(&opt_path, std::slice::from_ref(&sess), gen_, &opt_last, Some(&opt_cache)).unwrap());
        });

        // Verify warm-full output matches legacy
        gen_ += 1;
        legacy_save_full_to(&legacy_path, std::slice::from_ref(&sess), gen_, &leg_last, &leg_cache).unwrap();
        save_sessions_full_to(&opt_path, std::slice::from_ref(&sess), gen_, &opt_last, Some(&opt_cache)).unwrap();
        assert_eq!(
            super::tests::disk_bytes(&opt_path),
            fs::read(&legacy_path).unwrap(),
            "warm full save bytes must match legacy at N={n}"
        );

        // Incremental delta save during streaming (mutating only the tail turn)
        let leg_delta_ms = median_ms(runs, || {
            step += 1;
            gen_ += 1;
            mutate_tail_turn(&mut sess, step);
            assert!(legacy_save_delta_to(&legacy_path, &order, std::slice::from_ref(&sess), gen_, &leg_last, &leg_cache).unwrap());
        });
        // Sync opt cache before measuring opt delta
        save_sessions_delta_to(&opt_path, &order, std::slice::from_ref(&sess), gen_, &opt_last, &opt_cache).unwrap();
        let opt_delta_ms = median_ms(runs, || {
            step += 1;
            gen_ += 1;
            mutate_tail_turn(&mut sess, step);
            assert!(save_sessions_delta_to(&opt_path, &order, std::slice::from_ref(&sess), gen_, &opt_last, &opt_cache).unwrap());
        });

        // Verify delta output matches legacy
        gen_ += 1;
        legacy_save_delta_to(&legacy_path, &order, std::slice::from_ref(&sess), gen_, &leg_last, &leg_cache).unwrap();
        save_sessions_delta_to(&opt_path, &order, std::slice::from_ref(&sess), gen_, &opt_last, &opt_cache).unwrap();
        assert_eq!(
            super::tests::disk_bytes(&opt_path),
            fs::read(&legacy_path).unwrap(),
            "incremental delta save bytes must match legacy at N={n}"
        );

        // Isolate CPU-only serialization/assembly cost (excluding disk write/sync/rename variance)
        let leg_cpu_ser_ms = median_ms(runs, || {
            let parts = legacy_serialize_each(std::slice::from_ref(&sess)).unwrap();
            let buf = legacy_assemble_sessions_file(parts.iter().map(|(_, j)| &**j));
            assert!(!buf.is_empty());
        });
        let warm_prev = opt_cache.lock().unwrap().clone();
        let opt_cpu_ser_warm_ms = median_ms(runs, || {
            step += 1;
            mutate_tail_turn(&mut sess, step);
            let len = journal::tests::encode_only(&journal::Snapshot::take(warm_prev.clone(), order.clone(), &[&sess]));
            assert!(len > 0);
        });

        println!(
            "{:<8} {:>5.2} MB | {:>8.2}ms {:>8.2}ms {:>8.2}ms {:>6.2}x | {:>7.2}ms | {:>8.2}ms {:>8.2}ms {:>6.2}x | {:>8.2}ms {:>8.2}ms {:>6.2}x | {:>8.2}ms {:>8.2}ms {:>6.2}x",
            n,
            size_mb,
            leg_load_ms,
            leg_load_nomd_ms,
            opt_load_ms,
            leg_load_ms / opt_load_ms.max(0.001),
            snap_ms,
            leg_cold_ms,
            opt_cold_ms,
            leg_cold_ms / opt_cold_ms.max(0.001),
            leg_warm_full_ms,
            opt_warm_full_ms,
            leg_warm_full_ms / opt_warm_full_ms.max(0.001),
            leg_delta_ms,
            opt_delta_ms,
            leg_delta_ms / opt_delta_ms.max(0.001),
        );
        println!(
            "         (direct save_sessions_to: {:.2}ms | load vs LegNoMd: {:.2}x | CPU-only ser+asm: Leg={:.2}ms vs OptWarm={:.2}ms -> {:.2}x)",
            opt_direct_ms,
            leg_load_nomd_ms / opt_load_ms.max(0.001),
            leg_cpu_ser_ms,
            opt_cpu_ser_warm_ms,
            leg_cpu_ser_ms / opt_cpu_ser_warm_ms.max(0.001),
        );

        let _ = fs::remove_file(&legacy_path);
        let _ = fs::remove_file(&opt_path);
        let _ = fs::remove_file(&direct_path);
    }

    // ---- Multi-session workspace benchmark (10 sessions x 1,000 entries = 10,000 total, 1 dirty) ----
    println!("\n=== Multi-Session Workspace Benchmark (10 sessions x 1,000 entries = 10k total, 1 dirty) ===");
    let leg_multi = dir.join("legacy_multi.json");
    let opt_multi = dir.join("opt_multi.json");
    let mut sessions: Vec<Session> = (0..10)
        .map(|i| make_synthetic_session(&format!("Session {i}"), 1_000))
        .collect();
    let order: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();

    let leg_last = Mutex::new(0u64);
    let leg_cache: LegacyCache = Mutex::new(BTreeMap::new());
    let opt_last = Mutex::new(0u64);
    let opt_cache: SessionCache = Default::default();
    let mut gen_ = 1u64;
    legacy_save_full_to(&leg_multi, &sessions, gen_, &leg_last, &leg_cache).unwrap();
    save_sessions_full_to(&opt_multi, &sessions, gen_, &opt_last, Some(&opt_cache)).unwrap();
    assert_eq!(super::tests::disk_bytes(&opt_multi), fs::read(&leg_multi).unwrap());

    let leg_load_ms = median_ms(3, || {
        assert_eq!(legacy_load_sessions_report_from(&opt_multi, true).sessions.len(), 10);
    });
    let opt_load_ms = median_ms(3, || {
        assert_eq!(load_sessions_report_from(&opt_multi).sessions.len(), 10);
    });

    let mut step = 0usize;
    let leg_warm_full_ms = median_ms(3, || {
        step += 1;
        gen_ += 1;
        append_streaming_turn(&mut sessions[0], step);
        legacy_save_full_to(&leg_multi, &sessions, gen_, &leg_last, &leg_cache).unwrap();
    });
    save_sessions_full_to(&opt_multi, &sessions, gen_, &opt_last, Some(&opt_cache)).unwrap();
    let opt_warm_full_ms = median_ms(3, || {
        step += 1;
        gen_ += 1;
        append_streaming_turn(&mut sessions[0], step);
        save_sessions_full_to(&opt_multi, &sessions, gen_, &opt_last, Some(&opt_cache)).unwrap();
    });

    let leg_delta_ms = median_ms(3, || {
        step += 1;
        gen_ += 1;
        mutate_tail_turn(&mut sessions[0], step);
        legacy_save_delta_to(&leg_multi, &order, std::slice::from_ref(&sessions[0]), gen_, &leg_last, &leg_cache).unwrap();
    });
    save_sessions_delta_to(&opt_multi, &order, std::slice::from_ref(&sessions[0]), gen_, &opt_last, &opt_cache).unwrap();
    let opt_delta_ms = median_ms(3, || {
        step += 1;
        gen_ += 1;
        mutate_tail_turn(&mut sessions[0], step);
        save_sessions_delta_to(&opt_multi, &order, std::slice::from_ref(&sessions[0]), gen_, &opt_last, &opt_cache).unwrap();
    });

    println!(
        "Load:     Legacy={:.2}ms  Opt={:.2}ms  ({:.2}x)",
        leg_load_ms, opt_load_ms, leg_load_ms / opt_load_ms.max(0.001)
    );
    println!(
        "WarmFull: Legacy={:.2}ms  Opt={:.2}ms  ({:.2}x)",
        leg_warm_full_ms, opt_warm_full_ms, leg_warm_full_ms / opt_warm_full_ms.max(0.001)
    );
    println!(
        "Delta:    Legacy={:.2}ms  Opt={:.2}ms  ({:.2}x)",
        leg_delta_ms, opt_delta_ms, leg_delta_ms / opt_delta_ms.max(0.001)
    );

    let _ = fs::remove_dir_all(&dir);
}

// ---- What one save costs with real, uneven sessions ----

/// Fake slow disk for this thread: `(bytes per second, milliseconds per fsync)`.
pub(super) type SlowDisk = Option<(u64, u64)>;

thread_local! {
    pub(super) static SLOW_DISK: std::cell::Cell<SlowDisk> = const { std::cell::Cell::new(None) };
}

/// Called by the write paths in test builds, once per write + fsync.
pub(super) fn slow_disk(bytes: u64) {
    if let Some((per_sec, sync_ms)) = SLOW_DISK.get() {
        std::thread::sleep(Duration::from_secs_f64(bytes as f64 / per_sec as f64));
        std::thread::sleep(Duration::from_millis(sync_ms));
    }
}

/// `(bytes written so far, private bytes now)`.
#[cfg(windows)]
fn process_counters() -> (u64, u64) {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, IO_COUNTERS};
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, counters: *mut usize, size: u32) -> i32;
    }
    // PROCESS_MEMORY_COUNTERS on 64 bit: two u32, then eight sizes of which the seventh is private memory.
    let (mut io, mut mem) = (IO_COUNTERS::default(), [0usize; 9]);
    unsafe {
        GetProcessIoCounters(GetCurrentProcess(), &mut io).unwrap();
        assert_ne!(K32GetProcessMemoryInfo(GetCurrentProcess().0, mem.as_mut_ptr(), size_of_val(&mem) as u32), 0);
    }
    (io.WriteTransferCount, mem[7] as u64)
}

#[cfg(not(windows))]
fn process_counters() -> (u64, u64) {
    (0, 0)
}

/// Runs `f` and returns how far private memory went above where it was, in MB.
fn peak_mb<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let (before, done) = (process_counters().1, AtomicBool::new(false));
    std::thread::scope(|scope| {
        let peak = scope.spawn(|| {
            let mut peak = before;
            while !done.load(Ordering::Relaxed) {
                peak = peak.max(process_counters().1);
                std::thread::sleep(Duration::from_millis(1));
            }
            peak
        });
        let out = f();
        done.store(true, Ordering::Relaxed);
        (out, (peak.join().unwrap() - before) as f64 / 1e6)
    })
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn stats(label: &str, unit: &str, mut v: Vec<f64>) {
    v.sort_by(f64::total_cmp);
    let p95 = v[(v.len() * 95).div_ceil(100) - 1];
    println!(
        "  {label:<22} median {:>10.3} {unit}  p95 {p95:>10.3} {unit}  max {:>10.3} {unit}  n={}",
        v[v.len() / 2],
        v[v.len() - 1],
        v.len()
    );
}

struct RealBench {
    path: PathBuf,
    last: Mutex<u64>,
    cache: SessionCache,
}

impl RealBench {
    /// One save as mu does it: `(UI thread ms, background ms, KB written)`.
    fn save(&self, sessions: &[Session], dirty: Option<usize>) -> (f64, f64, f64) {
        let t = Instant::now();
        let order: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
        let edited: Vec<&Session> = sessions.iter().enumerate().filter(|(i, _)| dirty.is_none_or(|d| d == *i)).map(|(_, s)| s).collect();
        let snap = snapshot_changes_of(&self.cache, order, &edited).expect("the files are known");
        let ui = ms(t);
        let next = *self.last.lock().unwrap() + 1;
        let (before, t) = (process_counters().0, Instant::now());
        assert!(save_sessions_changes_to(&self.path, &snap, next, &self.last, &self.cache).unwrap());
        (ui, ms(t), (process_counters().0 - before) as f64 / 1024.0)
    }

    fn run(&self, label: &str, sessions: &mut [Session], dirty: Option<usize>, n: usize, mut edit: impl FnMut(&mut [Session], usize)) {
        let (mut ui, mut wall, mut kb) = (vec![], vec![], vec![]);
        for i in 0..n {
            edit(sessions, i);
            let one = self.save(sessions, dirty);
            ui.push(one.0);
            wall.push(one.1);
            kb.push(one.2);
        }
        println!("{label}");
        stats("written", "KB", kb);
        stats("save, background", "ms", wall);
        stats("snapshot, UI thread", "ms", ui);
    }
}

/// `MU_BENCH_SESSIONS=<sessions.json> [MU_BENCH_N=20] [MU_BENCH_SLOW=1] cargo test --release --bin mu
/// storage::bench::bench_real_sessions -- --ignored --nocapture`. Works on a copy and prints sizes
/// and times only, never text.
#[test]
#[ignore = "needs MU_BENCH_SESSIONS; run explicitly with --ignored --nocapture"]
fn bench_real_sessions() {
    let source = std::env::var_os("MU_BENCH_SESSIONS").expect("MU_BENCH_SESSIONS");
    let n: usize = std::env::var("MU_BENCH_N").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
    let dir = bench_temp_dir("real");
    let path = dir.join("sessions.json");
    fs::copy(&source, &path).unwrap();
    let load = |label: &str| {
        let t = Instant::now();
        let ((loaded, on_disk), peak) = peak_mb(|| load_sessions_with_state(&path));
        println!("load, {label}: {:.0} ms, {peak:.0} MB more private memory at the peak", ms(t));
        assert!(loaded.notice.is_none() && !loaded.save_blocked);
        (loaded.sessions, on_disk)
    };
    println!("\n== {} MB", fs::metadata(&path).unwrap().len() / 1_000_000);
    let (mut sessions, on_disk) = load("no journal");
    let b = RealBench { path: path.clone(), last: Mutex::new(0), cache: Mutex::new(Arc::new(on_disk)) };
    let sizes: Vec<usize> = sessions.iter().map(|s| serde_json::to_vec(s).unwrap().len()).collect();
    let big = (0..sizes.len()).max_by_key(|&i| sizes[i]).unwrap();
    let small = (0..sizes.len()).min_by_key(|&i| sizes[i]).unwrap();

    if std::env::var_os("MU_BENCH_SLOW").is_some() {
        println!("slow disk: 20 MB/s, 50 ms per sync");
        SLOW_DISK.set(Some((20_000_000, 50)));
    }
    b.run("one small entry appended, largest session", &mut sessions, Some(big), n, |s, i| {
        append_streaming_turn(&mut s[big], i)
    });
    b.run("streaming entry grows 2 KB per save", &mut sessions, Some(big), n, |s, i| {
        mutate_tail_turn(&mut s[big], i);
        if let Some(FlightEntry::AgentTurn { body, .. }) = s[big].entries.last_mut() {
            body.push_str(&"streamed text \n".repeat(140));
        }
    });
    b.run("title of a small session", &mut sessions, Some(small), n, |s, i| s[small].title = format!("title {i}"));
    b.run("full save, nothing changed", &mut sessions, None, n, |_, _| {});

    // The most a journal gets, and the save that folds it in.
    let entry_len = |e: &FlightEntry| serde_json::to_vec(e).unwrap().len();
    let large = (0..sessions[big].entries.len()).max_by_key(|&i| entry_len(&sessions[big].entries[i])).unwrap();
    let grow = |sessions: &mut Vec<Session>| {
        if let FlightEntry::AgentTurn { body, .. } = &mut sessions[big].entries[large] {
            body.push_str("more");
        }
        b.save(sessions, Some(big))
    };
    let state = || b.cache.lock().unwrap().file.clone().unwrap();
    let fill = |sessions: &mut Vec<Session>| {
        let slow = SLOW_DISK.take();
        let (mut before, mut record) = (state().journal_len, 0);
        while state().journal_len + record <= state().compact_at {
            grow(sessions);
            record = state().journal_len - before;
            before = state().journal_len;
        }
        SLOW_DISK.set(slow);
    };
    println!("folding a full journal in");
    let order: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
    let (mut wall, mut peak, mut held) = (vec![], vec![], vec![]);
    for _ in 0..5 {
        fill(&mut sessions);
        let done = AtomicBool::new(false);
        let (one, mb) = peak_mb(|| {
            std::thread::scope(|scope| {
                // What the UI thread asks for meanwhile.
                scope.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        let t = Instant::now();
                        assert!(delta_possible_in(&b.cache.lock().unwrap(), &order, &HashSet::new()));
                        held.push(ms(t));
                        std::thread::sleep(Duration::from_millis(1));
                    }
                });
                let one = grow(&mut sessions);
                done.store(true, Ordering::Relaxed);
                one
            })
        });
        assert_eq!(state().journal_len, 0);
        wall.push(one.1);
        peak.push(mb);
    }
    stats("save, background", "ms", wall);
    stats("extra private memory", "MB", peak);
    stats("delta_possible, UI", "ms", held);
    // Last, because the heap keeps some of what this frees.
    fill(&mut sessions);
    load(&format!("journal of {} MB", state().journal_len / 1_000_000));
    let _ = fs::remove_dir_all(&dir);
}
