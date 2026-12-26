use std::time::Instant;

use chrono::Local;
use serde_json::{Value, json};

use super::super::QuestionPromptItem;
use super::super::remote_wire::{CheckWire, REMOTE_SNAPSHOT_BUDGET, RemoteSnapshotCtx};
use super::super::runtime_perf::{question_wire, serialize_remote_state_snapshot_json_ctx};
use super::*;
use crate::model::{
    AgentNode, ApprovalRequest, DiffLine, FileDiff, FlightEntry, ImageAttachment,
};
use crate::quota::ProviderQuotas;

fn session(id: &str) -> Session {
    let mut s = Session::new_blank(
        "C:/repo/demo".into(),
        "main".into(),
        AgentNode::default_chain(),
        1,
    );
    s.id = id.into();
    s
}

fn approval(command: &str) -> Option<ApprovalRequest> {
    Some(ApprovalRequest {
        id: "req-1".into(),
        title: "Run".into(),
        command: command.into(),
        dangerous: false,
        origin: String::new(),
    })
}

fn question(id: &str, option: &str) -> PendingQuestion {
    PendingQuestion {
        id: id.into(),
        asked_at: Instant::now(),
        items: vec![QuestionPromptItem {
            question: "Which?".into(),
            header: String::new(),
            descriptions: Vec::new(),
            pictures: Vec::new(),
            recommended: None,
            options: vec![option.into()],
            multi_select: false,
            selected: Vec::new(),
            custom_answer: String::new(),
        }],
        active_idx: 0,
        reply: None,
        secret: None,
    }
}

fn ids(v: &[Session]) -> Vec<&str> {
    v.iter().map(|s| s.id.as_str()).collect()
}

#[test]
fn targeting_another_session_keeps_the_desktop_selection_across_a_reorder() {
    // The desktop shows "a"; a phone sends to "c", which moves to the top.
    let mut v = vec![session("a"), session("b"), session("c")];
    let old_idx = 0;
    let target = v.remove(2);
    v.insert(0, target);
    assert_eq!(ids(&v), ["c", "a", "b"]);
    assert_eq!(v[restored_idx(&v, "a", old_idx, 3)].id, "a");
    // The desktop was showing the draft (past the end): it still is.
    assert_eq!(restored_idx(&v, "draft", 3, 3), 3);
    // Empty list: the draft.
    assert_eq!(restored_idx(&[], "draft", 0, 0), 0);
    // The desktop's session vanished meanwhile: stay in range.
    assert_eq!(restored_idx(&v, "gone", 2, 3), 2);
}

#[test]
fn the_shown_session_follows_the_view_only_while_it_exists() {
    let v = vec![session("a"), session("b")];
    assert_eq!(shown_id(&v, None, "a"), "a");
    assert_eq!(shown_id(&v, Some("b"), "a"), "b");
    assert_eq!(shown_id(&v, Some("deleted"), "a"), "a");
}

#[test]
fn routing_targets_guards_and_refuses() {
    let v = vec![session("a"), session("b")];
    let to = |action: &str, p: Value| route(action, &p, &v, "a");
    assert_eq!(to("send_prompt", json!({"target": true, "session_id": "b"})), Ok(Some("b".into())));
    assert_eq!(to("entries_before", json!({"target": true, "session_id": "b"})), Ok(Some("b".into())));
    for p in [
        json!({"target": true, "session_id": "zzz"}),
        json!({"target": true}),
        json!({"target": true, "session_id": 4}),
    ] {
        assert_eq!(to("approve", p).unwrap_err()["error"], "session_not_found");
    }
    // Without `target` the old guard stands, against the shown session.
    for a in remote_cmds::GUARDED_ACTIONS {
        assert_eq!(to(a, json!({"session_id": "b"})).unwrap_err()["error"], "session_mismatch", "{a}");
        assert_eq!(to(a, json!({})), Ok(Some("a".into())), "{a}");
    }
    for a in ["chat_to_project", "set_mode", "start_task", "dismiss_task", "tool_details", "media"] {
        assert_eq!(to(a, json!({"target": true, "session_id": "b"})), Ok(Some("b".into())), "{a}");
    }
    // `target` must be exactly `true`.
    assert!(to("stop", json!({"target": "true", "session_id": "b"})).is_err());
    // Commands about no particular session.
    for a in ["view_session", "folders", "new_session", "new_chat", "select_session", "diff_file"] {
        assert_eq!(to(a, json!({"session_id": "b", "target": true})), Ok(None), "{a}");
    }
    for a in ["view_session", "folders", "diff_files", "diff_file", "queue_edit", "queue_remove",
        "queue_send_now", "run_action", "chat_to_project", "set_mode", "start_task", "dismiss_task",
        "tool_details", "media"]
    {
        assert!(remote_cmds::is_known_action(a), "{a}");
    }
    assert!(!remote_cmds::is_known_action("mu_control"));
}

#[test]
fn a_session_not_shown_cannot_be_approved_past_what_needs_you_showed() {
    let fits = "a".repeat(NEEDS_YOU_COMMAND_CAP);
    let long = "a".repeat(NEEDS_YOU_COMMAND_CAP + 1);
    let yes = json!({"approved": true, "request_id": "req-1", "target": true});
    assert_eq!(targeted_approve_check(&yes, &fits), None);
    assert_eq!(targeted_approve_check(&yes, &long).unwrap()["error"], "open_session_to_approve");
    assert_eq!(targeted_approve_check(&json!({"approved": false}), &long), None, "deny always works");
    // A phone that displayed all of it says so; one that saw a cut or different text is refused.
    let saw = |n: usize| json!({"approved": true, "command_bytes": n});
    assert_eq!(targeted_approve_check(&saw(long.len()), &long), None);
    assert!(targeted_approve_check(&saw(NEEDS_YOU_COMMAND_CAP), &long).is_some());
    assert!(targeted_approve_check(&saw(3), "ls -la").is_some());
    // A wrong request id on a target is refused by the ordinary precheck, against that
    // session's own card.
    let wrong = json!({"approved": true, "request_id": "other", "target": true});
    assert_eq!(
        remote_cmds::approve_precheck(&wrong, Some("req-1")).unwrap_err()["error"],
        "stale_approval"
    );
}

#[test]
fn a_question_id_must_be_the_pending_one() {
    assert_eq!(question_id_check(&json!({}), Some("q1")), None);
    assert_eq!(question_id_check(&json!({"question_id": "q1"}), Some("q1")), None);
    for (p, pending) in [
        (json!({"question_id": "q0"}), Some("q1")),
        (json!({"question_id": "q1"}), None),
        (json!({"question_id": 1}), Some("q1")),
    ] {
        assert_eq!(question_id_check(&p, pending).unwrap()["error"], "stale_question");
    }
}

fn needs(v: &[Session], qs: &[(&str, PendingQuestion)]) -> Value {
    let json = needs_you_json(
        v,
        |_| false,
        |_| 1,
        |id| qs.iter().find(|(s, _)| *s == id).map(|(_, q)| q),
        |_| None,
    );
    serde_json::from_str(&json).unwrap()
}

#[test]
fn needs_you_lists_waiting_sessions_and_cuts_long_commands() {
    let mut a = session("a");
    a.pending_approval = approval(&"x".repeat(NEEDS_YOU_COMMAND_CAP + 10));
    let idle = session("idle");
    let mut archived = session("arch");
    archived.archived = true;
    archived.pending_approval = approval("ls");
    let v = needs(&[a, idle, session("q"), archived], &[("q", question("q-7", "yes"))]);
    let rows = v.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    // A question carries its ask time, so it sorts above an approval with none.
    assert_eq!(rows[0]["session_id"], "q");
    assert_eq!(rows[0]["approval"], Value::Null);
    assert_eq!(rows[0]["question"]["id"], "q-7");
    assert_eq!(rows[1]["approval"]["command"].as_str().unwrap().len(), NEEDS_YOU_COMMAND_CAP);
    assert_eq!(rows[1]["approval"]["command_truncated"], true);
    assert_eq!(rows[1]["approval"]["id"], "req-1");
    assert_eq!(rows[1]["approval_queued"], 1);
    // A question too large to send whole is left out rather than cut.
    let big = needs(&[session("q")], &[("q", question("q", &"o".repeat(20_000)))]);
    assert_eq!(big[0]["question"], Value::Null);
}

#[test]
fn a_snapshot_with_a_full_needs_you_stays_in_budget() {
    let mut sessions: Vec<Session> = (0..25)
        .map(|i| {
            let mut s = session(&format!("s{i:02}"));
            s.title = "t".repeat(100_000);
            s.pending_approval = approval(&"\u{1}".repeat(200_000));
            s
        })
        .collect();
    let qs: Vec<(String, PendingQuestion)> = (0..25)
        .map(|i| (format!("s{i:02}"), question("q", &"\u{1}".repeat(2_500))))
        .collect();
    let needs_you = needs_you_json(
        &sessions,
        |_| false,
        |_| 0,
        |id| qs.iter().find(|(s, _)| s == id).map(|(_, q)| q),
        |_| None,
    );
    assert_eq!(serde_json::from_str::<Value>(&needs_you).unwrap().as_array().unwrap().len(), 20);
    for s in &mut sessions {
        s.title = "t".into();
    }
    let ctx = RemoteSnapshotCtx {
        needs_you: &needs_you,
        desktop_id: Some("s01"),
        ..RemoteSnapshotCtx::bare()
    };
    let line = serialize_remote_state_snapshot_json_ctx(
        &sessions,
        &sessions[0],
        |_| false,
        false,
        0,
        None,
        &ProviderQuotas::default(),
        false,
        &mut None,
        true,
        &ctx,
    );
    assert!(line.len() <= REMOTE_SNAPSHOT_BUDGET, "{} bytes", line.len());
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["desktop_session_id"], "s01");
    assert_eq!(v["active_session_id"], "s00");
    assert_eq!(v["needs_you"].as_array().unwrap().len(), 20);
    assert_eq!(v["active_session"]["held"], json!([]));
    assert_eq!(v["active_session"]["actions"]["retry"], false);
}

#[test]
fn folders_are_existing_dirs_and_the_only_ones_new_session_accepts() {
    let tmp = std::env::temp_dir().join(format!("mu-folders-{}", uuid::Uuid::new_v4()));
    let (one, two) = (tmp.join("one"), tmp.join("two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let at = |id: &str, dir: &std::path::Path, secs: i64| {
        let mut s = session(id);
        s.working_dir = dir.to_string_lossy().into_owned();
        s.updated_at = Local::now() - chrono::Duration::seconds(secs);
        s
    };
    let v = vec![
        at("a", &one, 50),
        at("b", &two, 10),
        at("c", &one, 90),
        at("d", &tmp.join("gone"), 0),
    ];
    let list = folder_list(&v);
    assert_eq!(list.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["two", "one"]);
    let pick = |f: Value| folder_param(&json!({"folder": f}), &v);
    assert_eq!(pick(json!(list[0].path)), Ok(Some(list[0].path.clone())));
    assert_eq!(pick(json!("")), Ok(Some(String::new())));
    assert_eq!(folder_param(&json!({}), &v), Ok(None));
    for bad in [
        json!(tmp.to_string_lossy()),
        json!(format!("{}/..", list[0].path)),
        json!(tmp.join("gone").to_string_lossy()),
        json!(3),
    ] {
        assert_eq!(pick(bad).unwrap_err()["error"], "folder_not_allowed");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

fn diff(path: &str, lines: &[(DiffLineKind, &str)]) -> FileDiff {
    FileDiff {
        path: path.into(),
        added: 1,
        removed: 0,
        lines: lines
            .iter()
            .map(|(kind, text)| DiffLine { kind: *kind, text: (*text).into() })
            .collect(),
    }
}

#[test]
fn diff_file_reads_only_listed_unprotected_files() {
    let mut s = session("a");
    s.diffs = vec![
        diff("src/a.rs", &[(DiffLineKind::Header, "@@"), (DiffLineKind::Added, "+x")]),
        diff("cfg/.env.local", &[(DiffLineKind::Added, "+SECRET")]),
        diff("notes.txt", &[(DiffLineKind::Context, "rename from keys/id.pem")]),
        diff("big.txt", &[(DiffLineKind::Added, &"z".repeat(DIFF_FILE_CAP + 5)), (DiffLineKind::Added, "+y")]),
    ];
    let globs = vec![".env*".to_string(), "*.pem".to_string()];
    let list = diff_files_reply(&s);
    assert_eq!(list["files"].as_array().unwrap().len(), 4);
    assert_eq!(list["branch"], "main");
    let get = |p: &str| diff_file_reply(&s, p, &globs);
    assert_eq!(get("src/a.rs")["lines"], json!([{"k": "h", "t": "@@"}, {"k": "a", "t": "+x"}]));
    assert_eq!(get("src/a.rs")["truncated"], false);
    for p in ["../src/a.rs", "C:/Windows/win.ini", "a.rs", ""] {
        assert_eq!(get(p)["error"], "file_not_found", "{p}");
    }
    assert_eq!(get("cfg/.env.local")["error"], "protected_file");
    assert_eq!(get("notes.txt")["error"], "protected_file", "renamed from a protected file");
    let big = get("big.txt");
    assert_eq!(big["truncated"], true);
    assert_eq!(big["lines"].as_array().unwrap().len(), 1);
}

#[test]
fn held_items_are_edited_and_listed() {
    let image = ImageAttachment {
        name: "p.png".into(),
        mime_type: "image/png".into(),
        base64_data: String::new(),
        file_path: None,
    };
    let mut q = queued_prompt(
        "e1".into(),
        "old".into(),
        "old".into(),
        "old\n📎 p.png  📎 a.txt".into(),
        vec![image],
        vec!["C:/up/a.txt".into()],
    );
    edit_queued(&mut q, "new text", "new text".into());
    assert_eq!(q.display_text, "new text\n📎 p.png  📎 a.txt");
    assert!(q.agent_prompt.starts_with("new text\n\nAttached files:\n- Attached file:"));
    // Attachments only, then text again: the label survives.
    edit_queued(&mut q, "", String::new());
    assert_eq!(q.display_text, "📎 p.png  📎 a.txt");
    edit_queued(&mut q, "back", "back".into());
    assert_eq!(q.display_text, "back\n📎 p.png  📎 a.txt");

    let w = held_wire(std::slice::from_ref(&q));
    assert_eq!((w[0].id.as_str(), w[0].text.as_str(), w[0].attachments), ("e1", "back", 2));
    assert!(!w[0].truncated);
    q.composer.text = "y".repeat(HELD_TEXT_CAP + 1);
    let many: Vec<QueuedPrompt> = (0..25)
        .map(|i| queued_prompt(format!("{i}"), q.composer.text.clone(), String::new(), String::new(), Vec::new(), Vec::new()))
        .collect();
    let w = held_wire(&many);
    assert_eq!(w.len(), HELD_MAX);
    assert!(w[0].truncated && w[0].text.len() == HELD_TEXT_CAP);
}

#[test]
fn run_actions_follow_the_desktop_buttons() {
    let idle = RunState { has_prompt: true, ..RunState::default() };
    let ready = RunState { plan_mode: true, plan_ready: true, ..idle };
    assert_eq!(run_action_check("retry", idle), Ok(()));
    assert_eq!(run_action_check("review", idle), Ok(()));
    assert_eq!(run_action_check("execute_plan", ready), Ok(()));
    // Outside Plan mode (Build or Research) there is no plan to execute.
    assert_eq!(run_action_check("execute_plan", idle), Err("no_plan"));
    for k in ["review", "retry", "execute_plan"] {
        assert_eq!(run_action_check(k, RunState { running: true, ..ready }), Err("run_active"));
        assert_eq!(run_action_check(k, RunState { fs_busy: true, ..ready }), Err("busy"));
    }
    assert_eq!(run_action_check("review", RunState { reviewing: true, ..idle }), Err("review_active"));
    assert_eq!(run_action_check("retry", RunState::default()), Err("nothing_to_retry"));
    assert_eq!(run_action_check("mu_control", ready), Err("unknown_kind"));

    let mut s = session("a");
    s.entries.push(FlightEntry::Prompt {
        id: "p".into(),
        text: "do it\n[Attached: a.png]".into(),
        timestamp: Local::now(),
        checkpoint: None,
        badge: None,
    });
    assert_eq!(retry_text(&s.entries).as_deref(), Some("do it"));
    s.entries.push(FlightEntry::Prompt {
        id: "held".into(),
        text: "then this".into(),
        timestamp: Local::now(),
        checkpoint: None,
        badge: Some("Queued".into()),
    });
    assert_eq!(retry_text(&s.entries).as_deref(), Some("do it"), "a held message is not run twice");
    s.entries.push(super::super::remote_cmds::tests::turn("t", "the plan"));
    assert!(!plan_ready(&s));
    s.set_mode(SessionMode::Plan);
    assert!(plan_ready(&s));
    s.set_mode(SessionMode::Research);
    assert!(!plan_ready(&s));
}

fn line_for(s: &Session, q: Option<&PendingQuestion>, quotas: &ProviderQuotas, ctx: &RemoteSnapshotCtx<'_>) -> String {
    serialize_remote_state_snapshot_json_ctx(
        std::slice::from_ref(s),
        s,
        |_| false,
        false,
        0,
        q,
        quotas,
        false,
        &mut None,
        true,
        ctx,
    )
}

fn choices(options: usize, text: usize) -> PendingQuestion {
    let mut q = question("q", "x");
    let it = &mut q.items[0];
    it.header = "Auth".into();
    it.options = (0..options).map(|i| format!("{i}{}", "o".repeat(text))).collect();
    it.descriptions = (0..options).map(|i| format!("about {i}")).collect();
    it.recommended = options.checked_sub(1);
    q
}

#[test]
fn chat_mode_tasks_suggestion_check_and_pace_are_on_the_wire() {
    let mut s = session("a");
    s.set_mode(SessionMode::Plan);
    s.parent_id = Some("root".into());
    s.side_tasks = vec![crate::model::SideTask { id: "t1".into(), title: "T".into(), why: "W".into(), prompt: "P".into() }];
    let check = CheckWire { state: "failed", command: "cargo test".into(), headline: "1 failed".into(), stale: true };
    let ctx = RemoteSnapshotCtx {
        suggestion: Some("yes"),
        check: Some(&check),
        ..RemoteSnapshotCtx::bare()
    };
    let now = Local::now().timestamp();
    let mut quotas = ProviderQuotas::default();
    quotas.set(
        crate::model::Provider::Anthropic,
        crate::quota::ProviderQuota {
            weekly: Some(crate::quota::QuotaWindow { used_pct: 60., resets_at_unix: Some(now + 4 * 86400) }),
            updated_at_unix: now,
            ..Default::default()
        },
    );
    let line = line_for(&s, None, &quotas, &ctx);
    let v: Value = serde_json::from_str(&line).unwrap();
    let row = &v["sessions"][0];
    assert_eq!((&row["chat"], &row["mode"], &row["parent_id"]), (&json!(false), &json!("plan"), &json!("root")));
    let a = &v["active_session"];
    assert_eq!(a["mode"], "plan");
    assert_eq!(a["suggestion"], "yes");
    assert_eq!(a["side_tasks"], json!([{"id": "t1", "title": "T", "why": "W"}]));
    assert_eq!(a["check"], json!({"state": "failed", "command": "cargo test", "headline": "1 failed", "stale": true}));
    assert_eq!(a["actions"]["check"], false);
    assert_eq!(v["quotas"]["pace"][0]["name"], "Claude");
    assert_eq!(v["quotas"]["pace"][0]["limit"], "weekly");
    // The push dedup relies on this order.
    let at = |key: &str| line.find(key).unwrap();
    assert!(at("\"name\":\"Claude\"") < at("\"limit\":") && at("\"limit\":") < at("\"runs_out\":"));
    assert!(line[at("\"limit\":")..at("\"runs_out\":")].contains("\"reset\":"));

    let plain: Value = serde_json::from_str(&line_for(&session("b"), None, &ProviderQuotas::default(), &RemoteSnapshotCtx::bare())).unwrap();
    assert!(plain["quotas"].get("pace").is_none());
    assert!(plain["sessions"][0].get("parent_id").is_none());
    assert_eq!(plain["active_session"]["suggestion"], Value::Null);
    assert_eq!(plain["active_session"]["check"], Value::Null);
}

#[test]
fn a_suggestion_waits_until_nothing_else_does() {
    let text = "yes".to_string();
    let t = Some(&text);
    assert_eq!(shown_suggestion(t, false, false, false), Some(text.clone()));
    for (a, q, r) in [(true, false, false), (false, true, false), (false, false, true)] {
        assert_eq!(shown_suggestion(t, a, q, r), None);
    }
}

#[test]
fn questions_carry_their_explanations_and_stay_in_step_when_cut() {
    let none = ProviderQuotas::default();
    let ctx = RemoteSnapshotCtx::bare();
    let item = |s: &Session, q: &PendingQuestion| {
        let v: Value = serde_json::from_str(&line_for(s, Some(q), &none, &ctx)).unwrap();
        v["active_session"]["pending_question"]["items"][0].clone()
    };
    let s = session("a");
    let w = item(&s, &choices(3, 1));
    assert_eq!(w["header"], "Auth");
    assert_eq!(w["descriptions"], json!(["about 0", "about 1", "about 2"]));
    assert_eq!(w["recommended"], 2);

    // Over budget: 20 options at most, and the recommendation that was cut is dropped.
    let mut big = session("a");
    big.pending_approval = approval(&"c".repeat(REMOTE_SNAPSHOT_BUDGET));
    let w = item(&big, &choices(30, 1));
    assert_eq!(w["options"].as_array().unwrap().len(), 20);
    assert_eq!(w["descriptions"].as_array().unwrap().len(), 20);
    assert_eq!(w["recommended"], Value::Null);
    // Further over: no options, so nothing that goes with them.
    let w = item(&big, &choices(20, 60_000));
    assert_eq!((&w["options"], &w["descriptions"], &w["recommended"]), (&json!([]), &json!([]), &Value::Null));
}

#[test]
fn the_folder_dialog_option_is_not_offered_to_a_phone() {
    use super::super::project_filter::{SWITCH_HEADER, SWITCH_OTHER};
    let mut q = choices(2, 1);
    q.items[0].header = SWITCH_HEADER.into();
    q.items[0].options[1] = SWITCH_OTHER.into();
    q.items[0].recommended = None;
    let w = serde_json::to_value(question_wire(&q)).unwrap();
    assert_eq!(w["items"][0]["options"], json!(["0o"]));
    assert_eq!(w["items"][0]["descriptions"], json!(["about 0"]));
}

#[test]
fn a_long_explanation_does_not_cost_needs_you_the_question() {
    let mut q = choices(1, 1);
    q.items[0].descriptions = vec!["d".repeat(NEEDS_YOU_QUESTION_CAP)];
    let v = needs(&[session("q")], &[("q", q)]);
    assert_eq!(v[0]["question"]["items"][0]["descriptions"], json!([]));
    assert_eq!(v[0]["question"]["items"][0]["options"], json!(["0o"]));
}

#[test]
fn only_an_idle_chat_goes_on_in_a_known_folder() {
    let tmp = std::env::temp_dir().join(format!("mu-chat-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let dir = tmp.to_string_lossy().into_owned();
    let mut project = session("p");
    project.working_dir = dir.clone();
    let mut chat = session("c");
    chat.working_dir = String::new();
    chat.chat = true;
    let all = vec![project.clone(), chat.clone()];
    let ok = json!({"folder": dir});
    assert_eq!(chat_to_project_check(&chat, false, &ok, &all), Ok(tmp.clone()));
    let why = |s: &Session, running: bool, p: &Value| chat_to_project_check(s, running, p, &all).unwrap_err()["error"].clone();
    assert_eq!(why(&project, false, &ok), "not_a_chat");
    assert_eq!(why(&chat, true, &ok), "run_active");
    for p in [json!({}), json!({"folder": ""}), json!({"folder": "C:/nowhere"}), json!({"folder": 1})] {
        assert_eq!(why(&chat, false, &p), "folder_not_allowed", "{p}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn a_check_needs_a_folder_and_nothing_in_its_way() {
    let ok = RunState { has_folder: true, ..RunState::default() };
    assert_eq!(run_action_check("check", ok), Ok(()));
    assert_eq!(run_action_check("check", RunState { running: true, ..ok }), Ok(()), "as on the desktop");
    assert_eq!(run_action_check("check", RunState::default()), Err("no_folder"));
    assert_eq!(run_action_check("check", RunState { checking: true, ..ok }), Err("busy"));
    assert_eq!(run_action_check("check", RunState { fs_busy: true, ..ok }), Err("busy"));
}
