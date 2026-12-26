//! Committed wire fixtures for the phone app (`mobile/mu_mobile/test/fixtures/`).
//!
//! Every snapshot is produced by the REAL serializer, so the Dart tests parse exactly what a
//! desktop sends. The files are compared byte for byte; run with `MU_UPDATE_FIXTURES=1` to
//! rewrite them after an intended change:
//!
//! `MU_UPDATE_FIXTURES=1 cargo test --locked --bin mu remote_cmds::fixtures`
//!
//! Two machine-dependent values are normalised (local time zone): `sessions[].updated_at` and
//! the `time` of prompt entries.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::Local;
use serde_json::{Value, json};

use super::super::remote_wire::{Attention, RemoteSnapshotCtx, REMOTE_BODY_CAP, REMOTE_COMMAND_CAP, REMOTE_SNAPSHOT_BUDGET};
use super::super::runtime_perf::serialize_remote_state_snapshot_json_ctx;
use super::super::{PendingQuestion, QuestionPromptItem};
use super::*;
use crate::model::{
    ActiveWorkerSnapshot, AgentNode, AgentRoleKind, ApprovalRequest, ChecklistItem,
    ChecklistStatus, EffortLevel, FileDiff, FlightEntry, ModelSpec, Provider, Session,
    SessionStatus, TokenUsage, ToolCallEntry, WorkerAction, WorkerActivity, WorkerRunStatus,
    WorkerWait,
};
use crate::quota::ProviderQuotas;
use crate::ui::activity::{ActivityLog, WorkerPhase};

const NOW_MS: u64 = 1_767_268_800_000; // 2026-01-01T12:00:00Z

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("mobile")
        .join("mu_mobile")
        .join("test")
        .join("fixtures")
}

/// Same data with every object's keys in sorted order (stable whatever the `Map` backend is).
fn canon(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for k in keys {
                out.insert(k.clone(), canon(&m[k]));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(canon).collect()),
        other => other.clone(),
    }
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(&canon(v)).unwrap();
    s.push('\n');
    s
}

/// Compares `v` with the committed fixture, or rewrites it when `MU_UPDATE_FIXTURES=1`.
fn check(name: &str, v: &Value) {
    let text = pretty(v);
    let path = fixtures_dir().join(name);
    if std::env::var("MU_UPDATE_FIXTURES").as_deref() == Ok("1") {
        std::fs::create_dir_all(fixtures_dir()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let on_disk = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| {
            panic!(
                "missing fixture {}; run with MU_UPDATE_FIXTURES=1 to create it",
                path.display()
            )
        })
        .replace("\r\n", "\n");
    assert!(
        on_disk == text,
        "fixture {name} drifted from what the serializer produces; if the change is intended \
         re-run with MU_UPDATE_FIXTURES=1 and update mobile/PROTOCOL.md"
    );
}

fn normalize(v: &mut Value) {
    for s in v["sessions"].as_array_mut().unwrap() {
        s["updated_at"] = json!("2026-01-01T12:00:00+00:00");
    }
    for e in v["active_session"]["entries"].as_array_mut().unwrap() {
        if e["kind"] == "prompt" {
            e["time"] = json!("12:00");
        }
    }
}

/// Replaces the local-time `time` of every prompt entry anywhere in `v`.
fn fix_times(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("kind") == Some(&json!("prompt")) && m.contains_key("time") {
                m.insert("time".into(), json!("12:00"));
            }
            for x in m.values_mut() {
                fix_times(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(fix_times),
        _ => {}
    }
}

// ---- builders -------------------------------------------------------------------------------

fn session(id: &str, title: &str) -> Session {
    let mut s = Session::new_blank(
        "C:/repo/demo".into(),
        "main".into(),
        AgentNode::default_chain(),
        1,
    );
    s.id = id.into();
    s.title = title.into();
    s
}

fn prompt(id: &str, text: &str) -> FlightEntry {
    FlightEntry::Prompt {
        id: id.into(),
        text: text.into(),
        timestamp: Local::now(),
        checkpoint: None,
        badge: None,
    }
}

fn note(text: &str, is_error: bool) -> FlightEntry {
    FlightEntry::SystemNote {
        text: text.into(),
        is_error,
    }
}

fn tool(verb: &str, target: &str) -> ToolCallEntry {
    ToolCallEntry {
        id: format!("tc-{verb}-{target}"),
        verb: verb.into(),
        target: target.into(),
        added: 0,
        removed: 0,
        lines: Vec::new(),
        expanded: false,
    }
}

struct Turn<'a> {
    id: &'a str,
    role: &'a str,
    kind: AgentRoleKind,
    model: ModelSpec,
    body: String,
    streaming: bool,
    thinking: bool,
    thought: &'a str,
    tools: Vec<ToolCallEntry>,
    tps: Option<f32>,
    duration: &'a str,
    tokens: (u64, u64),
}

impl<'a> Turn<'a> {
    fn lead(id: &'a str, body: &str) -> Self {
        Turn {
            id,
            role: "Orchestrator",
            kind: AgentRoleKind::Lead,
            model: ModelSpec::opus(),
            body: body.into(),
            streaming: false,
            thinking: false,
            thought: "",
            tools: Vec::new(),
            tps: None,
            duration: "12.4s",
            tokens: (1200, 350),
        }
    }

    fn worker(id: &'a str, role: &'a str, body: &str) -> Self {
        Turn {
            role,
            kind: AgentRoleKind::Worker,
            model: ModelSpec::sonnet(),
            ..Self::lead(id, body)
        }
    }

    fn build(self) -> FlightEntry {
        FlightEntry::AgentTurn {
            id: self.id.into(),
            role: self.role.into(),
            kind: self.kind,
            model: self.model,
            effort: EffortLevel::Medium,
            ultracode: false,
            worker_badge: None,
            body: self.body,
            duration_label: self.duration.into(),
            tokens: TokenUsage {
                input_tokens: self.tokens.0,
                output_tokens: self.tokens.1,
                cache_read_tokens: 0,
            },
            tokens_per_sec: self.tps,
            tools: self.tools,
            streaming: self.streaming,
            thinking: self.thinking,
            thinking_ms: if self.thinking { 2300 } else { 0 },
            thinking_started_at: None,
            thought_text: self.thought.into(),
            details_expanded: false,
            parsed_segments: Vec::new(),
            parsed_body_len: 0,
        }
    }
}

fn worker_row(id: &str, role: &str, status: WorkerRunStatus, with_activity: bool) -> ActiveWorkerSnapshot {
    let activity = if with_activity {
        WorkerActivity {
            phase: WorkerWait::Tool,
            tool: "Edit".into(),
            arg: "src/ui/settings.rs".into(),
            tool_started_ms: NOW_MS - 1_800,
            phase_started_ms: NOW_MS - 1_800,
            started_ms: NOW_MS - 9_000,
            last_event_ms: NOW_MS - 400,
            steps: 7,
            model_ms: 4_200,
            tool_ms: 3_100,
            recent: (0..7)
                .map(|i| WorkerAction {
                    tool: "Read".into(),
                    arg: format!("src/file{i}.rs"),
                    ok: i != 3,
                    ms: 100 + i as u64 * 10,
                })
                .collect(),
            slowest: (0..5)
                .map(|i| WorkerAction {
                    tool: "Bash".into(),
                    arg: format!("cargo check {i}"),
                    ok: true,
                    ms: 3_000 - i as u64 * 100,
                })
                .collect(),
        }
    } else {
        WorkerActivity::default()
    };
    ActiveWorkerSnapshot {
        task_id: None,
        waits_for: None,
        id: id.into(),
        index: 0,
        role: role.into(),
        model_name: "Claude Sonnet 5.6".into(),
        provider: Provider::Anthropic,
        effort_label: "Med".into(),
        sandbox: "main".into(),
        task: format!("{role}: update the settings page"),
        status,
        preview: "Editing src/ui/settings.rs".into(),
        full_output: "full output".into(),
        tokens: TokenUsage {
            input_tokens: 2_000,
            output_tokens: 450,
            cache_read_tokens: 0,
        },
        duration_ms: 9_000,
        worktree_path: None,
        folder: None,
        changed_files: vec!["src/ui/settings.rs".into()],
        expanded: false,
        activity,
    }
}

fn diff(path: &str, added: usize, removed: usize) -> FileDiff {
    FileDiff {
        path: path.into(),
        added,
        removed,
        lines: Vec::new(),
    }
}

struct Scene<'a> {
    sessions: Vec<Session>,
    running: Vec<&'a str>,
    approvals_queued: usize,
    question: Option<PendingQuestion>,
    log: Option<ActivityLog>,
    base: Instant,
    now_off_ms: u64,
    queued: usize,
    bypass: bool,
    attention: Attention,
    question_sids: Vec<&'a str>,
}

impl<'a> Scene<'a> {
    fn new(sessions: Vec<Session>) -> Self {
        Scene {
            sessions,
            running: Vec::new(),
            approvals_queued: 0,
            question: None,
            log: None,
            base: Instant::now(),
            now_off_ms: 0,
            queued: 0,
            bypass: false,
            attention: Attention::default(),
            question_sids: Vec::new(),
        }
    }

    fn json_string(&self) -> String {
        let q_sids = self.question_sids.clone();
        let question_of = move |id: &str| q_sids.contains(&id).then(|| "Which database?".to_string());
        let ctx = RemoteSnapshotCtx {
            queued: self.queued,
            activity: self.log.as_ref(),
            question_of: &question_of,
            now: self.base + Duration::from_millis(self.now_off_ms),
            now_ms: NOW_MS,
            bypass: self.bypass,
            attention: Some(&self.attention),
            ..RemoteSnapshotCtx::bare()
        };
        let running = self.running.clone();
        let mut cache = None;
        serialize_remote_state_snapshot_json_ctx(
            &self.sessions,
            &self.sessions[0],
            |id| running.contains(&id),
            false,
            self.approvals_queued,
            self.question.as_ref(),
            &ProviderQuotas::default(),
            false,
            &mut cache,
            true,
            &ctx,
        )
    }

    fn value(&self) -> Value {
        let mut v: Value = serde_json::from_str(&self.json_string()).unwrap();
        normalize(&mut v);
        v
    }
}

fn other_sessions() -> Vec<Session> {
    let mut pinned = session("sess-pinned", "Release checklist");
    pinned.pinned = true;
    pinned.status = SessionStatus::Done;
    let mut archived = session("sess-archived", "Old experiment");
    archived.archived = true;
    vec![pinned, archived]
}

fn with_others(active: Session) -> Vec<Session> {
    let mut v = vec![active];
    v.extend(other_sessions());
    v
}

fn lead_log(base: Instant) -> ActivityLog {
    let t = |ms: u64| base + Duration::from_millis(ms);
    let mut log = ActivityLog::new(base);
    log.stage_started(0, "lead", "Orchestrator", "Claude Opus 5.6", Provider::Anthropic, t(0));
    log.text("lead", t(1_500));
    log
}

// ---- scenes ---------------------------------------------------------------------------------

fn idle_scene() -> Scene<'static> {
    let mut s = session("sess-idle", "Fix login redirect");
    s.entries.push(prompt("p-1", "Why does the login page redirect in a loop?"));
    let mut t = Turn::lead(
        "t-1",
        "The redirect loop comes from `auth.rs`: the guard re-enters `/login`.\n\n```rust\nif path != \"/login\" { redirect(\"/login\") }\n```\n",
    );
    t.tools = vec![tool("Read", "src/auth.rs"), tool("Grep", "redirect(")];
    t.tps = Some(41.27);
    s.entries.push(t.build());
    s.entries.push(note("Context compacted", false));
    s.last_turn_context_tokens = 42_000;
    Scene::new(with_others(s))
}

fn running_scene() -> Scene<'static> {
    let mut s = session("sess-running", "Refactor settings page");
    s.status = SessionStatus::Running;
    s.entries.push(prompt("p-1", "Refactor the settings page and add tests"));
    let mut lead = Turn::lead(
        "t-lead",
        "I'll split the page into three components.\n\n```rust\nfn main() {}\n```\n",
    );
    lead.streaming = true;
    lead.thinking = true;
    lead.thought = "Plan: split the page, move state into a store, then add tests.";
    lead.tools = vec![tool("Read", "src/ui/settings.rs"), tool("Grep", "SettingsPage")];
    lead.tps = Some(38.46);
    lead.duration = "live";
    lead.tokens = (4_200, 810);
    s.entries.push(lead.build());
    let mut w0 = Turn::worker("t-lead~dw1-0", "Coder", "Editing src/ui/settings.rs ...");
    w0.streaming = true;
    w0.tools = vec![tool("Read", "src/ui/settings.rs"), tool("Edit", "src/ui/settings.rs")];
    w0.duration = "live";
    s.entries.push(w0.build());
    let mut w1 = Turn::worker("t-lead~dw1-1", "Tester", "cargo test failed with 3 errors.");
    w1.tools = vec![tool("Bash", "cargo test")];
    s.entries.push(w1.build());
    s.entries.push(note("Subagent failed: cargo test exited with code 101", true));
    s.checklist = vec![
        ChecklistItem {
            title: "Read the settings page".into(),
            status: ChecklistStatus::Done,
        },
        ChecklistItem {
            title: "Split into components".into(),
            status: ChecklistStatus::InProgress,
        },
        ChecklistItem {
            title: "Run the tests".into(),
            status: ChecklistStatus::Failed,
        },
        ChecklistItem {
            title: "Update the docs".into(),
            status: ChecklistStatus::Pending,
        },
    ];
    s.active_workers = vec![
        worker_row("w1", "Coder", WorkerRunStatus::Running, true),
        worker_row("w2", "Tester", WorkerRunStatus::Failed, true),
    ];
    s.diffs = vec![
        diff("src/ui/settings.rs", 120, 80),
        diff("src/ui/settings_store.rs", 64, 0),
        diff("README.md", 2, 1),
    ];
    s.last_turn_context_tokens = 123_456;

    let mut sc = Scene::new(with_others(s));
    sc.sessions[1].status = SessionStatus::NeedsApproval;
    sc.running = vec!["sess-running"];
    sc.queued = 1;
    sc.base = Instant::now();
    sc.now_off_ms = 7_000;
    let base = sc.base;
    let t = |ms: u64| base + Duration::from_millis(ms);
    let mut log = lead_log(base);
    log.tool("lead", Some("c1"), "Read", "src/ui/settings.rs", t(2_200));
    log.tool_end("lead", "c1", t(2_600));
    log.tool("lead", Some("c2"), "Workers", "2 tasks", t(3_200));
    log.worker_status("w1", "Coder", "Claude Sonnet 5.6", Provider::Anthropic, WorkerPhase::Running, t(3_300));
    log.worker_status("w2", "Tester", "Claude Sonnet 5.6", Provider::Anthropic, WorkerPhase::Queued, t(3_300));
    log.tool("w1", Some("c3"), "Edit", "src/ui/settings.rs", t(4_100));
    log.tool_end("w1", "c3", t(4_800));
    log.worker_status("w2", "Tester", "Claude Sonnet 5.6", Provider::Anthropic, WorkerPhase::Running, t(4_900));
    log.tool("w2", Some("c4"), "Bash", "cargo test", t(5_200));
    log.tool_end("w2", "c4", t(6_000));
    log.worker_status("w2", "Tester", "Claude Sonnet 5.6", Provider::Anthropic, WorkerPhase::Failed, t(6_100));
    sc.log = Some(log);
    sc.attention = Attention {
        seq: 4,
        kind: Some("run_finished"),
        session_id: "sess-pinned".into(),
        title: "Release checklist".into(),
        text: "All 12 items checked off.".into(),
        ..Attention::default()
    };
    sc.question_sids = vec!["sess-pinned"];
    sc
}

fn approval_scene() -> Scene<'static> {
    let mut s = session("sess-approval", "Clean the build folder");
    s.status = SessionStatus::NeedsApproval;
    s.entries.push(prompt("p-1", "Delete the build output and rebuild"));
    let mut t = Turn::lead("t-1", "I need to remove the old build output first.");
    t.streaming = true;
    t.duration = "live";
    s.entries.push(t.build());
    s.pending_approval = Some(ApprovalRequest {
        id: "req-7f3a".into(),
        title: "Run a shell command".into(),
        command: "rm -rf build && cargo build --release".into(),
        dangerous: true,
        origin: String::new(),
    });
    let mut sc = Scene::new(with_others(s));
    sc.running = vec!["sess-approval"];
    sc.approvals_queued = 2;
    sc.bypass = true;
    sc.now_off_ms = 3_500;
    let base = sc.base;
    let mut log = lead_log(base);
    log.tool("lead", Some("c1"), "Bash", "rm -rf build", base + Duration::from_millis(2_000));
    log.approval_start(base + Duration::from_millis(2_100));
    sc.log = Some(log);
    sc.attention = Attention {
        seq: 5,
        kind: Some("approval"),
        session_id: "sess-approval".into(),
        title: "Clean the build folder".into(),
        text: "Run a shell command".into(),
        ..Attention::default()
    };
    sc
}

fn question_scene() -> Scene<'static> {
    let mut s = session("sess-question", "Pick a database");
    s.status = SessionStatus::Running;
    s.entries.push(prompt("p-1", "Set up persistence for the app"));
    let mut t = Turn::lead("t-1", "I have a few questions before I start.");
    t.streaming = true;
    t.duration = "live";
    s.entries.push(t.build());
    let mut sc = Scene::new(with_others(s));
    sc.running = vec!["sess-question"];
    sc.question_sids = vec!["sess-question"];
    sc.question = Some(PendingQuestion {
        id: "q-1".into(),
        asked_at: Instant::now(),
        items: vec![
            QuestionPromptItem {
                question: "Which database?".into(),
                header: String::new(),
                descriptions: Vec::new(),
                pictures: Vec::new(),
                recommended: None,
                options: vec!["SQLite".into(), "Postgres".into()],
                multi_select: false,
                selected: Vec::new(),
                custom_answer: String::new(),
            },
            QuestionPromptItem {
                question: "Which extras should I add?".into(),
                header: String::new(),
                descriptions: Vec::new(),
                pictures: Vec::new(),
                recommended: None,
                options: vec!["Migrations".into(), "Seed data".into(), "Backups".into()],
                multi_select: true,
                selected: Vec::new(),
                custom_answer: String::new(),
            },
        ],
        active_idx: 0,
        reply: None,
        secret: None,
    });
    sc.attention = Attention {
        seq: 6,
        kind: Some("question"),
        session_id: "sess-question".into(),
        title: "Pick a database".into(),
        text: "Which database?".into(),
        ..Attention::default()
    };
    sc
}

/// `n` bytes of deterministic multi-line text.
fn filler(n: usize) -> String {
    let mut s = String::with_capacity(n + 64);
    let mut i = 0;
    while s.len() < n {
        s.push_str(&format!("line {i:05}: the quick brown fox jumps over the lazy dog\n"));
        i += 1;
    }
    s.truncate(n);
    s
}

fn big_scene() -> Scene<'static> {
    let mut s = session("sess-big", "Long outputs");
    s.entries.push(prompt("p-1", "Dump everything"));
    let mut big = Turn::lead("t-big", &filler(REMOTE_BODY_CAP + 6_000));
    big.thought = "thinking about a very long answer";
    s.entries.push(big.build());
    s.entries.push(prompt("p-2", "And a medium one"));
    s.entries.push(Turn::lead("t-mid", &filler(30_000)).build());
    let mut w = Turn::worker("t-big~dw1-0", "Coder", &filler(10_000));
    w.tools = vec![tool("Read", "src/a.rs"), tool("Edit", "src/a.rs")];
    s.entries.push(w.build());
    Scene::new(with_others(s))
}

// ---- tests ----------------------------------------------------------------------------------

#[test]
fn fixture_snapshot_idle() {
    let v = idle_scene().value();
    assert_eq!(v["active_session"]["lead"], Value::Null);
    assert_eq!(v["active_session"]["activity"], Value::Null);
    check("snapshot_idle.json", &v);
}

#[test]
fn fixture_snapshot_running() {
    let v = running_scene().value();
    let a = &v["active_session"];
    assert_eq!(a["lead"]["wait"], "workers");
    assert_eq!(a["delegated"].as_array().unwrap().len(), 2);
    assert_eq!(a["delegated"][1]["error"], "cargo test exited with code 101");
    assert_eq!(a["active_workers"].as_array().unwrap().len(), 2);
    assert_eq!(a["queued"], 1);
    assert!(a["entries"].as_array().unwrap().iter().all(|e| {
        e["id"].as_str().is_none_or(|id| !id.contains("~dw")) && e["kind"] != "note"
    }));
    check("snapshot_running.json", &v);
}

#[test]
fn fixture_snapshot_approval() {
    let v = approval_scene().value();
    assert_eq!(v["active_session"]["pending_approval"]["dangerous"], true);
    assert_eq!(v["active_session"]["pending_approval_queued"], 2);
    assert_eq!(v["active_session"]["lead"]["wait"], "approval");
    assert_eq!(v["bypass"], true);
    check("snapshot_approval.json", &v);
}

#[test]
fn fixture_snapshot_question() {
    let v = question_scene().value();
    assert_eq!(v["active_session"]["pending_question"]["items"].as_array().unwrap().len(), 2);
    let me = v["sessions"].as_array().unwrap().iter().find(|r| r["id"] == "sess-question").unwrap();
    assert_eq!(me["needs_input"], true);
    check("snapshot_question.json", &v);
}

#[test]
fn fixture_snapshot_big() {
    let sc = big_scene();
    let v = sc.value();
    let entries = v["active_session"]["entries"].as_array().unwrap();
    let big = entries.iter().find(|e| e["id"] == "t-big").unwrap();
    assert_eq!(big["body_truncated"], true);
    assert_eq!(big["body"].as_str().unwrap().len(), REMOTE_BODY_CAP);
    assert_eq!(big["body_len"], REMOTE_BODY_CAP + 6_000);
    // The tail is kept: the last line of the original body is the last line here.
    let full = filler(REMOTE_BODY_CAP + 6_000);
    assert!(full.ends_with(big["body"].as_str().unwrap()));
    let mid = entries.iter().find(|e| e["id"] == "t-mid").unwrap();
    assert_eq!(mid["body_truncated"], false);
    let d = &v["active_session"]["delegated"][0];
    assert_eq!(d["body_len"], 10_000);
    assert_eq!(d["body_tail"].as_str().unwrap().len(), 4 * 1024);
    check("snapshot_big.json", &v);
    let size = pretty(&v).len();
    assert!(size < 300 * 1024, "snapshot_big.json is {size} bytes");
}

#[test]
fn fixture_welcome() {
    check(
        "welcome.json",
        &crate::remote::welcome_value("Studio-PC", "7f1c2d3e4a5b6c7d", NOW_MS as i64),
    );
}

#[test]
fn fixture_replies() {
    let mut s = session("sess-r", "Replies");
    s.entries.push(prompt("p-1", "hello"));
    s.entries.push(Turn::lead("t-1", "hi").build());
    s.entries.push(prompt("p-2", "more"));
    s.entries.push(Turn::lead("t-2", "ok").build());
    s.active_workers.push(worker_row("w1", "Coder", WorkerRunStatus::Running, false));
    let mut sessions = vec![s.clone()];

    let no_bypass = ApproveReq {
        approved: true,
        apply_bypass: false,
        bypass_ignored: false,
    };
    let confirmed = ApproveReq {
        approved: true,
        apply_bypass: true,
        bypass_ignored: false,
    };
    let ignored = ApproveReq {
        approved: true,
        apply_bypass: false,
        bypass_ignored: true,
    };
    let pending = Some("req-1");
    let ask = json!({"approved": true, "request_id": "req-1", "bypass": true});
    let rename_err = apply_rename(&mut sessions, "sess-r", "   ").unwrap_err();
    let renamed = apply_rename(&mut sessions, "sess-r", "  New   title ").unwrap();
    let too_big = json!({"base64_data": "A".repeat(MAX_ATTACHMENTS_TOTAL / 3 * 4 + 8)});
    let mut stage_sess = s.clone();
    let stage_ok = apply_stage_model(
        &mut stage_sess,
        &ModelSpec::catalog(),
        false,
        &json!({"stage": 0, "model_id": "sonnet", "effort": "high"}),
    );

    let replies = json!({
        "state": "see snapshot_*.json (the reply is the snapshot itself)",
        "select_session_ok": {"ok": true, "state": idle_scene().value()},
        "select_session_missing": {"ok": false, "error": "Session not found"},
        "send_prompt_started": {"ok": true, "started": true},
        "send_prompt_queued": {"ok": true, "queued": true, "steered": false},
        "send_prompt_empty": {"ok": false, "error": "Empty prompt"},
        "send_prompt_too_much": err_reply(&check_attachments_total(&[too_big]).unwrap_err()),
        "upload_file_ok": {
            "ok": true,
            "path": "C:/Users/me/.mu/mobile-uploads/20260101-120000-000-a1b2c3-photo.png",
            "name": "photo.png",
            "size": 2048,
            "is_image": true,
            "mime_type": "image/png",
        },
        "stop_ok": ok_reply(),
        "continue_started": {"ok": true, "started": true},
        "cancel_worker_ok": ok_reply(),
        "answer_question_ok": ok_reply(),
        "answer_question_none": {"ok": false, "error": "No pending question"},
        "approve_ok": approve_reply(&no_bypass),
        "approve_bypass_confirmed": approve_reply(&confirmed),
        "approve_bypass_ignored": approve_reply(&ignored),
        "approve_bypass_needs_confirm": approve_precheck(&ask, pending).unwrap_err(),
        "approve_request_id_required": approve_precheck(&json!({"approved": true}), pending).unwrap_err(),
        "approve_stale": approve_precheck(&json!({"approved": true, "request_id": "old"}), pending).unwrap_err(),
        "approve_none_pending": approve_precheck(&json!({"approved": true, "request_id": "r"}), None).unwrap_err(),
        "approve_too_fresh": {"ok": false, "error": "approval_too_fresh"},
        "set_bypass_off_ok": bypass_off_reply(),
        "set_bypass_on_refused": set_bypass_check(&json!({"on": true})).unwrap_err(),
        "session_mismatch": session_guard("send_prompt", &json!({"session_id": "other"}), "sess-r").unwrap(),
        "unknown_action": unknown_action_reply("mu_control"),
        "rename_ok": rename_reply(&renamed),
        "rename_empty_title": err_reply(rename_err),
        "rename_not_found": err_reply("session_not_found"),
        "pin_ok": pin_reply(true),
        "archive_ok": archive_reply(true),
        "archive_only_visible": err_reply("cannot_archive_only_visible_session"),
        "compact_ok": ok_reply(),
        "compact_run_active": err_reply("run_active"),
        "set_plan_mode_ok": plan_reply(true),
        "worker_output_ok": worker_output_reply(&s, "w1"),
        "worker_output_not_found": worker_output_reply(&s, "nope"),
        "entries_before_ok": entries_before_reply(&s, &json!({"id": "p-2", "limit": 40})),
        "entries_before_not_found": entries_before_reply(&s, &json!({"id": "nope"})),
        "models": models_reply(&ModelSpec::catalog()),
        "set_stage_model_ok": stage_ok,
        "set_stage_model_run_active": apply_stage_model(&mut stage_sess, &ModelSpec::catalog(), true, &json!({"stage": 0, "model_id": "sonnet", "effort": "low"})),
        "set_stage_model_unknown_model": apply_stage_model(&mut stage_sess, &ModelSpec::catalog(), false, &json!({"stage": 0, "model_id": "nope", "effort": "low"})),
        "set_stage_model_unknown_effort": apply_stage_model(&mut stage_sess, &ModelSpec::catalog(), false, &json!({"stage": 0, "model_id": "sonnet", "effort": "nope"})),
        "set_stage_model_stage_not_found": apply_stage_model(&mut stage_sess, &ModelSpec::catalog(), false, &json!({"stage": 99, "model_id": "sonnet", "effort": "low"})),
    });
    let mut replies = replies;
    fix_times(&mut replies);
    check("replies.json", &replies);
}

// ---- behaviour the fixtures also rely on ------------------------------------------------------

#[test]
fn snapshot_budget_drops_the_oldest_entries() {
    let mut s = session("sess-budget", "Budget");
    for i in 0..40 {
        s.entries.push(Turn::lead(&format!("t-{i:02}"), &filler(REMOTE_BODY_CAP)).build());
    }
    let sc = Scene::new(vec![s]);
    let json_line = sc.json_string();
    assert!(json_line.len() <= REMOTE_SNAPSHOT_BUDGET, "{} bytes", json_line.len());
    let v: Value = serde_json::from_str(&json_line).unwrap();
    let a = &v["active_session"];
    assert_eq!(a["truncated_older"], true);
    let entries = a["entries"].as_array().unwrap();
    assert!(entries.len() < 40 && entries.len() > 10, "{}", entries.len());
    // The NEWEST entries survive.
    assert_eq!(entries.last().unwrap()["id"], "t-39");
    let first_kept: usize = entries[0]["id"].as_str().unwrap()[2..].parse().unwrap();
    assert_eq!(first_kept, 40 - entries.len());
    // A small snapshot is never marked.
    let small = idle_scene().value();
    assert_eq!(small["active_session"]["truncated_older"], false);
}

#[test]
fn pathological_snapshot_never_exceeds_the_budget() {
    let mut s = session("sess-evil", &"T".repeat(3_000_000));
    s.branch = "b".repeat(2_000_000);
    s.pending_approval = Some(ApprovalRequest {
        id: "req-evil".into(),
        title: "t".repeat(2_000_000),
        command: "c".repeat(4_000_000),
        dangerous: false,
        origin: "o".repeat(2_000_000),
    });
    // One giant entry with huge tool args, plus more entries around it.
    let mut t = Turn::lead("t-giant", &filler(REMOTE_BODY_CAP * 4));
    t.thought = "x";
    t.tools = (0..3_000).map(|i| tool(&"v".repeat(5_000), &format!("{i}{}", "a".repeat(100_000)))).collect();
    s.entries.push(prompt("p-0", &"P".repeat(2_000_000)));
    s.entries.push(t.build());
    s.entries.push(note(&"N".repeat(2_000_000), false));
    let mut sc = Scene::new(vec![s]);
    sc.question_sids = vec!["sess-evil"];
    sc.question = Some(PendingQuestion {
        id: "q-1".into(),
        asked_at: Instant::now(),
        items: (0..400)
            .map(|_| QuestionPromptItem {
                question: "Q".repeat(500_000),
                header: String::new(),
                descriptions: Vec::new(),
                pictures: Vec::new(),
                recommended: None,
                options: (0..50).map(|_| "o".repeat(100_000)).collect(),
                multi_select: false,
                selected: Vec::new(),
                custom_answer: String::new(),
            })
            .collect(),
        active_idx: 0,
        reply: None,
        secret: None,
    });
    let line = sc.json_string();
    assert!(line.len() <= REMOTE_SNAPSHOT_BUDGET, "{} bytes", line.len());
    let v: Value = serde_json::from_str(&line).expect("still valid JSON");
    let a = &v["active_session"];
    assert_eq!(a["id"], "sess-evil");
    assert_eq!(a["pending_approval"]["id"], "req-evil");
    // The command is cut only past the length the phone may approve, and says so.
    let command = a["pending_approval"]["command"].as_str().unwrap();
    assert!(command.len() > REMOTE_COMMAND_CAP && command.len() < REMOTE_COMMAND_CAP + 64);
    assert!(command.ends_with("[cut: approve this on the desktop]"));
    assert!(v["sessions"].is_array());
    // A single giant entry on its own is capped per entry and still sent.
    let mut one = session("sess-one-giant", "G");
    let mut t = Turn::lead("t-0", &filler(REMOTE_BODY_CAP * 4));
    t.thought = "x";
    t.tools = (0..3_000).map(|i| tool("Read", &format!("{i}{}", "a".repeat(100_000)))).collect();
    one.entries.push(t.build());
    let line = Scene::new(vec![one]).json_string();
    assert!(line.len() <= REMOTE_SNAPSHOT_BUDGET, "{} bytes", line.len());
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["active_session"]["entries"].as_array().unwrap().len(), 1);
}

#[test]
fn one_oversized_entry_is_still_sent() {
    let mut s = session("sess-one", "One");
    let mut t = Turn::lead("t-0", &filler(REMOTE_BODY_CAP));
    t.thought = "x";
    s.entries.push(t.build());
    let v = Scene::new(vec![s]).value();
    assert_eq!(v["active_session"]["entries"].as_array().unwrap().len(), 1);
    assert_eq!(v["active_session"]["truncated_older"], false);
}

#[test]
fn sessions_are_capped_pinned_first_and_keep_the_active_one() {
    let mut all: Vec<Session> = (0..80)
        .map(|i| session(&format!("s{i:02}"), &format!("Session {i}")))
        .collect();
    // 65 pinned sessions push the (unpinned) active one, index 0, beyond the cap of 60.
    for s in all.iter_mut().skip(1).take(65) {
        s.pinned = true;
    }
    let v = Scene::new(all).value();
    let rows = v["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 60);
    assert_eq!(rows[0]["id"], "s01");
    assert_eq!(rows[0]["pinned"], true);
    assert_eq!(rows[58]["id"], "s59");
    assert_eq!(rows[59]["id"], "s00", "the active session always stays in the list");
    assert_eq!(rows.iter().filter(|r| r["pinned"] == true).count(), 59);
    // Without pins the list keeps the desktop's (most recent first) order.
    let plain: Vec<Session> = (0..70).map(|i| session(&format!("p{i:02}"), "t")).collect();
    let v = Scene::new(plain).value();
    let rows = v["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 60);
    assert_eq!(rows[0]["id"], "p00");
    assert_eq!(rows[59]["id"], "p59");
}

#[test]
fn session_rows_carry_status_flags() {
    let v = running_scene().value();
    let rows = v["sessions"].as_array().unwrap();
    // Pinned sessions come first.
    assert_eq!(rows[0]["id"], "sess-pinned");
    let me = rows.iter().find(|r| r["id"] == "sess-running").unwrap();
    assert_eq!(me["status"], "running");
    assert_eq!(me["running"], true);
    let pinned = rows.iter().find(|r| r["id"] == "sess-pinned").unwrap();
    assert_eq!(pinned["pinned"], true);
    assert_eq!(pinned["needs_input"], true);
    assert_eq!(pinned["status"], "needs_approval");
    let archived = rows.iter().find(|r| r["id"] == "sess-archived").unwrap();
    assert_eq!(archived["archived"], true);
    assert_eq!(archived["status"], "idle");
}

#[test]
fn delegated_bubbles_are_newest_wave_first_and_capped() {
    let mut s = session("sess-d", "Delegation");
    s.entries.push(prompt("p-1", "go"));
    for wave in 1..=5usize {
        for idx in 0..3usize {
            let id = format!("lead~dw{wave}-{idx}");
            s.entries.push(Turn::worker(&id, "Coder", &format!("w{wave}.{idx}")).build());
        }
    }
    let v = Scene::new(vec![s]).value();
    let d = v["active_session"]["delegated"].as_array().unwrap();
    assert_eq!(d.len(), 8);
    assert_eq!(d[0]["wave"], 5);
    assert_eq!(d[0]["idx"], 0);
    assert_eq!(d[0]["parent_id"], "lead");
    assert_eq!(d[2]["idx"], 2);
    assert_eq!(d[3]["wave"], 4);
    assert_eq!(d[7]["wave"], 3);
    // None of them leak into `entries`.
    let entries = v["active_session"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
}

#[test]
fn live_snapshot_has_lead_activity_and_worker_extras() {
    let v = running_scene().value();
    let a = &v["active_session"];
    let lead = &a["lead"];
    assert_eq!(lead["wait"], "workers");
    assert_eq!(lead["elapsed_ms"], 7_000);
    let act = &a["activity"];
    assert_eq!(act["finished"], false);
    let tracks = act["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[0]["role"], "lead");
    assert_eq!(tracks[1]["role"], "worker");
    assert_eq!(tracks[2]["outcome"], "failed");
    assert!(act["tools"].as_array().unwrap().len() >= 4);
    let w = &a["active_workers"][0];
    assert_eq!(w["provider"], "claude");
    assert_eq!(w["tokens"], 2_450);
    assert_eq!(w["activity"]["phase"], "tool");
    assert_eq!(w["activity"]["recent"].as_array().unwrap().len(), 5);
    assert_eq!(w["activity"]["slowest"].as_array().unwrap().len(), 3);
    // A worker that reported nothing has no `activity` key.
    let mut s = session("s", "t");
    s.active_workers.push(worker_row("w", "Coder", WorkerRunStatus::Running, false));
    let v = Scene::new(vec![s]).value();
    assert!(v["active_session"]["active_workers"][0].get("activity").is_none());
    // Diff summary.
    assert_eq!(a["diff"]["files"], 3);
    assert_eq!(a["diff"]["added"], 186);
    assert_eq!(a["diff"]["removed"], 81);
    assert_eq!(a["diff"]["top"][0]["path"], "src/ui/settings.rs");
}

#[test]
fn snapshot_announces_proto_caps_clock_and_bypass() {
    let v = idle_scene().value();
    assert_eq!(v["proto"], 2);
    assert_eq!(v["server_now_ms"], NOW_MS);
    assert!(v["caps"].as_array().unwrap().iter().any(|c| c == "attention"));
    assert_eq!(v["bypass"], false);
    assert_eq!(v["attention"]["seq"], 0);
    assert_eq!(v["attention"]["kind"], Value::Null);
    // `server_now_ms` stays the last key (the push dedup hash relies on it).
    let line = idle_scene().json_string();
    let pos = line.rfind(",\"server_now_ms\":").unwrap();
    assert!(line[pos..].find('}').unwrap() == line[pos..].len() - 1);
}
