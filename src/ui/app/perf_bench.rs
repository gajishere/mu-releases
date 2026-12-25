//! Reproducible end-to-end GPUI frame benchmark covering all 8 interactive paths:
//! 1. Agent thinking (5s)
//! 2. Tool running (5s)
//! 3. Research planning (5s)
//! 4. Reply streaming (5s)
//! 5. Going back to a long session
//! 6. Going back to the heaviest session
//! 7. Worst scroll hitch
//! 8. Slow keystrokes (95th percentile)

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chrono::Local;
use gpui_kit::{
    AppContext as _, BenchCacheDiag, Bounds, Entity, EntityInputHandler, FrameBenchSample,
    Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, WindowBounds, WindowOptions,
    clear_bench_cache_diag, clear_frame_bench_samples, component::TitleBar, is_frame_bench_enabled,
    point, px, set_frame_bench_enabled, size, take_bench_cache_diag, take_frame_bench_samples,
};
use tokio::sync::{mpsc, watch};

use crate::backend::AgentEvent;
use crate::config::AnimationFeel;
use crate::model::{
    AgentNode, AgentRoleKind, EffortLevel, FlightEntry, ModelSpec, ResearchPhase, ResearchState,
    ResearcherRecord, Session, SessionStatus, TokenUsage, ToolCallEntry, WorkerRunStatus,
    split_markdown_code_blocks,
};
use crate::ui::assets::MuAssets;
use crate::ui::live_layer::LiveShell;

use super::{ActiveRun, MuApp};

static MU_RENDER_COUNT: AtomicU64 = AtomicU64::new(0);
static TOP_BAR_RENDERS: AtomicU64 = AtomicU64::new(0);
static TRANSCRIPT_RENDERS: AtomicU64 = AtomicU64::new(0);
static COMPOSER_RENDERS: AtomicU64 = AtomicU64::new(0);
static LEFT_RAIL_RENDERS: AtomicU64 = AtomicU64::new(0);
static RIGHT_SIDEBAR_RENDERS: AtomicU64 = AtomicU64::new(0);
static PACED_ANIM_CALLS: AtomicU64 = AtomicU64::new(0);

#[inline]
pub(super) fn note_mu_render() {
    if is_frame_bench_enabled() {
        MU_RENDER_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(super) fn note_top_bar_render() {
    if is_frame_bench_enabled() {
        TOP_BAR_RENDERS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(super) fn note_transcript_render() {
    if is_frame_bench_enabled() {
        TRANSCRIPT_RENDERS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(super) fn note_composer_render() {
    if is_frame_bench_enabled() {
        COMPOSER_RENDERS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(super) fn note_left_rail_render() {
    if is_frame_bench_enabled() {
        LEFT_RAIL_RENDERS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(super) fn note_right_sidebar_render() {
    if is_frame_bench_enabled() {
        RIGHT_SIDEBAR_RENDERS.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub(super) fn note_paced_anim() {
    if is_frame_bench_enabled() {
        PACED_ANIM_CALLS.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default, Clone, Copy)]
struct DiagSnap {
    top: u64,
    tr: u64,
    cmp: u64,
    left: u64,
    right: u64,
    paced: u64,
    reflows: u64,
    cache: BenchCacheDiag,
}

impl DiagSnap {
    fn add(&mut self, other: DiagSnap) {
        self.top += other.top;
        self.tr += other.tr;
        self.cmp += other.cmp;
        self.left += other.left;
        self.right += other.right;
        self.paced += other.paced;
        self.reflows += other.reflows;
        self.cache.view_hits += other.cache.view_hits;
        self.cache.miss_none += other.cache.miss_none;
        self.cache.miss_frame += other.cache.miss_frame;
        self.cache.miss_bounds += other.cache.miss_bounds;
        self.cache.miss_mask += other.cache.miss_mask;
        self.cache.miss_style += other.cache.miss_style;
        self.cache.miss_opacity += other.cache.miss_opacity;
        self.cache.miss_tag += other.cache.miss_tag;
        self.cache.miss_dirty += other.cache.miss_dirty;
        self.cache.miss_refresh += other.cache.miss_refresh;
        self.cache.chunk_replays += other.cache.chunk_replays;
        self.cache.slow_replays += other.cache.slow_replays;
        self.cache.slow_replay_ops += other.cache.slow_replay_ops;
    }

    fn fmt_line(&self) -> String {
        let c = self.cache;
        format!(
            "    [diag: views(top={} tr={} cmp={} left={} right={}) | cache(hit={} miss:fr={} bd={} mk={} st={} op={} tg={} dt={} rf={} no={}) | scene(chunk={} slow={} ops={}) | paced={} reflow={}]\n",
            self.top, self.tr, self.cmp, self.left, self.right,
            c.view_hits, c.miss_frame, c.miss_bounds, c.miss_mask, c.miss_style, c.miss_opacity, c.miss_tag, c.miss_dirty, c.miss_refresh, c.miss_none,
            c.chunk_replays, c.slow_replays, c.slow_replay_ops,
            self.paced, self.reflows,
        )
    }
}

fn reset_counters() {
    clear_frame_bench_samples();
    clear_bench_cache_diag();
    let _ = crate::ui::live_layer::take_bench_reflows();
    MU_RENDER_COUNT.store(0, Ordering::Relaxed);
    TOP_BAR_RENDERS.store(0, Ordering::Relaxed);
    TRANSCRIPT_RENDERS.store(0, Ordering::Relaxed);
    COMPOSER_RENDERS.store(0, Ordering::Relaxed);
    LEFT_RAIL_RENDERS.store(0, Ordering::Relaxed);
    RIGHT_SIDEBAR_RENDERS.store(0, Ordering::Relaxed);
    PACED_ANIM_CALLS.store(0, Ordering::Relaxed);
}

fn take_counters() -> (Vec<FrameBenchSample>, u64, DiagSnap) {
    let diag = DiagSnap {
        top: TOP_BAR_RENDERS.swap(0, Ordering::Relaxed),
        tr: TRANSCRIPT_RENDERS.swap(0, Ordering::Relaxed),
        cmp: COMPOSER_RENDERS.swap(0, Ordering::Relaxed),
        left: LEFT_RAIL_RENDERS.swap(0, Ordering::Relaxed),
        right: RIGHT_SIDEBAR_RENDERS.swap(0, Ordering::Relaxed),
        paced: PACED_ANIM_CALLS.swap(0, Ordering::Relaxed),
        reflows: crate::ui::live_layer::take_bench_reflows(),
        cache: take_bench_cache_diag(),
    };
    (
        take_frame_bench_samples(),
        MU_RENDER_COUNT.swap(0, Ordering::Relaxed),
        diag,
    )
}

fn ns_to_ms(ns: u64) -> f64 {
    ns as f64 / 1_000_000.0
}

fn pct(sorted: &[u64], p: usize) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (sorted.len() - 1) * p / 100;
    ns_to_ms(sorted[idx])
}

#[allow(dead_code)]
struct WindowSummary {
    cpu_ms: f64,
    total_ms: f64,
    draw_ms: f64,
    anim_ms: f64,
    present_ms: f64,
    frames: usize,
    draws: usize,
    zero_draw_presents: usize,
    mu_renders: u64,
    p50_cpu_ms: f64,
    p95_cpu_ms: f64,
    max_cpu_ms: f64,
    p95_total_ms: f64,
    max_total_ms: f64,
}

fn summarize(samples: &[FrameBenchSample], mu_renders: u64) -> WindowSummary {
    let mut draw_ns: u64 = 0;
    let mut anim_ns: u64 = 0;
    let mut present_ns: u64 = 0;
    let mut draws = 0usize;
    let mut zero_draw_presents = 0usize;
    let mut cpu_samples: Vec<u64> = Vec::with_capacity(samples.len());
    let mut total_samples: Vec<u64> = Vec::with_capacity(samples.len());

    for s in samples {
        draw_ns = draw_ns.saturating_add(s.draw_ns);
        anim_ns = anim_ns.saturating_add(s.anim_ns);
        present_ns = present_ns.saturating_add(s.present_ns);
        if s.did_draw {
            draws += 1;
        } else {
            zero_draw_presents += 1;
        }
        let cpu = s.draw_ns.saturating_add(s.anim_ns);
        cpu_samples.push(cpu);
        total_samples.push(cpu.saturating_add(s.present_ns));
    }
    cpu_samples.sort_unstable();
    total_samples.sort_unstable();

    WindowSummary {
        cpu_ms: ns_to_ms(draw_ns + anim_ns),
        total_ms: ns_to_ms(draw_ns + anim_ns + present_ns),
        draw_ms: ns_to_ms(draw_ns),
        anim_ms: ns_to_ms(anim_ns),
        present_ms: ns_to_ms(present_ns),
        frames: samples.len(),
        draws,
        zero_draw_presents,
        mu_renders,
        p50_cpu_ms: pct(&cpu_samples, 50),
        p95_cpu_ms: pct(&cpu_samples, 95),
        max_cpu_ms: cpu_samples.last().copied().map(ns_to_ms).unwrap_or(0.0),
        p95_total_ms: pct(&total_samples, 95),
        max_total_ms: total_samples.last().copied().map(ns_to_ms).unwrap_or(0.0),
    }
}

fn make_turn(id: &str, body: String, tools: Vec<ToolCallEntry>, streaming: bool) -> FlightEntry {
    let parsed = if body.is_empty() {
        Vec::new()
    } else {
        split_markdown_code_blocks(&body)
    };
    let parsed_body_len = body.len();
    FlightEntry::AgentTurn {
        id: id.to_string(),
        role: "Lead".into(),
        kind: AgentRoleKind::Lead,
        model: ModelSpec::opus_5_5(),
        effort: EffortLevel::Medium,
        ultracode: false,
        worker_badge: None,
        body,
        duration_label: if streaming { "live".into() } else { "2.4s".into() },
        tokens: TokenUsage {
            input_tokens: 48_000,
            output_tokens: 1_850,
            cache_read_tokens: 32_000,
            ..TokenUsage::default()
        },
        tokens_per_sec: Some(72.0),
        tools,
        streaming,
        thinking: false,
        thinking_ms: 1400,
        thinking_started_at: None,
        thought_text: String::new(),
        details_expanded: false,
        parsed_segments: parsed,
        parsed_body_len,
    }
}

fn make_rich_body(i: usize, heavy: bool) -> String {
    let mut s = format!(
        "### Turn {i}: Render & Layout Analysis\n\n\
         Reviewed `src/ui/app.rs`, `src/ui/live_layer.rs`, `src/ui/app/transcript.rs`, and `Cargo.toml` to trace frame invalidations.\n\n\
         - Measured cost scales as $O(N \\log N)$ over primitive count $N$ when `Scene::replay` rebuilds the R-tree.\n\
         - Keystroke handling notifies the root view even when draft length stays non-empty (`src/ui/app.rs:1084`).\n\
         - Virtualized transcript rows drop keyed `TextViewState` on exit, triggering synchronous parsing on re-entry.\n\n\
         ```rust\n\
         pub fn frame_budget_step_{i}(items: &[u64], cap: usize) -> u64 {{\n\
             let mut acc = 0u64;\n\
             for (idx, &v) in items.iter().take(cap).enumerate() {{\n\
                 acc = acc.wrapping_add(v.rotate_left((idx % 17) as u32));\n\
             }}\n\
             acc\n\
         }}\n"
    );
    if heavy {
        for k in 0..32 {
            s.push_str(&format!(
                "    let lane_{k} = items.get({k}).copied().unwrap_or({i} as u64) ^ 0x9e37_79b9;\n"
            ));
        }
        s.push_str("```\n\n");
        s.push_str(
            "The amortized latency across cached sub-views satisfies:\n\n\
             $$T_{\\text{frame}} = T_{\\text{dirty}} + \\sum_{v \\in \\text{clean}} T_{\\text{replay}}(v)$$\n\n\
             Inspect `vendor/gpui-pre/src/scene.rs` and `vendor/gpui-pre/src/view.rs` for the cache key checks, \
             and cross-check `src/ui/app/window_state.rs` for synchronous session-switch persistence.\n\n\
             1. Keep persistent `Entity<TextViewState>` across session switches and viewport overscan.\n\
             2. Pre-cache linkified and math-prepared `SharedString` values per segment revision.\n\
             3. Isolate composer, sidebar, top bar, and active streaming turn into cached sub-views.\n",
        );
    } else {
        s.push_str("```\n\nVerified against `src/ui/transcript_nav.rs` and `src/ui/highlight.rs`.\n");
    }
    s
}

fn make_tools(i: usize, count: usize) -> Vec<ToolCallEntry> {
    (0..count)
        .map(|t| ToolCallEntry {
            id: format!("tool-{i}-{t}"),
            verb: if t % 2 == 0 { "Read".into() } else { "Edit".into() },
            target: if t % 2 == 0 {
                "src/ui/app.rs".into()
            } else {
                "src/ui/app/transcript.rs".into()
            },
            added: 12 + t * 3,
            removed: 4 + t,
            lines: vec![
                "+ // updated cached rendering path".into(),
                "- // old monolithic redraw path".into(),
            ],
            expanded: false,
        })
        .collect()
}

fn build_bench_session(id: &str, title: &str, working_dir: &str, turns: usize, heavy: bool) -> Session {
    let mut s = Session::new_blank(
        working_dir.to_string(),
        "main".into(),
        AgentNode::default_chain(),
        1,
    );
    s.id = id.to_string();
    s.title = title.to_string();
    for i in 0..turns {
        s.entries.push(FlightEntry::Prompt {
            id: format!("{id}-p-{i}"),
            text: format!(
                "Analyze performance bottleneck #{i} in `src/ui/app.rs` and `vendor/gpui-pre/src/scene.rs`."
            ),
            timestamp: Local::now(),
            checkpoint: None,
            badge: None,
        });
        let tools = if heavy {
            make_tools(i, 3)
        } else if i % 3 == 0 {
            make_tools(i, 1)
        } else {
            Vec::new()
        };
        s.entries.push(make_turn(
            &format!("{id}-t-{i}"),
            make_rich_body(i, heavy),
            tools,
            false,
        ));
    }
    s
}

fn make_fake_active_run(run_id: u64) -> ActiveRun {
    let (cancel_tx, _cancel_rx) = watch::channel(false);
    let (approval_tx, _approval_rx) = mpsc::unbounded_channel();
    let (rpc_cmd_tx, _rpc_cmd_rx) = mpsc::unbounded_channel();
    ActiveRun {
        run_id,
        cancelling: false,
        cancel_tx,
        approval_tx,
        rpc_cmd_tx,
        stage_idx: Some(0),
        queued_count: 0,
    }
}

fn seed_bench_sessions(app: &mut MuApp, cx: &mut gpui_kit::Context<MuApp>) {
    let cwd = std::env::current_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from("."))
        .to_string_lossy()
        .to_string();

    app.config.appearance.animation_feel = AnimationFeel::Fluid;
    app.sessions.clear();
    app.sessions
        .push(build_bench_session("bench-short", "Short Session", &cwd, 3, false));
    app.sessions
        .push(build_bench_session("bench-long", "Long Session (60 turns)", &cwd, 60, false));
    app.sessions.push(build_bench_session(
        "bench-heaviest",
        "Heaviest Session (90 heavy turns)",
        &cwd,
        90,
        true,
    ));
    let mut research_sess =
        build_bench_session("bench-research", "Research Planning", &cwd, 10, false);
    let mut r = ResearchState::new("How can GPUI scene replay and sub-view caching cut frame time 10x?");
    r.phase = ResearchPhase::Planning;
    r.researchers = vec![
        ResearcherRecord {
            id: "r-1".into(),
            title: "GPUI Scene & BoundsTree".into(),
            task: "Inspect Scene::replay and BoundsTree::insert overhead".into(),
            model_name: "Claude Opus 5.6".into(),
            status: WorkerRunStatus::Running,
            duration_ms: 4200,
            source_count: 4,
            findings: String::new(),
            since: Some(Instant::now()),
        },
        ResearcherRecord {
            id: "r-2".into(),
            title: "Markdown & TextViewState".into(),
            task: "Audit keyed state lifecycle and sync parsing on switch".into(),
            model_name: "Gemini 4 Neon".into(),
            status: WorkerRunStatus::Running,
            duration_ms: 3100,
            source_count: 3,
            findings: String::new(),
            since: Some(Instant::now()),
        },
    ];
    research_sess.research = Some(r);
    app.sessions.push(research_sess);

    app.active_session_idx = 2; // start on heaviest
    app.pending_scroll_bottom = true;
    app.flight_scroll_handle.scroll_to_bottom();
    cx.notify();
}

async fn sleep_ms(cx: &mut gpui_kit::AsyncWindowContext, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

pub fn run_perf_bench(output_path: Option<String>) {
    let temp_dir = std::env::temp_dir().join(format!("mu-perf-bench-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&temp_dir);
    // SAFETY: called before spawning threads in main.
    unsafe {
        std::env::set_var("MU_CONFIG_DIR", &temp_dir);
        if cfg!(windows) && std::env::var_os("GPUI_DISABLE_DIRECT_COMPOSITION").is_none() {
            std::env::set_var("GPUI_DISABLE_DIRECT_COMPOSITION", "1");
        }
    }

    let out_file = output_path.unwrap_or_else(|| {
        temp_dir.join("bench-results.txt").to_string_lossy().to_string()
    });
    let cleanup_dir = temp_dir.clone();

    let app = gpui_kit::application();
    app.with_assets(MuAssets).run(move |cx| {
        gpui_kit::init(cx);
        LiveShell::watch_text_fields(cx);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1440.), px(900.)),
                cx,
            ))),
            show: true,
            focus: true,
            ..TitleBar::window_options()
        };

        let out_file_clone = out_file.clone();
        let cleanup_dir_clone = cleanup_dir.clone();
        gpui_kit::open_window(options, cx, |window, cx| {
            let mu_app: Entity<MuApp> = cx.new(|cx| MuApp::new(window, cx));
            let shell = cx.new(|cx| LiveShell::new(mu_app.clone(), cx));

            let app_entity = mu_app.clone();
            window
                .spawn(cx, async move |cx| {
                    let mut report = String::new();
                    report.push_str("=== MU END-TO-END GPUI PERFORMANCE BENCHMARK ===\n");
                    report.push_str("Window: 1440x900 | Mode: Fluid | Animated windows: 5.0s each\n\n");

                    // Seed realistic benchmark sessions and warm up UI
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| seed_bench_sessions(app, cx));
                    });
                    sleep_ms(cx, 500).await;

                    // Pre-visit long and heaviest so height indices & layout caches represent "going back"
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| app.select_session(1, cx));
                    });
                    sleep_ms(cx, 400).await;
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| app.select_session(2, cx));
                    });
                    sleep_ms(cx, 400).await;

                    set_frame_bench_enabled(true);

                    // -------------------------------------------------------
                    // 1. Agent thinking (5.0s)
                    // -------------------------------------------------------
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| {
                            app.select_session(2, cx);
                            let sid = app.sessions[2].id.clone();
                            let node = app.sessions[2].nodes[0].clone();
                            let now = Instant::now();
                            app.active_runs.insert(sid.clone(), make_fake_active_run(1));
                            app.sessions[2].status = SessionStatus::Running;
                            app.sessions[2].entries.push(FlightEntry::AgentTurn {
                                id: "bench-think-turn".into(),
                                role: "Lead".into(),
                                kind: AgentRoleKind::Lead,
                                model: node.model.clone(),
                                effort: EffortLevel::High,
                                ultracode: false,
                                worker_badge: None,
                                body: String::new(),
                                duration_label: "live".into(),
                                tokens: TokenUsage::default(),
                                tokens_per_sec: None,
                                tools: Vec::new(),
                                streaming: true,
                                thinking: true,
                                thinking_ms: 0,
                                thinking_started_at: Some(now),
                                thought_text: "Evaluating rendering pipeline and cache invalidations...".into(),
                                details_expanded: false,
                                parsed_segments: Vec::new(),
                                parsed_body_len: 0,
                            });
                            app.activity.observe(
                                &AgentEvent::StageStarted {
                                    session_id: sid.clone(),
                                    stage_index: 0,
                                    node: node.clone(),
                                },
                                now,
                            );
                            app.activity.observe(
                                &AgentEvent::ThinkingState {
                                    session_id: sid,
                                    node_id: node.id,
                                    active: true,
                                    delta: None,
                                },
                                now,
                            );
                            app.pending_scroll_bottom = true;
                            cx.notify();
                        });
                    });
                    sleep_ms(cx, 350).await;
                    reset_counters();
                    sleep_ms(cx, 5000).await;
                    let (samples, renders, d1) = take_counters();
                    let s1 = summarize(&samples, renders);
                    report.push_str(&format!(
                        "1. Agent thinking (5s):      cpu={:7.1} ms (draw={:7.1} anim={:5.2}) | total={:7.1} ms | frames={:4} (draws={:4} zero_draw={:4}) | mu_renders={:4} | p95={:.2} ms max={:.2} ms\n",
                        s1.cpu_ms, s1.draw_ms, s1.anim_ms, s1.total_ms, s1.frames, s1.draws, s1.zero_draw_presents, s1.mu_renders, s1.p95_cpu_ms, s1.max_cpu_ms
                    ));
                    report.push_str(&d1.fmt_line());

                    // -------------------------------------------------------
                    // 2. Tool running (5.0s)
                    // -------------------------------------------------------
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| {
                            let sid = app.sessions[2].id.clone();
                            let node = app.sessions[2].nodes[0].clone();
                            let now = Instant::now();
                            if let Some(FlightEntry::AgentTurn {
                                thinking,
                                thinking_started_at,
                                tools,
                                ..
                            }) = app.sessions[2].entries.last_mut()
                            {
                                *thinking = false;
                                *thinking_started_at = None;
                                tools.push(ToolCallEntry {
                                    id: "live-tool-1".into(),
                                    verb: "Run".into(),
                                    target: "cargo test --release".into(),
                                    added: 0,
                                    removed: 0,
                                    lines: vec!["Running 412 tests...".into()],
                                    expanded: false,
                                });
                            }
                            app.activity.observe(
                                &AgentEvent::ThinkingState {
                                    session_id: sid.clone(),
                                    node_id: node.id.clone(),
                                    active: false,
                                    delta: None,
                                },
                                now,
                            );
                            app.activity.observe(
                                &AgentEvent::ToolUpsert {
                                    session_id: sid,
                                    node_id: node.id,
                                    tool_id: "live-tool-1".into(),
                                    verb: "Run".into(),
                                    target: "cargo test --release".into(),
                                    preview: vec!["Running 412 tests...".into()],
                                    auto_expand: false,
                                },
                                now,
                            );
                            cx.notify();
                        });
                    });
                    sleep_ms(cx, 350).await;
                    reset_counters();
                    sleep_ms(cx, 5000).await;
                    let (samples, renders, d2) = take_counters();
                    let s2 = summarize(&samples, renders);
                    report.push_str(&format!(
                        "2. Tool running (5s):        cpu={:7.1} ms (draw={:7.1} anim={:5.2}) | total={:7.1} ms | frames={:4} (draws={:4} zero_draw={:4}) | mu_renders={:4} | p95={:.2} ms max={:.2} ms\n",
                        s2.cpu_ms, s2.draw_ms, s2.anim_ms, s2.total_ms, s2.frames, s2.draws, s2.zero_draw_presents, s2.mu_renders, s2.p95_cpu_ms, s2.max_cpu_ms
                    ));
                    report.push_str(&d2.fmt_line());

                    // End tool run on session 2
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| {
                            let sid = app.sessions[2].id.clone();
                            app.active_runs.remove(&sid);
                            app.sessions[2].status = SessionStatus::Idle;
                            app.sessions[2].entries.pop();
                            app.activity.forget(&sid);
                            cx.notify();
                        });
                    });
                    sleep_ms(cx, 250).await;

                    // -------------------------------------------------------
                    // 3. Research planning (5.0s)
                    // -------------------------------------------------------
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| {
                            app.select_session(3, cx);
                            let sid = app.sessions[3].id.clone();
                            app.research_view.open.insert(sid.clone());
                            app.active_runs.insert(sid.clone(), make_fake_active_run(2));
                            app.sessions[3].status = SessionStatus::Running;
                            cx.notify();
                        });
                    });
                    sleep_ms(cx, 350).await;
                    reset_counters();
                    sleep_ms(cx, 5000).await;
                    let (samples, renders, d3) = take_counters();
                    let s3 = summarize(&samples, renders);
                    report.push_str(&format!(
                        "3. Research planning (5s):   cpu={:7.1} ms (draw={:7.1} anim={:5.2}) | total={:7.1} ms | frames={:4} (draws={:4} zero_draw={:4}) | mu_renders={:4} | p95={:.2} ms max={:.2} ms\n",
                        s3.cpu_ms, s3.draw_ms, s3.anim_ms, s3.total_ms, s3.frames, s3.draws, s3.zero_draw_presents, s3.mu_renders, s3.p95_cpu_ms, s3.max_cpu_ms
                    ));
                    report.push_str(&d3.fmt_line());

                    // Clean up research run
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| {
                            let sid = app.sessions[3].id.clone();
                            app.active_runs.remove(&sid);
                            app.sessions[3].status = SessionStatus::Idle;
                            app.research_view.open.remove(&sid);
                            cx.notify();
                        });
                    });
                    sleep_ms(cx, 250).await;

                    // -------------------------------------------------------
                    // 4. Reply streaming (5.0s, ~50 chunks/sec)
                    // -------------------------------------------------------
                    let (stream_sid, stream_node_id) = cx
                        .update(|_, cx| {
                            app_entity.update(cx, |app, cx| {
                                app.select_session(2, cx);
                                let sid = app.sessions[2].id.clone();
                                let node = app.sessions[2].nodes[0].clone();
                                let now = Instant::now();
                                app.active_runs.insert(sid.clone(), make_fake_active_run(3));
                                app.sessions[2].status = SessionStatus::Running;
                                app.handle_agent_event_batched(
                                    AgentEvent::StageStarted {
                                        session_id: sid.clone(),
                                        stage_index: 0,
                                        node: node.clone(),
                                    },
                                    now,
                                    cx,
                                );
                                app.reset_transcript_scroll_for_prompt_submit();
                                app.pending_scroll_bottom = true;
                                cx.notify();
                                (sid, node.id)
                            })
                        })
                        .unwrap();
                    sleep_ms(cx, 350).await;

                    let chunks: [&str; 12] = [
                        "### Streaming Performance Walkthrough\n\nChecking `src/ui/app.rs` and `Cargo.toml` ",
                        "for hot-path invalidations during token streaming. ",
                        "When the root view re-renders on every delta, cost scales with total visible items $O(N \\log N)$. ",
                        "Moving markdown views into a persistent LRU cache removes re-parsing.\n\n",
                        "- Checked `src/ui/live_layer.rs` and `vendor/gpui-pre/src/scene.rs`.\n",
                        "- Verified `src/ui/app/transcript.rs` keeps measured heights warm.\n\n",
                        "```rust\nfn replay_fast(scene: &mut Scene, base: &Scene) -> usize {\n",
                        "    scene.clone_prefix_from(base);\n    scene.quads.len() + scene.monochrome_sprites.len()\n}\n```\n\n",
                        "Next we isolate `composer_view`, `session_rail`, and `streaming_turn` so clean panes replay. ",
                        "Look at `src/ui/app/window_state.rs` too — avoiding sync disk writes removes switch spikes. ",
                        "With inline math $T = \\alpha + \\beta N$ cached per segment revision, ",
                        "each delta only touches the active streaming paragraph.\n\n",
                    ];

                    reset_counters();
                    let stream_start = Instant::now();
                    let mut chunk_idx = 0usize;
                    while stream_start.elapsed() < Duration::from_secs(5) {
                        let delta = chunks[chunk_idx % chunks.len()].to_string();
                        chunk_idx += 1;
                        let sid = stream_sid.clone();
                        let nid = stream_node_id.clone();
                        let _ = cx.update(|_, cx| {
                            app_entity.update(cx, |app, cx| {
                                let (changed, follow) = app.handle_agent_event_batched(
                                    AgentEvent::TextDelta {
                                        session_id: sid,
                                        node_id: nid,
                                        delta,
                                    },
                                    Instant::now(),
                                    cx,
                                );
                                if let Some(fsid) = follow {
                                    app.note_streaming_output_for_session(&fsid);
                                }
                                if changed {
                                    cx.notify();
                                }
                            });
                        });
                        sleep_ms(cx, 20).await;
                    }
                    let (samples, renders, d4) = take_counters();
                    let s4 = summarize(&samples, renders);
                    report.push_str(&format!(
                        "4. Reply streaming (5s):     cpu={:7.1} ms (draw={:7.1} anim={:5.2}) | total={:7.1} ms | frames={:4} (draws={:4} zero_draw={:4}) | mu_renders={:4} | p95={:.2} ms max={:.2} ms\n",
                        s4.cpu_ms, s4.draw_ms, s4.anim_ms, s4.total_ms, s4.frames, s4.draws, s4.zero_draw_presents, s4.mu_renders, s4.p95_cpu_ms, s4.max_cpu_ms
                    ));
                    report.push_str(&d4.fmt_line());

                    // End streaming run and remove synthetic streaming entry
                    let _ = cx.update(|_, cx| {
                        app_entity.update(cx, |app, cx| {
                            app.active_runs.remove(&stream_sid);
                            app.sessions[2].status = SessionStatus::Idle;
                            app.sessions[2].entries.pop();
                            app.activity.forget(&stream_sid);
                            cx.notify();
                        });
                    });
                    sleep_ms(cx, 350).await;

                    // -------------------------------------------------------
                    // 5. Going back to a long session (5 round-trips)
                    // -------------------------------------------------------
                    let mut long_cpu: Vec<f64> = Vec::new();
                    let mut long_max_frame: Vec<f64> = Vec::new();
                    let mut d5 = DiagSnap::default();
                    let mut d5_draws = 0usize;
                    let mut d5_zero = 0usize;
                    for _ in 0..5 {
                        let _ = cx.update(|_, cx| {
                            app_entity.update(cx, |app, cx| app.select_session(0, cx));
                        });
                        sleep_ms(cx, 200).await;
                        reset_counters();
                        let t_switch = Instant::now();
                        let _ = cx.update(|_, cx| {
                            app_entity.update(cx, |app, cx| app.select_session(1, cx));
                        });
                        let switch_call_ms = t_switch.elapsed().as_secs_f64() * 1000.0;
                        sleep_ms(cx, 250).await;
                        let (samples, _, d) = take_counters();
                        let sm = summarize(&samples, 0);
                        d5.add(d);
                        d5_draws += sm.draws;
                        d5_zero += sm.zero_draw_presents;
                        long_cpu.push(switch_call_ms + sm.cpu_ms);
                        long_max_frame.push(sm.max_cpu_ms);
                    }
                    long_cpu.sort_by(|a, b| a.total_cmp(b));
                    long_max_frame.sort_by(|a, b| a.total_cmp(b));
                    report.push_str(&format!(
                        "5. Back to long session:     total_cpu={:.1}-{:.1} ms (med={:.1} ms) | single_frame_max={:.1}-{:.1} ms (med={:.1} ms) | 5x(draws={} zero={})\n",
                        long_cpu[0],
                        long_cpu[long_cpu.len() - 1],
                        long_cpu[long_cpu.len() / 2],
                        long_max_frame[0],
                        long_max_frame[long_max_frame.len() - 1],
                        long_max_frame[long_max_frame.len() / 2],
                        d5_draws,
                        d5_zero,
                    ));
                    report.push_str(&d5.fmt_line());

                    // -------------------------------------------------------
                    // 6. Going back to the heaviest session (5 round-trips)
                    // -------------------------------------------------------
                    let mut heavy_cpu: Vec<f64> = Vec::new();
                    let mut heavy_max_frame: Vec<f64> = Vec::new();
                    let mut d6 = DiagSnap::default();
                    let mut d6_draws = 0usize;
                    let mut d6_zero = 0usize;
                    for _ in 0..5 {
                        let _ = cx.update(|_, cx| {
                            app_entity.update(cx, |app, cx| app.select_session(0, cx));
                        });
                        sleep_ms(cx, 200).await;
                        reset_counters();
                        let t_switch = Instant::now();
                        let _ = cx.update(|_, cx| {
                            app_entity.update(cx, |app, cx| app.select_session(2, cx));
                        });
                        let switch_call_ms = t_switch.elapsed().as_secs_f64() * 1000.0;
                        sleep_ms(cx, 250).await;
                        let (samples, _, d) = take_counters();
                        let sm = summarize(&samples, 0);
                        d6.add(d);
                        d6_draws += sm.draws;
                        d6_zero += sm.zero_draw_presents;
                        heavy_cpu.push(switch_call_ms + sm.cpu_ms);
                        heavy_max_frame.push(sm.max_cpu_ms);
                    }
                    heavy_cpu.sort_by(|a, b| a.total_cmp(b));
                    heavy_max_frame.sort_by(|a, b| a.total_cmp(b));
                    report.push_str(&format!(
                        "6. Back to heaviest session: total_cpu={:.1}-{:.1} ms (med={:.1} ms) | single_frame_max={:.1}-{:.1} ms (med={:.1} ms) | 5x(draws={} zero={})\n",
                        heavy_cpu[0],
                        heavy_cpu[heavy_cpu.len() - 1],
                        heavy_cpu[heavy_cpu.len() / 2],
                        heavy_max_frame[0],
                        heavy_max_frame[heavy_max_frame.len() - 1],
                        heavy_max_frame[heavy_max_frame.len() / 2],
                        d6_draws,
                        d6_zero,
                    ));
                    report.push_str(&d6.fmt_line());

                    // -------------------------------------------------------
                    // 7. Worst scroll hitch (80 steps on heaviest session)
                    // -------------------------------------------------------
                    sleep_ms(cx, 250).await;
                    reset_counters();
                    for step in 0..80 {
                        let dy = if step < 40 { 260.0f32 } else { -260.0f32 };
                        let _ = cx.update(|window, cx| {
                            app_entity.update(cx, |app, cx| {
                                let cur = app.flight_scroll_handle.offset();
                                let max_y: f32 = app.flight_scroll_handle.max_offset().y.into();
                                let cur_y: f32 = cur.y.into();
                                let next_y = (cur_y + dy).clamp(-max_y.max(0.0), 0.0);
                                app.flight_scroll_handle.set_offset(point(cur.x, px(next_y)));
                                let ev = ScrollEvent {
                                    position: point(px(640.), px(450.)),
                                    delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                                    modifiers: Modifiers::default(),
                                    touch_phase: TouchPhase::Moved,
                                    source: ScrollSource::default(),
                                };
                                app.on_transcript_user_scroll(&ev, window, cx);
                            });
                        });
                        sleep_ms(cx, 20).await;
                    }
                    let (samples, renders, d7) = take_counters();
                    let s7 = summarize(&samples, renders);
                    report.push_str(&format!(
                        "7. Worst scroll hitch (80x): max_cpu={:6.2} ms | p95_cpu={:5.2} ms | max_total={:6.2} ms | total_cpu={:6.1} ms | draws={:3} mu_renders={:3}\n",
                        s7.max_cpu_ms, s7.p95_cpu_ms, s7.max_total_ms, s7.cpu_ms, s7.draws, s7.mu_renders
                    ));
                    report.push_str(&d7.fmt_line());

                    // -------------------------------------------------------
                    // 8. Slow keystrokes (120 chars on heaviest session)
                    // -------------------------------------------------------
                    let _ = cx.update(|window, cx| {
                        app_entity.update(cx, |app, cx| {
                            app.pending_scroll_bottom = true;
                            app.flight_scroll_handle.scroll_to_bottom();
                            app.composer_input.update(cx, |s, cx| {
                                s.set_value("", window, cx);
                                s.focus(window, cx);
                            });
                            cx.notify();
                        });
                    });
                    sleep_ms(cx, 300).await;

                    let text = "Please optimize the rendering pipeline so typing in the composer stays completely responsive even inside huge sessions!!";
                    let mut key_cpu_ns: Vec<u64> = Vec::new();
                    let mut key_total_ns: Vec<u64> = Vec::new();
                    let mut key_mu_renders: u64 = 0;
                    let mut d8 = DiagSnap::default();

                    for ch in text.chars() {
                        let s_ch = ch.to_string();
                        reset_counters();
                        let _ = cx.update(|window, cx| {
                            app_entity.update(cx, |app, cx| {
                                app.composer_input.update(cx, |s, cx| {
                                    s.replace_text_in_range(None, &s_ch, window, cx);
                                });
                            });
                        });
                        sleep_ms(cx, 25).await;
                        let (samples, renders, d) = take_counters();
                        key_mu_renders += renders;
                        d8.add(d);
                        if !samples.is_empty() {
                            let cpu: u64 = samples
                                .iter()
                                .map(|s| s.draw_ns.saturating_add(s.anim_ns))
                                .sum();
                            let tot: u64 = samples
                                .iter()
                                .map(|s| s.draw_ns.saturating_add(s.anim_ns).saturating_add(s.present_ns))
                                .sum();
                            key_cpu_ns.push(cpu);
                            key_total_ns.push(tot);
                        }
                    }
                    key_cpu_ns.sort_unstable();
                    key_total_ns.sort_unstable();
                    report.push_str(&format!(
                        "8. Slow keystrokes (120x):   p95_cpu={:5.2} ms (p50={:5.2} ms max={:5.2} ms) | p95_total={:5.2} ms | mu_renders={}\n",
                        pct(&key_cpu_ns, 95),
                        pct(&key_cpu_ns, 50),
                        key_cpu_ns.last().copied().map(ns_to_ms).unwrap_or(0.0),
                        pct(&key_total_ns, 95),
                        key_mu_renders,
                    ));
                    report.push_str(&d8.fmt_line());

                    set_frame_bench_enabled(false);
                    let _ = std::fs::write(&out_file_clone, &report);
                    eprintln!("{report}");
                    let _ = std::fs::remove_dir_all(&cleanup_dir_clone);
                    let _ = cx.update(|_, cx| cx.quit());
                })
                .detach();

            shell
        })
        .expect("failed to open bench window");
    });
}
