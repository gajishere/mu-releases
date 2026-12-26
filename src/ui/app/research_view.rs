//! The Research view: a full stage in place of the transcript for the plan (edited before anything
//! is sent out), the researchers at work and the finished report. The composer stays below it.

use std::collections::HashSet;
use std::rc::Rc;

use super::activity_card::lane_phase;
use super::*;
use crate::chart::{self, Block, Chart};
use crate::model::{
    ClaimVerdict, LinkState, ResearchAngle, ResearchDepth, ResearchOptions, ResearchPhase, ResearchScope,
    ResearchState, ResearchStep, SourceCheck,
};
use crate::research::{self, ResearchCommand, Source};
use crate::ui::a11y::a11y_button;
use crate::ui::primitives::{BadgeTone, ButtonVariant, action_button, kbd_chip, status_badge};

/// About 70 characters of the 15px report text; grows with the font setting.
const READ_W: f32 = 500.0;
const PLAN_W: f32 = 700.0;
const RAIL_W: f32 = 232.0;
/// Narrower than this the contents rail goes away and the sources follow the report.
const RAIL_MIN_STAGE_W: f32 = 860.0;
const PULSE_MS: u64 = 1400;

struct ReportDoc {
    markdown: String,
    title: String,
    /// Heading and body of each section, its charts apart from its text.
    sections: Vec<(Option<String>, Vec<Block>)>,
    sources: Vec<Source>,
    /// Project files the report names, with a line.
    files: Vec<(String, Option<u32>)>,
}

pub(crate) struct ResearchView {
    /// Sessions whose research is on screen instead of their chat.
    pub(super) open: HashSet<String>,
    editing: Option<(String, usize)>,
    /// Researchers whose task and findings are unfolded.
    expanded: HashSet<String>,
    title_input: Entity<InputState>,
    task_input: Entity<TextareaState>,
    scroll: ScrollHandle,
    rail_scroll: ScrollHandle,
    doc: Option<Rc<ReportDoc>>,
    /// Session the scroll position belongs to.
    shown: String,
    /// Contents entry last clicked; current until the reader scrolls.
    picked: Option<usize>,
    /// A question was just sent: bring it into view.
    follow: bool,
    /// Last angle removed, for Undo: session, position, angle.
    removed: Option<(String, usize, ResearchAngle)>,
    /// Session whose list of allowed sites is being typed.
    editing_sites: Option<String>,
    sites_input: Entity<InputState>,
    /// Session whose report is being turned into a PDF.
    saving_pdf: Option<String>,
}

impl ResearchView {
    pub(super) fn cache_sig(
        &self,
        h: &mut super::cached_views::SigHasher,
        frame_tick: u64,
    ) {
        if self.editing.is_some() || self.editing_sites.is_some() || self.follow {
            h.u64(frame_tick);
        }
        h.usize(self.expanded.len());
        h.bool(self.picked.is_some());
        if let Some(p) = self.picked {
            h.usize(p);
        }
        h.bool(self.removed.is_some());
        h.bool(self.saving_pdf.is_some());
        h.f32(self.scroll.offset().y.into());
        h.f32(self.rail_scroll.offset().y.into());
    }

    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<MuApp>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Self {
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("Short name of this angle"));
        let task_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("What this researcher should find out, and what to leave to the others")
                .auto_grow(3, 12)
        });
        let sites_input = cx.new(|cx| InputState::new(window, cx).placeholder("docs.rs, sqlite.org"));
        subscriptions.push(cx.subscribe(&sites_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(sid) = this.research_view.editing_sites.clone()
            {
                let sites = research::parse_sites(&input.read(cx).value());
                this.set_research_options(&sid, |o| o.sites = sites, cx);
            }
        }));
        subscriptions.push(cx.subscribe(&title_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.edit_angle(|a| a.title = text, cx);
            }
        }));
        subscriptions.push(cx.subscribe(&task_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.edit_angle(|a| a.task = text, cx);
            }
        }));
        Self {
            open: HashSet::new(),
            editing: None,
            expanded: HashSet::new(),
            title_input,
            task_input,
            scroll: ScrollHandle::new(),
            rail_scroll: ScrollHandle::new(),
            doc: None,
            shown: String::new(),
            picked: None,
            follow: false,
            removed: None,
            editing_sites: None,
            sites_input,
            saving_pdf: None,
        }
    }

    pub(super) fn to_top(&mut self) {
        self.picked = None;
        self.follow = false;
        self.scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
    }

    pub(super) fn follow_next(&mut self) {
        self.follow = true;
    }

    pub(super) fn show(&mut self, sid: &str) {
        self.open.insert(sid.to_string());
        self.stop_editing(sid);
        // Another session's research may be on screen: leave its place alone.
        if self.shown == sid {
            self.to_top();
        }
    }

    pub(super) fn stop_editing(&mut self, sid: &str) {
        self.editing.take_if(|(s, _)| s == sid);
        self.removed.take_if(|(s, ..)| s == sid);
        self.editing_sites.take_if(|s| s == sid);
    }

    fn doc_for(&mut self, markdown: &str, dir: Option<&str>) -> Rc<ReportDoc> {
        if let Some(d) = self.doc.as_ref().filter(|d| d.markdown == markdown) {
            return d.clone();
        }
        let (title, sections) = research::report_sections(markdown);
        let doc = Rc::new(ReportDoc {
            markdown: markdown.to_string(),
            title,
            sections: sections.into_iter().map(|s| (s.heading, chart::blocks(&s.body))).collect(),
            sources: research::sources(markdown),
            files: dir.map(|d| chat_actions::files_named(markdown, d)).unwrap_or_default(),
        });
        self.doc = Some(doc.clone());
        doc
    }
}

/// What a new run of a Research session does, and whether its view should come up.
pub(super) fn next_step(sess: &mut Session, prompt: &mut String) -> (ResearchStep, bool) {
    let asked_at = sess
        .entries
        .iter()
        .rposition(|e| matches!(e, FlightEntry::Prompt { .. }))
        .unwrap_or(0);
    let r = sess.research.get_or_insert_with(ResearchState::default);
    // After a stop, the Continue button counts as Start too.
    let go_on = r.phase != ResearchPhase::Ready && prompt.trim().eq_ignore_ascii_case("continue");
    if r.can_start() && (go_on || research::approves_plan(prompt)) {
        r.phase = ResearchPhase::Starting;
    }
    let before = r.phase;
    let new = matches!(before, ResearchPhase::Planning | ResearchPhase::Direct);
    if new {
        r.question = prompt.clone();
        r.started_at = asked_at;
    }
    let step = r.next_step();
    match &step {
        ResearchStep::Run(_) => *prompt = r.question.clone(),
        ResearchStep::Answer => {
            let check = r.report.as_ref().and_then(|x| x.check.as_ref());
            if let Some(note) = check.and_then(research::check_note) {
                prompt.insert_str(0, &note);
            }
        }
        _ => {}
    }
    (step, new || before == ResearchPhase::Starting)
}

/// Research nobody watches (an automation): no plan to approve.
pub(super) fn unattended(question: &str) -> ResearchState {
    ResearchState { phase: ResearchPhase::Direct, skip_plan: true, ..ResearchState::new(question) }
}

/// The plan, and how to research it, can still be changed.
fn plan_is_open(r: &ResearchState) -> bool {
    matches!(r.phase, ResearchPhase::Ready | ResearchPhase::Stopped | ResearchPhase::Failed)
}

fn depth_text(d: ResearchDepth) -> &'static str {
    match d {
        ResearchDepth::Quick => "One round and a short report. Mu opens the links but does not check the claims.",
        ResearchDepth::Standard => "One extra round if there are gaps. Links and 6 key claims are checked.",
        ResearchDepth::Deep => "More sources per angle, up to three extra rounds. Links and 12 key claims are checked.",
    }
}

/// `(title, task)` rows and the one-line summary of a plan block shown in the chat.
pub(super) fn plan_preview(code: &str) -> (Vec<(String, String)>, String) {
    let Some(plan) = research::parse_plan(&format!("```mu_research_plan\n{code}\n```")) else {
        return (Vec::new(), "Writing the research plan…".into());
    };
    let rows: Vec<_> = plan.angles.into_iter().map(|a| (a.title, a.task)).collect();
    let summary = format!("Research plan · {}", count(rows.len(), "angle"));
    (rows, summary)
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// The question as the user typed it (the stored one may carry attachment notes).
fn question_text(sess: &Session, r: &ResearchState) -> String {
    match sess.entries.get(r.started_at) {
        Some(FlightEntry::Prompt { text, .. }) if !text.trim().is_empty() => text.trim().to_string(),
        _ => r.question.trim().to_string(),
    }
}

/// The Lead's latest text in the transcript.
fn lead_body(entries: &[FlightEntry]) -> Option<&str> {
    entries.iter().rev().find_map(|e| match e {
        FlightEntry::AgentTurn { id, body, .. }
            if !body.trim().is_empty() && !is_delegated_worker_id(id) =>
        {
            Some(body.as_str())
        }
        _ => None,
    })
}

/// Badge text and tone of the view's header.
/// What the session is doing now. An agent that waits for a decision is not researching.
fn badge_for(sess: &Session, r: &ResearchState, running: bool) -> (&'static str, BadgeTone) {
    if running && sess.pending_approval.is_some() {
        return ("Needs your approval", BadgeTone::Warning);
    }
    phase_badge(r, running)
}

/// Nobody is there to answer a card: the run was started by an automation.
pub(super) fn runs_unattended(sess: &Session) -> bool {
    sess.mode() == SessionMode::Research
        && sess.automation_job_id.is_some()
        && sess.entries.iter().rev().find_map(|e| match e {
            FlightEntry::Prompt { badge, .. } => Some(badge.as_deref() == Some("Auto")),
            _ => None,
        }) == Some(true)
}

fn phase_badge(r: &ResearchState, running: bool) -> (&'static str, BadgeTone) {
    use ResearchPhase::*;
    if running {
        return match r.phase {
            Planning | NeedsInput | Ready => ("Planning", BadgeTone::Accent),
            Checking => ("Checking sources", BadgeTone::Accent),
            Done if r.report.as_ref().is_some_and(|x| x.checking.is_some()) => {
                ("Checking sources", BadgeTone::Accent)
            }
            Done => ("Working on your follow-up", BadgeTone::Accent),
            _ if writing_report(r) => ("Writing the report", BadgeTone::Accent),
            _ => ("Researching", BadgeTone::Accent),
        };
    }
    match r.phase {
        Ready => ("Plan ready", BadgeTone::Accent),
        NeedsInput => ("Needs your answer", BadgeTone::Warning),
        Done | Checking => ("Report ready", BadgeTone::Success),
        Failed => ("No report", BadgeTone::Danger),
        Planning | Starting | Direct | Running | Stopped => ("Stopped", BadgeTone::Neutral),
    }
}

fn writing_report(r: &ResearchState) -> bool {
    !r.researchers.is_empty()
        && r.researchers
            .iter()
            .all(|w| matches!(w.status, WorkerRunStatus::Done | WorkerRunStatus::Failed))
}

/// Depth, scope and sites of a `mu-ctl research` call.
fn control_options(params: &serde_json::Value) -> Result<ResearchOptions, String> {
    let mut o = ResearchOptions::default();
    match params.get("sites") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Array(a)) if a.is_empty() => {}
        Some(v) => {
            let list: Option<Vec<&str>> = match v {
                serde_json::Value::Array(a) => a.iter().map(|v| v.as_str()).collect(),
                v => v.as_str().map(|s| vec![s]),
            };
            o.sites = research::require_sites(&list.ok_or("`sites` must be a list of names")?.join(","))?;
        }
    }
    if let Some(v) = params.get("depth") {
        o.depth = serde_json::from_value(v.clone()).map_err(|_| "`depth` must be quick, standard or deep")?;
    }
    if let Some(v) = params.get("scope") {
        o.scope = serde_json::from_value(v.clone()).map_err(|_| "`scope` must be all, web or project")?;
    }
    Ok(o)
}

impl MuApp {
    pub(super) fn research_is_open(&self) -> bool {
        let s = self.active_session();
        s.research.is_some() && self.research_view.open.contains(&s.id)
    }

    pub(super) fn open_research(&mut self, cx: &mut Context<Self>) {
        let s = self.active_session();
        if s.research.is_none() {
            self.status_notice =
                Some("No research in this session yet. Type /research and your question".into());
        } else {
            let sid = s.id.clone();
            self.research_view.show(&sid);
        }
        cx.notify();
    }

    pub(super) fn close_research(&mut self, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        self.research_view.open.remove(&sid);
        self.research_view.editing = None;
        self.pending_scroll_bottom = true;
        cx.notify();
    }

    /// Esc: first out of the angle being edited, then back to the chat.
    pub(super) fn research_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.research_is_open() {
            return false;
        }
        if self.research_view.editing_sites.take().is_some() {
            cx.notify();
        } else if self.research_view.editing.is_some() {
            self.finish_editing(cx);
        } else {
            self.close_research(cx);
        }
        true
    }

    /// Puts `/research ` in front of whatever is in the composer.
    pub(super) fn new_research(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.composer_input.read(cx).value().to_string();
        self.composer_input.update(cx, |s, cx| {
            if !draft.trim_start().starts_with("/research") {
                s.set_value(format!("/research {}", draft.trim_start()), window, cx);
            }
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn research_placeholder(&self) -> Option<&'static str> {
        let s = self.active_session();
        if s.mode() != SessionMode::Research {
            return None;
        }
        if self.is_running() {
            return s.research.is_some().then_some("Add a note for the Lead…");
        }
        Some(match s.research.as_ref().map(|r| r.phase) {
            None => "What should Mu find out? You approve the plan first…",
            Some(ResearchPhase::Ready) => "Say what to change in the plan…",
            Some(ResearchPhase::NeedsInput) => "Answer to carry on…",
            Some(ResearchPhase::Done) => "Ask a follow-up about the report…",
            Some(_) if s.research.as_ref().is_some_and(|r| r.can_start()) => {
                "Say what to change, or run the plan again…"
            }
            Some(_) => "Say how to carry on…",
        })
    }

    /// Runs a `/research` command on the active session. `Some(question)` = send that as the prompt.
    pub(super) fn run_research_command(
        &mut self,
        cmd: ResearchCommand,
        cx: &mut Context<Self>,
    ) -> Result<Option<String>, String> {
        let sid = self.active_session().id.clone();
        match cmd {
            ResearchCommand::Ask { question, skip_plan, options } => {
                if question.is_empty() {
                    return Err("Add your question after the options".into());
                }
                self.research_can_launch(&sid)?;
                self.set_research_question(&sid, &question, skip_plan, options);
                return Ok(Some(question));
            }
            ResearchCommand::Invalid(why) => return Err(why),
            ResearchCommand::Start => self.start_research(&sid, cx)?,
            ResearchCommand::Stop => self.stop_research(&sid, cx)?,
            ResearchCommand::Check => {
                self.start_source_check(&sid, cx)?;
                self.open_research(cx);
            }
            ResearchCommand::Pdf => drop(self.save_report_pdf(&sid, cx)?),
            ResearchCommand::View => self.open_research(cx),
        }
        Ok(None)
    }

    fn research_can_launch(&self, sid: &str) -> Result<(), String> {
        if self.session_by_id(sid).is_some_and(|s| s.chat) {
            return Err("Research needs a project. Use Continue in a project first".into());
        }
        if self.active_runs.contains_key(sid) {
            return Err("This session is still working. Stop it or wait before starting research".into());
        }
        let dir = self.session_by_id(sid).map(|s| s.working_dir.clone()).unwrap_or_default();
        if self.fs_ops_in_flight.contains(sid) || self.dir_has_fs_op(&dir) {
            return Err("File operation in progress; try again in a moment".into());
        }
        Ok(())
    }

    fn set_research_question(&mut self, sid: &str, question: &str, skip_plan: bool, options: ResearchOptions) {
        self.research_view.stop_editing(sid);
        let sess = if self.active_session().id == sid {
            Some(self.active_session_mut())
        } else {
            self.session_by_id_mut(sid)
        };
        if let Some(sess) = sess {
            sess.set_mode(SessionMode::Research);
            let mut r = if skip_plan { unattended(question) } else { ResearchState::new(question) };
            r.options = options;
            sess.research = Some(r);
        }
    }

    fn set_research_options(&mut self, sid: &str, f: impl FnOnce(&mut ResearchOptions), cx: &mut Context<Self>) {
        if self.active_runs.contains_key(sid) {
            return;
        }
        if let Some(r) =
            self.session_by_id_mut(sid).and_then(|s| s.research.as_mut()).filter(|r| plan_is_open(r))
        {
            f(&mut r.options);
            self.persist_session(sid, cx);
            cx.notify();
        }
    }

    /// Opens the finished report's links and has a fresh agent check its key claims.
    fn start_source_check(&mut self, sid: &str, cx: &mut Context<Self>) -> Result<(), String> {
        self.research_can_launch(sid)?;
        let sess = self.session_by_id_mut(sid).ok_or("Unknown session")?;
        let r = sess
            .research
            .as_mut()
            .filter(|r| r.report.is_some())
            .ok_or("There is no finished report to check")?;
        r.phase = ResearchPhase::Checking;
        sess.set_mode(SessionMode::Research);
        sess.updated_at = Local::now();
        sess.entries.push(FlightEntry::SystemNote {
            text: "Checking the report's sources".into(),
            is_error: false,
        });
        self.launch_run_for_session(sid.to_string(), String::new(), Vec::new(), None, cx);
        self.persist_session(sid, cx);
        cx.notify();
        Ok(())
    }

    /// Sends the plan on screen out, exactly as it stands.
    fn start_research(&mut self, sid: &str, cx: &mut Context<Self>) -> Result<(), String> {
        self.research_can_launch(sid)?;
        self.research_view.stop_editing(sid);
        let sess = self.session_by_id_mut(sid).ok_or("Unknown session")?;
        let r = sess
            .research
            .as_mut()
            .filter(|r| r.can_start())
            .ok_or("There is no research plan to start. Type /research and your question")?;
        r.plan.tidy();
        let mut text = String::from("Start the research plan:");
        for a in &r.plan.angles {
            text.push_str(&format!("\n- {}", a.title.trim()));
        }
        r.phase = ResearchPhase::Starting;
        let question = r.question.clone();
        sess.set_mode(SessionMode::Research);
        self.launch_research_prompt(sid, text, question, cx);
        Ok(())
    }

    pub(super) fn start_research_or_notice(&mut self, sid: &str, cx: &mut Context<Self>) {
        if let Err(e) = self.start_research(sid, cx) {
            self.status_notice = Some(e);
            cx.notify();
        }
    }

    fn stop_research(&mut self, sid: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let researching = self.active_runs.contains_key(sid)
            && self.session_by_id(sid).is_some_and(|s| s.mode() == SessionMode::Research);
        if !researching {
            return Err("No research is running".into());
        }
        if self.active_session().id == sid {
            self.stop_active_run(cx);
        } else if let Some(run) = self.active_runs.get_mut(sid) {
            run.cancelling = true;
            let _ = run.cancel_tx.send(true);
            self.cancel_pending_question_for(sid);
            self.strip_run_approvals_for(sid);
        }
        Ok(())
    }

    /// A prompt that did not come from the composer: transcript entry plus run.
    fn launch_research_prompt(&mut self, sid: &str, shown: String, prompt: String, cx: &mut Context<Self>) {
        if let Some(sess) = self.session_by_id_mut(sid) {
            if title_needs_auto(&sess.title, sess.title_locked) {
                sess.title = research::short_title(&prompt);
            }
            sess.automation_job_id = None;
            sess.checklist.clear();
            sess.updated_at = Local::now();
            sess.entries.push(FlightEntry::Prompt {
                id: Uuid::new_v4().to_string(),
                text: shown,
                timestamp: Local::now(),
                checkpoint: None,
                badge: Some(SessionMode::Research.label().into()),
            });
        }
        self.launch_run_for_session(sid.to_string(), prompt, Vec::new(), None, cx);
        self.persist_session(sid, cx);
        cx.notify();
    }

    /// `mu-ctl research …`: the same commands from a terminal, a script or an agent.
    pub(super) fn handle_research_control(
        &mut self,
        target_idx: Option<usize>,
        action: &str,
        params: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> serde_json::Value {
        let Some(sid) = target_idx.and_then(|i| self.sessions.get(i)).map(|s| s.id.clone()) else {
            return json!({"ok": false, "error": "No such session. Open one in Mu, or use --session active"});
        };
        let done = match action.to_ascii_lowercase().as_str() {
            "research" => {
                let question = params.get("question").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                if question.is_empty() {
                    return json!({"ok": false, "error": "Missing `question`"});
                }
                let skip = params.get("skip_plan").and_then(|v| v.as_bool()).unwrap_or(false);
                let options = match control_options(params) {
                    Ok(o) => o,
                    Err(error) => return json!({"ok": false, "error": error}),
                };
                self.research_can_launch(&sid).map(|()| {
                    self.set_research_question(&sid, &question, skip, options);
                    self.launch_research_prompt(&sid, question.clone(), question, cx);
                })
            }
            "research_ask" => {
                let text = params.get("text").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                if text.is_empty() {
                    return json!({"ok": false, "error": "Missing `text`"});
                }
                if self.session_by_id(&sid).is_none_or(|s| s.research.is_none()) {
                    return json!({"ok": false, "error": "No research in this session yet. Use `research` with a question"});
                }
                self.research_can_launch(&sid).map(|()| {
                    if let Some(s) = self.session_by_id_mut(&sid) {
                        s.set_mode(SessionMode::Research);
                    }
                    self.launch_research_prompt(&sid, text.clone(), text, cx);
                    self.research_view.follow_next();
                })
            }
            "research_start" => self.start_research(&sid, cx),
            "research_check" => self.start_source_check(&sid, cx),
            "research_pdf" => match self.save_report_pdf(&sid, cx) {
                Ok(path) => return json!({"ok": true, "session": sid, "saving_to": path}),
                Err(e) => Err(e),
            },
            "research_stop" => self.stop_research(&sid, cx),
            "research_view" => {
                self.research_view.show(&sid);
                cx.notify();
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(error) = done {
            return json!({"ok": false, "error": error});
        }
        let running = self.active_runs.contains_key(&sid);
        let Some((sess, r)) = self.session_by_id(&sid).and_then(|s| Some((s, s.research.as_ref()?))) else {
            return json!({"ok": true, "session": sid, "research": null});
        };
        json!({
            "ok": true,
            "session": sid,
            "research": {
                "question": r.question,
                "phase": r.phase,
                "status": badge_for(sess, r, running).0,
                "running": running,
                "options": r.options,
                "plan": r.plan,
                "researchers": r.researchers,
                "report_path": r.report.as_ref().and_then(|x| x.path.clone()),
                "sources": r.report.as_ref().map(|x| {
                    research::sources(&x.markdown).into_iter().map(|s| s.url).collect::<Vec<_>>()
                }),
                "source_check": r.report.as_ref().and_then(|x| x.checking.as_ref().or(x.check.as_ref())),
            },
        })
    }

    fn edit_angle(&mut self, f: impl FnOnce(&mut ResearchAngle), cx: &mut Context<Self>) {
        let Some((sid, i)) = self.research_view.editing.clone() else {
            return;
        };
        if let Some(a) = self
            .session_by_id_mut(&sid)
            .and_then(|s| s.research.as_mut())
            .and_then(|r| r.plan.angles.get_mut(i))
        {
            f(a);
            self.persist_session(&sid, cx);
            cx.notify();
        }
    }

    fn begin_editing(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        // Closing the last edit drops blank rows, which moves the ones below up.
        let blank = |r: &ResearchState| r.plan.angles.iter().take(i).filter(|a| a.is_blank()).count();
        let i = i - self.active_session().research.as_ref().map_or(0, blank);
        self.finish_editing(cx);
        let sess = self.active_session();
        let sid = sess.id.clone();
        let Some(a) = sess.research.as_ref().and_then(|r| r.plan.angles.get(i)).cloned() else {
            return;
        };
        self.research_view.editing = Some((sid, i));
        self.research_view.task_input.update(cx, |s, cx| s.set_value(a.task, window, cx));
        self.research_view.title_input.update(cx, |s, cx| {
            s.set_value(a.title, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Ends editing; an angle left blank goes away.
    fn finish_editing(&mut self, cx: &mut Context<Self>) {
        let sid = match self.research_view.editing.take() {
            Some((sid, _)) => sid,
            None => self.active_session().id.clone(),
        };
        if let Some(r) = self.session_by_id_mut(&sid).and_then(|s| s.research.as_mut()) {
            r.plan.tidy();
        }
        self.persist_session(&sid, cx);
        cx.notify();
    }

    fn add_angle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(cx);
        let Some(r) = self.active_session_mut().research.as_mut() else {
            return;
        };
        r.plan.angles.push(ResearchAngle::default());
        let i = r.plan.angles.len() - 1;
        // Not `begin_editing`: it would drop the still empty angle.
        self.research_view.editing = Some((self.active_session().id.clone(), i));
        self.research_view.task_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.research_view.title_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn remove_angle(&mut self, i: usize, cx: &mut Context<Self>) {
        self.research_view.editing = None;
        if let Some(r) = self.active_session_mut().research.as_mut()
            && i < r.plan.angles.len()
        {
            let a = r.plan.angles.remove(i);
            let sid = self.active_session().id.clone();
            self.research_view.removed = (!a.is_blank()).then_some((sid, i, a));
        }
        self.finish_editing(cx);
    }

    fn undo_remove_angle(&mut self, cx: &mut Context<Self>) {
        self.finish_editing(cx);
        let Some((sid, i, a)) = self.research_view.removed.take() else {
            return;
        };
        if let Some(r) = self.session_by_id_mut(&sid).and_then(|s| s.research.as_mut()) {
            let i = i.min(r.plan.angles.len());
            r.plan.angles.insert(i, a);
        }
        self.persist_session(&sid, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------- rendering

    /// Row above the composer that leads back into the view.
    pub(super) fn render_research_bar(&self, p: &OledPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sess = self.active_session();
        let r = sess.research.as_ref()?;
        if self.research_is_open() || sess.mode() != SessionMode::Research {
            return None;
        }
        let (label, tone) = badge_for(sess, r, self.is_running());
        let interactive = !self.has_modal_overlay_open();
        Some(
            div()
                .mb_2()
                .px_3()
                .py_1p5()
                .rounded(crate::ui::palette::corner(8.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line_strong)
                .flex()
                .items_center()
                .gap_2()
                .child(status_badge(p, label, tone).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(self.fs(12.))
                        .text_color(p.ink_2)
                        .truncate()
                        .child(question_text(sess, r).split_whitespace().collect::<Vec<_>>().join(" ")),
                )
                .child(
                    self.research_button("research-bar-open", "Open research", ButtonVariant::Secondary, interactive, p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.has_modal_overlay_open() {
                                this.open_research(cx);
                            }
                        })),
                )
                .into_any_element(),
        )
    }

    fn research_button(
        &self,
        id: &'static str,
        label: &'static str,
        variant: ButtonVariant,
        enabled: bool,
        p: &OledPalette,
    ) -> gpui_kit::Stateful<Div> {
        a11y_button(action_button(id, p, variant, label, self.fs(12.), self.rad()), p.signal, label, enabled)
            .when(!enabled, |d| d.opacity(0.5).cursor_default())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }

    fn research_text_view(&self, id: String, text: &str, cx: &mut Context<Self>) -> TextView {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Chat);
        let p = self.palette();
        let sess = self.active_session();
        let wd = sess.has_folder().then_some(sess.working_dir.as_str());
        let (state, _) = self
            .markdown_pool
            .borrow_mut()
            .get_or_update(&id, text, wd, false, cx);
        crate::ui::answer_table::with_tables(TextView::new(&state), p.ink_1, &p)
            .list_style(crate::ui::numbered_list::markers(text, self.fs(15.)))
            .on_link_click(Self::chat_link_handler(cx))
            .selectable(true)
    }

    pub(super) fn render_research_stage(
        &mut self,
        stage_w: f32,
        left_pad: f32,
        right_pad: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Chat);
        let p = self.palette();
        let Some(r) = self.active_session().research.clone() else {
            return div().into_any_element();
        };
        let running = self.is_running();
        if self.research_view.shown != self.active_session().id {
            self.research_view.shown = self.active_session().id.clone();
            self.research_view.to_top();
        }
        let doc = r
            .report
            .as_ref()
            .filter(|_| r.phase == ResearchPhase::Done)
            .map(|rep| {
                let dir = self.active_session().has_folder().then(|| self.active_session().working_dir.clone());
                self.research_view.doc_for(&rep.markdown, dir.as_deref())
            });
        let question = question_text(self.active_session(), &r);
        let heading = doc
            .as_ref()
            .map(|d| d.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| question.clone());

        let mut items: Vec<AnyElement> = Vec::new();
        let width = if doc.is_some() { READ_W * f32::from(self.fs(15.)) / 15. } else { PLAN_W };
        let column = |el: AnyElement| {
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(div().w_full().max_w(px(width)).min_w_0().child(el))
                .into_any_element()
        };
        if let Some(req) = self.active_session().pending_approval.clone() {
            let sid = self.active_session().id.clone();
            let card = self.render_inline_approval_card(&sid, &req, &p, cx);
            items.push(column(div().pb_5().child(card).into_any_element()));
        }
        items.push(column(self.render_research_heading(&heading, &question, doc.as_deref(), &r, &p)));

        let first_section = items.len();
        let mut follow_ups = None;
        let mut source_check = None;
        let show_rail = doc.is_some() && stage_w >= RAIL_MIN_STAGE_W;
        if let Some(doc) = &doc {
            for (i, s) in doc.sections.iter().enumerate() {
                items.push(column(self.render_report_section(i, s, &p, cx)));
            }
            source_check = Some(items.len());
            let body = self.render_source_check(&r, running, &p, cx);
            items.push(column(self.research_section("Source check", body, &p)));
            if !show_rail && !doc.sources.is_empty() {
                let list = self.render_sources(&doc.sources, &r, "research-src-end", &p);
                items.push(column(self.research_section(&count(doc.sources.len(), "source"), list, &p)));
            }
            if !show_rail && !doc.files.is_empty() {
                let list = self.render_files(&doc.files, "research-file-end", &p, cx);
                items.push(column(self.research_section(&count(doc.files.len(), "project file"), list, &p)));
            }
            let (asked, last) = self.render_follow_ups(&r, &p, cx);
            if !asked.is_empty() {
                follow_ups = Some(items.len());
                if self.research_view.follow {
                    self.research_view.picked = None;
                    self.research_view.scroll.scroll_to_top_of_item(items.len() + last);
                }
                items.extend(asked.into_iter().map(column));
            }
            if !r.researchers.is_empty() {
                let rows = self.render_researchers(&r, running, &p, cx);
                items.push(column(self.research_section("How it was researched", rows, &p)));
            }
        } else {
            items.extend(self.render_research_progress(&r, running, &p, cx).into_iter().map(column));
        }

        self.research_view.follow = false;

        let header = self.render_research_header(&r, running, left_pad, right_pad, &p, cx);
        let rail = doc
            .as_ref()
            .filter(|_| show_rail)
            .map(|d| self.render_research_rail(d, &r, first_section, source_check, follow_ups, &p, cx));

        div()
            .id("research-stage")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(p.bg_0)
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pl(px(left_pad))
                    .pr(px(right_pad))
                    .flex()
                    .gap_6()
                    .when_some(rail, |d, rail| d.child(rail))
                    .child(
                        div()
                            .id("research-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.research_view.scroll)
                            .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                                if this.research_view.picked.take().is_some() {
                                    cx.notify();
                                }
                            }))
                            .pt_6()
                            .pb_8()
                            .children(items),
                    ),
            )
            .into_any_element()
    }

    fn render_research_header(
        &self,
        r: &ResearchState,
        running: bool,
        left_pad: f32,
        right_pad: f32,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (label, tone) = badge_for(self.active_session(), r, running);
        let interactive = !self.has_modal_overlay_open();
        let stopping = self
            .active_runs
            .get(&self.active_session().id)
            .is_some_and(|run| run.cancelling);
        let mut actions: Vec<AnyElement> = Vec::new();
        if running {
            let name = if stopping { "Stopping…" } else { "Stop" };
            actions.push(
                self.research_button("research-stop", name, ButtonVariant::Secondary, interactive && !stopping, p)
                    .on_click(cx.listener(|this, _, _, cx| this.stop_run_shortcut(cx)))
                    .into_any_element(),
            );
        } else {
            if r.phase == ResearchPhase::Done {
                if r.report.as_ref().is_some_and(|x| x.path.is_some()) {
                    actions.push(
                        self.research_button("research-file", "Open file", ButtonVariant::Ghost, interactive, p)
                            .on_click(cx.listener(|this, _, _, cx| this.open_report_file(cx)))
                            .into_any_element(),
                    );
                    let saving = self.research_view.saving_pdf.is_some();
                    let name = if saving { "Saving PDF…" } else { "Save as PDF" };
                    actions.push(
                        self.research_button("research-pdf", name, ButtonVariant::Ghost, interactive && !saving, p)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.has_modal_overlay_open() {
                                    return;
                                }
                                let sid = this.active_session().id.clone();
                                if let Err(e) = this.save_report_pdf(&sid, cx) {
                                    this.status_notice = Some(e);
                                    cx.notify();
                                }
                            }))
                            .into_any_element(),
                    );
                }
                actions.push(
                    self.research_button("research-copy", "Copy report", ButtonVariant::Ghost, interactive, p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(rep) = this.active_session().research.as_ref().and_then(|r| r.report.as_ref()) {
                                cx.write_to_clipboard(ClipboardItem::new_string(rep.markdown.clone()));
                                this.status_notice = Some("Copied the report".into());
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            let start = matches!(r.phase, ResearchPhase::Ready | ResearchPhase::Stopped | ResearchPhase::Failed)
                && !r.plan.angles.is_empty();
            actions.push(
                self.research_button(
                    "research-new",
                    "New research",
                    if start { ButtonVariant::Ghost } else { ButtonVariant::Secondary },
                    interactive,
                    p,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.has_modal_overlay_open() {
                        this.new_research(window, cx);
                    }
                }))
                .into_any_element(),
            );
            if start {
                let name = if r.phase == ResearchPhase::Ready { "Start research" } else { "Run the plan again" };
                actions.push(
                    self.research_button("research-start", name, ButtonVariant::Primary, interactive && r.can_start(), p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.has_modal_overlay_open() {
                                let sid = this.active_session().id.clone();
                                this.start_research_or_notice(&sid, cx);
                            }
                        }))
                        .into_any_element(),
                );
            }
        }
        let bar = div()
            .w_full()
            .py_1p5()
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_2()
            .gap_y_1p5()
            .child(
                a11y_button(chrome_pill("research-back", p, false, self.rad()), p.signal, "Back to chat", interactive)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|this, _, _, cx| this.close_research(cx)))
                    .child(svg().path("icons/reply.svg").size(px(12.)).text_color(p.ink_2))
                    .child(div().text_size(self.fs(12.)).text_color(p.ink_1).child("Chat"))
                    .child(kbd_chip(p, "Esc")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .text_size(self.fs(13.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .truncate()
                            .child("Research"),
                    )
                    .child(status_badge(p, label, tone).flex_shrink_0()),
            )
            .child(div().flex_shrink_0().flex().items_center().gap_1p5().children(actions));
        // The rule spans the stage only, not the space under the side panels.
        div().w_full().flex_shrink_0().pl(px(left_pad)).pr(px(right_pad)).child(bar).into_any_element()
    }

    fn render_research_heading(
        &self,
        heading: &str,
        question: &str,
        doc: Option<&ReportDoc>,
        r: &ResearchState,
        p: &OledPalette,
    ) -> AnyElement {
        let sub = match doc {
            Some(d) => {
                let mut parts = Vec::new();
                if !d.sources.is_empty() || d.files.is_empty() {
                    parts.push(count(d.sources.len(), "source"));
                }
                if !d.files.is_empty() {
                    parts.push(count(d.files.len(), "project file"));
                }
                parts.push(count(r.researchers.len(), "researcher"));
                parts.push(research::options_text(&r.options));
                if let Some(c) = r.report.as_ref().and_then(|x| x.check.as_ref()) {
                    parts.push(research::check_summary(c));
                }
                parts.retain(|t| !t.is_empty());
                Some(parts.join(" · "))
            }
            None => Some(r.plan.summary.trim().to_string()).filter(|s| !s.is_empty()),
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("research-title")
                    .role(Role::Heading)
                    .text_size(self.fs(if doc.is_some() { 24. } else { 19. }))
                    .line_height(gpui_kit::relative(1.25))
                    .font_semibold()
                    .text_color(p.ink_1)
                    .child(heading.to_string()),
            )
            .when(doc.is_some() && heading != question, |d| {
                d.child(
                    div()
                        .text_size(self.fs(13.))
                        .text_color(p.ink_2)
                        .line_clamp(3)
                        .child(question.to_string()),
                )
            })
            .when_some(sub, |d, sub| {
                let size = if doc.is_some() { 12. } else { 14. };
                d.child(div().text_size(self.fs(size)).text_color(p.ink_2).child(sub))
            })
            .into_any_element()
    }

    fn research_section(&self, title: &str, body: AnyElement, p: &OledPalette) -> AnyElement {
        div()
            .w_full()
            .pt(px(30.))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!("research-h-{title}"))))
                    .role(Role::Heading)
                    .text_size(self.fs(17.))
                    .font_semibold()
                    .text_color(p.ink_1)
                    .child(title.to_string()),
            )
            .child(body)
            .into_any_element()
    }

    fn research_prose(&self, id: String, text: &str, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let inner_heading = self.fs(15.);
        div()
            .w_full()
            .text_size(self.fs(15.))
            .line_height(gpui_kit::relative(1.6))
            .text_color(p.ink_1)
            .child(self.research_text_view(id, text, cx).style(gpui_kit::component::text::TextViewStyle {
                // Sections are 17px, so what is inside them stays smaller.
                heading_font_size: Some(std::sync::Arc::new(move |_, _| inner_heading)),
                ..crate::ui::answer_table::style()
            }))
            .into_any_element()
    }

    fn render_report_section(
        &self,
        i: usize,
        (heading, blocks): &(Option<String>, Vec<Block>),
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("research-sec-{}-{i}", self.active_session().id);
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_4()
            .children(blocks.iter().enumerate().map(|(n, b)| match b {
                // The first keeps the plain id, so a section without charts is what it always was.
                Block::Text(t) if n == 0 => self.research_prose(id.clone(), t, p, cx),
                Block::Text(t) => self.research_prose(format!("{id}-{n}"), t, p, cx),
                Block::Chart(c) => self.render_chart(format!("{id}-{n}"), c, p),
            }))
            .into_any_element();
        match heading {
            Some(h) => self.research_section(h, body, p),
            None => div().w_full().pt_5().child(body).into_any_element(),
        }
    }

    fn render_chart(&self, id: String, c: &Chart, p: &OledPalette) -> AnyElement {
        let small = self.fs(12.5);
        let plot = if c.line {
            div()
                .h(px(200.))
                .w_full()
                .child(
                    gpui_kit::component::chart::LineChart::new(c.points.clone())
                        .id(SharedString::from(format!("{id}-line")))
                        .x(|(l, _): &(String, f64)| SharedString::from(l.clone()))
                        .y(|(_, v)| *v)
                        .stroke(gpui_kit::Hsla::from(p.signal))
                        .linear()
                        .y_axis(true)
                        .y_tick_format(chart::tick)
                        // More names than this run into each other.
                        .x_tick_count(6)
                        .grid_dashed(false)
                        .tooltip_value(|_, v| chart::number(v).into())
                        .appear(false),
                )
                .into_any_element()
        } else {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .children(c.points.iter().map(|(l, v)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_size(small)
                        .child(div().w(gpui_kit::relative(0.3)).flex_shrink_0().text_color(p.ink_2).child(l.clone()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .h(px(14.))
                                        // Room for the number beside the longest bar.
                                        .w(gpui_kit::relative(c.share(*v) * 0.76))
                                        .min_w(px(1.))
                                        .rounded_r(crate::ui::palette::corner(4.))
                                        .bg(p.signal),
                                )
                                .child(div().flex_shrink_0().text_color(p.ink_1).child(chart::number(*v))),
                        )
                }))
                .into_any_element()
        };
        div()
            .id(ElementId::Name(SharedString::from(id)))
            .role(Role::Image)
            .aria_label(c.spoken())
            .w_full()
            .py_2()
            .flex()
            .flex_col()
            .gap_3()
            .when(!c.title.is_empty(), |d| {
                d.child(div().text_size(self.fs(13.)).font_medium().text_color(p.ink_1).child(c.title.clone()))
            })
            .child(plot)
            .into_any_element()
    }

    fn render_research_rail(
        &self,
        doc: &ReportDoc,
        r: &ResearchState,
        first_section: usize,
        source_check: Option<usize>,
        follow_ups: Option<usize>,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interactive = !self.has_modal_overlay_open();
        let scroll = &self.research_view.scroll;
        // A little below the edge, so a section that was just jumped to counts as the one being read.
        let top = scroll.bounds().top() - scroll.offset().y + px(48.);
        let label = |t: String| {
            div().px_2().pb_1().text_size(self.fs(12.)).font_medium().text_color(p.ink_2).child(t)
        };
        let headings: Vec<(usize, String)> = doc
            .sections
            .iter()
            .enumerate()
            .filter_map(|(i, (h, _))| h.clone().map(|h| (first_section + i, h)))
            .chain(source_check.map(|i| (i, "Source check".to_string())))
            .chain(follow_ups.map(|i| (i, "Follow-ups".to_string())))
            .collect();
        // The section being read: the last heading at or above the top of the page.
        let current = self.research_view.picked.or_else(|| {
            headings
                .iter()
                .rev()
                .find(|(i, _)| scroll.bounds_for_item(*i).is_some_and(|b| b.top() <= top))
                .map(|(i, _)| *i)
        });
        let hover = p.hover;
        div()
            .id("research-rail")
            .w(px(RAIL_W))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.research_view.rail_scroll)
            .pt_6()
            .pb_8()
            .flex()
            .flex_col()
            .when(!headings.is_empty(), |d| {
                d.child(label("Contents".into())).children(headings.into_iter().map(|(item, h)| {
                    let on = current == Some(item);
                    a11y_button(
                        div().id(("research-toc", item)),
                        p.signal,
                        format!("Go to {h}"),
                        interactive,
                    )
                    .px_2()
                    .py_1()
                    .rounded(crate::ui::palette::corner(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .when(on, |d| d.bg(p.bg_2))
                    .text_size(self.fs(12.5))
                    .text_color(if on { p.ink_1 } else { p.ink_2 })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.research_view.picked = Some(item);
                        this.research_view.scroll.scroll_to_top_of_item(item);
                        cx.notify();
                    }))
                    .child(h)
                }))
                .child(div().h(px(20.)).flex_shrink_0())
            })
            .when(!doc.sources.is_empty(), |d| {
                d.child(label(count(doc.sources.len(), "source")))
                    .child(self.render_sources(&doc.sources, r, "research-src", p))
                    .child(div().h(px(20.)).flex_shrink_0())
            })
            .when(!doc.files.is_empty(), |d| {
                d.child(label(count(doc.files.len(), "project file")))
                    .child(self.render_files(&doc.files, "research-file", p, cx))
            })
            .into_any_element()
    }

    fn render_files(
        &self,
        files: &[(String, Option<u32>)],
        id: &'static str,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interactive = !self.has_modal_overlay_open();
        let hover = p.hover;
        div()
            .w_full()
            .flex()
            .flex_col()
            .children(files.iter().enumerate().map(|(i, (path, line))| {
                let (path, line) = (path.clone(), *line);
                let (dir, name) = path.rsplit_once(['/', '\\']).unwrap_or(("", &path));
                let (dir, name) = (dir.to_string(), name.to_string());
                a11y_button(div().id((id, i)), p.signal, format!("Open {path}"), interactive)
                    .role(Role::Link)
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(crate::ui::palette::corner(6.))
                    .cursor_pointer()
                    .hover(move |st| st.bg(hover))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.has_modal_overlay_open() {
                            this.open_file_at(path.clone(), line, window, cx);
                        }
                    }))
                    .child(div().text_size(self.fs(12.5)).text_color(p.ink_1).truncate().child(name))
                    .when(!dir.is_empty(), |d| {
                        d.child(div().text_size(self.fs(11.5)).text_color(p.ink_2).truncate().child(dir))
                    })
            }))
            .into_any_element()
    }

    fn render_sources(&self, sources: &[Source], r: &ResearchState, id: &'static str, p: &OledPalette) -> AnyElement {
        let check = r.report.as_ref().and_then(|x| x.check.as_ref());
        let interactive = !self.has_modal_overlay_open();
        let hover = p.hover;
        div()
            .w_full()
            .flex()
            .flex_col()
            .children(sources.iter().enumerate().map(|(i, s)| {
                let url = s.url.clone();
                let tip = s.url.clone();
                let link = check.and_then(|c| c.links.iter().find(|l| l.url == s.url));
                let broken = link.is_some_and(|l| l.state == LinkState::Missing);
                let mut under = Vec::new();
                if s.label != research::domain(&s.url) {
                    under.push(research::domain(&s.url).to_string());
                }
                if let Some(l) = link.filter(|l| broken && !l.note.is_empty()) {
                    under.push(l.note.to_lowercase());
                } else if !research::on_allowed_site(&s.url, &r.options.sites) {
                    under.push("outside your sites".into());
                }
                let under = under.join(" · ");
                let name = if broken { format!("Open {} (broken link)", s.url) } else { format!("Open {}", s.url) };
                a11y_button(div().id((id, i)), p.signal, name, interactive)
                    .role(Role::Link)
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(crate::ui::palette::corner(6.))
                    .cursor_pointer()
                    .hover(move |st| st.bg(hover))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(div().text_size(self.fs(12.5)).text_color(p.ink_1).truncate().child(s.label.clone()))
                    .when(!under.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(self.fs(11.5))
                                .text_color(if broken { p.diff_del_fg } else { p.ink_2 })
                                .truncate()
                                .child(under),
                        )
                    })
            }))
            .into_any_element()
    }

    /// What did not hold up first, then what did.
    fn render_source_check(&self, r: &ResearchState, running: bool, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let interactive = !self.has_modal_overlay_open();
        let none = SourceCheck::default();
        let check = r.report.as_ref().and_then(|x| x.check.as_ref());
        let c = check.unwrap_or(&none);
        let summary = research::check_summary(c);
        let now = r.report.as_ref().and_then(|x| x.checking.as_ref());
        let text = if let Some(now) = now {
            if now.links.is_empty() {
                "Opening the links in the report…".to_string()
            } else {
                "Links opened. A separate agent is comparing the key claims with their sources…".into()
            }
        } else if check.is_none() {
            "The sources of this report have not been checked.".into()
        } else {
            let mut t = if summary.is_empty() { String::new() } else { format!("{summary}.") };
            if let Some(why) = &c.problem {
                let rest = if c.claims.is_empty() {
                    "The claims were not checked."
                } else {
                    "The claims below are from the check before."
                };
                t = format!("{t} {why} {rest}").trim().to_string();
            } else if c.claims.is_empty() {
                t = format!("{t} The claims were not compared with their sources.").trim().to_string();
            }
            let mut chars = t.chars();
            chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
        };
        let verdict_rank = |v: ClaimVerdict| match v {
            ClaimVerdict::Unsupported => 0u8,
            ClaimVerdict::Partly => 1,
            ClaimVerdict::Unreachable => 2,
            ClaimVerdict::Supported => 3,
        };
        let mut claims: Vec<_> = c.claims.iter().collect();
        if !claims.is_sorted_by_key(|x| verdict_rank(x.verdict)) {
            claims.sort_by_key(|x| verdict_rank(x.verdict));
        }
        let rows: Vec<AnyElement> = claims
            .into_iter()
            .enumerate()
            .map(|(i, x)| {
                let mark = match x.verdict {
                    ClaimVerdict::Supported => {
                        svg().path("icons/check.svg").size(px(12.)).text_color(p.diff_add_fg).into_any_element()
                    }
                    ClaimVerdict::Unsupported => {
                        svg().path("icons/close.svg").size(px(12.)).text_color(p.diff_del_fg).into_any_element()
                    }
                    ClaimVerdict::Partly | ClaimVerdict::Unreachable => {
                        div().size(px(8.)).rounded_full().border_1().border_color(p.ink_2).into_any_element()
                    }
                };
                let note = match x.note.trim() {
                    "" => research::verdict_label(x.verdict).to_string(),
                    n => format!("{}. {n}", research::verdict_label(x.verdict)),
                };
                let source = x.source.trim().to_string();
                let is_link = source.starts_with("https://") || source.starts_with("http://");
                div()
                    .w_full()
                    .py_3()
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(div().pt(px(4.)).w(px(12.)).flex_shrink_0().flex().justify_center().child(mark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_size(self.fs(13.))
                            .line_height(gpui_kit::relative(1.5))
                            .child(div().text_color(p.ink_1).child(x.claim.clone()))
                            .child(div().text_color(p.ink_2).child(note))
                            .when(!source.is_empty(), |d| {
                                let shown = if is_link { research::domain(&source).to_string() } else { source.clone() };
                                if !is_link {
                                    return d.child(div().text_size(self.fs(12.)).text_color(p.ink_2).child(shown));
                                }
                                let tip = source.clone();
                                d.child(
                                    a11y_button(div().id(("research-claim", i)), p.signal, format!("Open {source}"), interactive)
                                        .role(Role::Link)
                                        .self_start()
                                        .rounded(crate::ui::palette::corner(4.))
                                        .cursor_pointer()
                                        .text_size(self.fs(12.))
                                        .text_color(p.ink_1)
                                        .underline()
                                        .tooltip(move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                                        .on_click(move |_, _, cx| cx.open_url(&source))
                                        .child(shown),
                                )
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(240.))
                            .text_size(self.fs(13.))
                            .line_height(gpui_kit::relative(1.5))
                            .text_color(p.ink_2)
                            .child(text),
                    )
                    .when(!running, |d| {
                        let name = if check.is_some() { "Check again" } else { "Check sources" };
                        d.child(
                            self.research_button("research-check", name, ButtonVariant::Secondary, interactive, p)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let sid = this.active_session().id.clone();
                                    if let Err(e) = this.start_source_check(&sid, cx) {
                                        this.status_notice = Some(e);
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            )
            .child(div().w_full().pt_1().children(rows))
            .into_any_element()
    }

    /// Depth, where to look and which sites, under a plan that can still be changed.
    fn render_research_options(&self, r: &ResearchState, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let interactive = !self.has_modal_overlay_open();
        let o = &r.options;
        let has_folder = self.active_session().has_folder();
        let row = |name: &'static str, control: AnyElement, hint: Option<&'static str>| {
            div()
                .w_full()
                .flex()
                .items_start()
                .gap_3()
                .child(div().w(px(64.)).flex_shrink_0().pt(px(6.)).text_size(self.fs(12.5)).text_color(p.ink_2).child(name))
                .child(div().flex_1().min_w_0().flex().flex_col().gap_1p5().child(control).when_some(hint, |d, t| {
                    d.child(div().text_size(self.fs(12.)).line_height(gpui_kit::relative(1.5)).text_color(p.ink_2).child(t))
                }))
        };
        let depth = self.research_choice(
            "research-depth", "Depth", ResearchDepth::ALL, o.depth, ResearchDepth::label, |o, v| o.depth = v, p, cx,
        );
        let scope = self.research_choice(
            "research-scope", "Sources", ResearchScope::ALL, o.scope, ResearchScope::label, |o, v| o.scope = v, p, cx,
        );
        let editing = self.research_view.editing_sites.as_deref() == Some(self.active_session().id.as_str());
        let sites = if editing {
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(div().flex_1().min_w_0().child(Input::new(&self.research_view.sites_input)))
                .child(
                    self.research_button("research-sites-done", "Done", ButtonVariant::Secondary, interactive, p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.research_view.editing_sites = None;
                            cx.notify();
                        })),
                )
        } else {
            let (text, button) =
                if o.sites.is_empty() { ("Any site".to_string(), "Limit to sites") } else { (o.sites.join(", "), "Change sites") };
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_h(px(28.))
                .child(div().min_w_0().text_size(self.fs(13.)).text_color(p.ink_1).child(text))
                .child(
                    self.research_button("research-sites-edit", button, ButtonVariant::Ghost, interactive, p)
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, window, cx| this.begin_editing_sites(window, cx))),
                )
        };
        div()
            .w_full()
            .pt_6()
            .flex()
            .flex_col()
            .gap_3()
            .child(row("Depth", depth, Some(depth_text(o.depth))))
            .when(has_folder, |d| d.child(row("Sources", scope, None)))
            .when(o.scope != ResearchScope::Project, |d| {
                let hint = "Separate sites with commas. A link to any other site is marked in the report.";
                d.child(row("Sites", sites.into_any_element(), editing.then_some(hint)))
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn research_choice<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        group: &'static str,
        all: [T; 3],
        now: T,
        label: fn(T) -> &'static str,
        set: fn(&mut ResearchOptions, T),
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interactive = !self.has_modal_overlay_open();
        let hover = p.hover;
        div()
            .self_start()
            .p(px(2.))
            .rounded(crate::ui::palette::corner(8.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .children(all.into_iter().enumerate().map(|(i, v)| {
                let on = v == now;
                crate::ui::a11y::a11y_option(
                    div().id((id, i)),
                    p.signal,
                    format!("{group}: {}", label(v)),
                    on,
                    interactive,
                )
                .px_2p5()
                .py(px(3.))
                .rounded(crate::ui::palette::corner(6.))
                .text_size(self.fs(12.5))
                .text_color(if on { p.ink_1 } else { p.ink_2 })
                .when(on, |d| d.bg(p.bg_3).font_medium())
                .when(!on, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let sid = this.active_session().id.clone();
                    this.set_research_options(&sid, |o| set(o, v), cx);
                }))
                .child(label(v))
            }))
            .into_any_element()
    }

    fn begin_editing_sites(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sess = self.active_session();
        let sid = sess.id.clone();
        let text = sess.research.as_ref().map(|r| r.options.sites.join(", ")).unwrap_or_default();
        self.research_view.sites_input.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        self.research_view.editing_sites = Some(sid);
        cx.notify();
    }

    /// Everything before there is a report: planning, the plan, the researchers, or what went wrong.
    fn render_research_progress(
        &self,
        r: &ResearchState,
        running: bool,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use ResearchPhase::*;
        let sess = self.active_session();
        let entries = &sess.entries[r.started_at.min(sess.entries.len())..];
        let note = |t: String| {
            div().w_full().pt_4().text_size(self.fs(13.)).text_color(p.ink_2).child(t).into_any_element()
        };
        let mut out = Vec::new();
        let planning = matches!(r.phase, Planning | NeedsInput | Ready);
        if running && planning {
            let text = if r.plan.angles.is_empty() {
                "Splitting the question into separate angles. No researcher goes out until you start the plan."
            } else {
                "Changing the plan as you asked."
            };
            out.push(note(text.into()));
            if r.plan.angles.is_empty() {
                out.push(self.render_plan_skeleton(p));
            } else {
                out.push(div().opacity(0.55).child(self.render_plan_rows(r, false, p, cx)).into_any_element());
            }
            return out;
        }
        if r.phase == Ready {
            out.push(self.render_plan_rows(r, true, p, cx));
            out.push(self.render_research_options(r, p, cx));
            let n = r.plan.angles.iter().filter(|a| !a.is_blank()).count();
            let at_once = self.config.orchestration.global_max_workers.clamp(1, 12) as usize;
            out.push(note(if n == 0 {
                "The plan is empty. Add an angle, or describe the plan you want below.".into()
            } else if n > at_once {
                format!("Starting sends out {}, at most {at_once} at a time.", count(n, "researcher"))
            } else {
                format!("Starting sends out {}.", count(n, "researcher"))
            }));
            return out;
        }
        if running {
            let done = r
                .researchers
                .iter()
                .filter(|w| matches!(w.status, WorkerRunStatus::Done | WorkerRunStatus::Failed))
                .count();
            out.push(note(if r.researchers.is_empty() {
                "Deciding which researchers to send out…".into()
            } else if writing_report(r) {
                "All researchers are back. Comparing their findings and writing the report.".into()
            } else {
                format!("{done} of {} finished", count(r.researchers.len(), "researcher"))
            }));
            out.push(self.render_researchers(r, true, p, cx));
            // The report as it is written.
            let live = entries.iter().rev().find_map(|e| match e {
                FlightEntry::AgentTurn { id, body, streaming: true, .. } if !is_delegated_worker_id(id) => Some(body),
                _ => None,
            });
            if let Some(body) = live.filter(|b| writing_report(r) && !b.trim().is_empty()) {
                let id = format!("research-live-{}", sess.id);
                let body = crate::backend::handoff::strip_mu_delegate_blocks(body);
                out.push(div().pt_6().child(self.research_prose(id, &body, p, cx)).into_any_element());
            }
            return out;
        }
        // Not running, no report.
        let error = entries.iter().rev().find_map(|e| match e {
            FlightEntry::SystemNote { text, is_error: true } => Some(text.clone()),
            _ => None,
        });
        match r.phase {
            NeedsInput => {}
            Failed => out.push(note(match error {
                Some(e) => format!("The research ended without a report. {e}"),
                None => "The research ended without a report.".into(),
            })),
            _ => out.push(note(if r.researchers.is_empty() {
                "Stopped before any researcher went out.".into()
            } else {
                "Stopped. What the researchers found so far is kept below until you run the plan again.".into()
            })),
        }
        // A reply that is only a plan or a delegation is on screen as rows already.
        if r.phase != Stopped
            && let Some(body) = lead_body(entries).filter(|b| !b.contains("```mu_"))
        {
            let id = format!("research-reply-{}", sess.id);
            out.push(div().pt_4().child(self.research_prose(id, body, p, cx)).into_any_element());
        }
        if r.phase == NeedsInput {
            out.push(note(if r.skip_plan {
                "Answer below. The research starts right after.".into()
            } else {
                "Answer below. The plan comes next.".into()
            }));
        }
        if !r.researchers.is_empty() {
            out.push(self.render_researchers(r, false, p, cx));
        } else if !r.plan.angles.is_empty() {
            out.push(self.render_plan_rows(r, true, p, cx));
        }
        if plan_is_open(r) && !r.plan.angles.is_empty() {
            out.push(self.render_research_options(r, p, cx));
        }
        out
    }

    fn render_plan_skeleton(&self, p: &OledPalette) -> AnyElement {
        let (fill, line) = (p.bg_2, p.line);
        let rows = move || {
            let bar = |w: f32, h: f32| div().w(gpui_kit::relative(w)).h(px(h)).rounded(crate::ui::palette::corner(4.)).bg(fill);
            div().w_full().pt_4().children([0.34, 0.46, 0.28].map(|w| {
                div()
                    .w_full()
                    .py_4()
                    .border_b_1()
                    .border_color(line)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(bar(w, 13.))
                    .child(bar(0.92, 10.))
                    .child(bar(0.7, 10.))
            }))
        };
        if !self.motion().allow_ambient_pulse() {
            return rows().into_any_element();
        }
        crate::ui::live_layer::scene_pulse(
            crate::ui::live_layer::pulse_sine(PULSE_MS, 0.0, 0.55, 1.0, 0.0),
            rows(),
        )
    }

    fn render_plan_rows(&self, r: &ResearchState, editable: bool, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let interactive = editable && !self.has_modal_overlay_open();
        let sid = &self.active_session().id;
        let editing = self.research_view.editing.as_ref().filter(|(s, _)| s == sid).map(|(_, i)| *i);
        let rows: Vec<AnyElement> = r
            .plan
            .angles
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let row = div().w_full().py_3p5().border_b_1().border_color(p.line);
                if editable && editing == Some(i) {
                    return row
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(Input::new(&self.research_view.title_input))
                        .child(Textarea::new(&self.research_view.task_input))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_1p5()
                                .child(
                                    self.research_button("research-angle-remove", "Remove angle", ButtonVariant::Ghost, interactive, p)
                                        .on_click(cx.listener(move |this, _, _, cx| this.remove_angle(i, cx))),
                                )
                                .child(
                                    self.research_button("research-angle-done", "Done", ButtonVariant::Secondary, interactive, p)
                                        .on_click(cx.listener(|this, _, _, cx| this.finish_editing(cx))),
                                ),
                        )
                        .into_any_element();
                }
                let icon = |id: &'static str, path: &'static str, label: String| {
                    a11y_button(icon_button((id, i), p, 28., false, self.rad()), p.signal, label, interactive)
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .child(svg().path(path).size(px(13.)).text_color(p.ink_2))
                };
                row.flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(self.fs(14.))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child(a.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(self.fs(13.))
                                    .line_height(gpui_kit::relative(1.5))
                                    .text_color(p.ink_2)
                                    .line_clamp(4)
                                    .child(a.task.clone()),
                            ),
                    )
                    .when(editable, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .child(
                                    icon("research-edit", "icons/pencil.svg", format!("Edit {}", a.title))
                                        .on_click(cx.listener(move |this, _, window, cx| this.begin_editing(i, window, cx))),
                                )
                                .child(
                                    icon("research-remove", "icons/close.svg", format!("Remove {}", a.title))
                                        .on_click(cx.listener(move |this, _, _, cx| this.remove_angle(i, cx))),
                                ),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let can_add = r.plan.angles.len() < research::MAX_ANGLES;
        let removed = self
            .research_view
            .removed
            .as_ref()
            .filter(|(s, ..)| s == sid && can_add)
            .map(|(_, _, a)| research::short_title(if a.title.trim().is_empty() { &a.task } else { &a.title }));
        div()
            .w_full()
            .pt_3()
            .flex()
            .flex_col()
            .children(rows)
            .when_some(removed.filter(|_| editable), |d, title| {
                d.child(
                    div()
                        .pt_2()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(self.fs(12.5))
                        .text_color(p.ink_2)
                        .child(div().min_w_0().truncate().child(format!("Removed {title}")))
                        .child(
                            self.research_button("research-undo", "Undo", ButtonVariant::Ghost, interactive, p)
                                .on_click(cx.listener(|this, _, _, cx| this.undo_remove_angle(cx))),
                        ),
                )
            })
            .when(editable && can_add, |d| {
                d.child(
                    div().pt_2().ml(px(-9.)).flex().child(
                        self.research_button("research-add", "Add angle", ButtonVariant::Ghost, interactive, p)
                            .on_click(cx.listener(|this, _, window, cx| this.add_angle(window, cx))),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_researchers(&self, r: &ResearchState, running: bool, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let sess = self.active_session();
        let interactive = !self.has_modal_overlay_open();
        let pulse = self.motion().allow_ambient_pulse();
        let hover = p.hover;
        let rows: Vec<AnyElement> = r
            .researchers
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let key = format!("{}|{}|{}", sess.id, w.id, i);
                let open = self.research_view.expanded.contains(&key);
                let live = sess.active_workers.iter().find(|a| running && a.id == w.id && a.task == w.task);
                let state = match w.status {
                    WorkerRunStatus::Queued => "Waiting".to_string(),
                    WorkerRunStatus::Running => live
                        .map(|a| {
                            let tool = a.activity.tool.trim().trim_end_matches(':');
                            match (tool, a.activity.arg.trim()) {
                                // Between tools the preview is the last tool line, often without its argument.
                                ("", _) => match a.preview.trim().trim_end_matches(':') {
                                    "WebSearch" => "Searching the web…".into(),
                                    "WebFetch" => "Reading a page…".into(),
                                    text => text.to_string(),
                                },
                                ("WebSearch", "") => "Searching the web…".into(),
                                ("WebFetch", "") => "Reading a page…".into(),
                                (tool, "") => tool.to_string(),
                                (tool, arg) => format!("{tool}: {arg}"),
                            }
                        })
                        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| "Working…".into()),
                    WorkerRunStatus::Done if w.source_count == 0 => "Done, no web sources".into(),
                    WorkerRunStatus::Done => format!("Done, {}", count(w.source_count, "source")),
                    WorkerRunStatus::Failed => "Did not finish".into(),
                };
                let elapsed = match (w.status, w.since) {
                    (WorkerRunStatus::Running, Some(t)) => t.elapsed().as_millis() as u64,
                    _ => w.duration_ms,
                };
                let meta = if elapsed == 0 {
                    w.model_name.clone()
                } else {
                    let ms = u32::try_from(elapsed).unwrap_or(u32::MAX);
                    format!("{} · {}", w.model_name, crate::ui::activity::format_duration(ms))
                };
                let mark = match w.status {
                    WorkerRunStatus::Done => {
                        svg().path("icons/check.svg").size(px(12.)).text_color(p.diff_add_fg).into_any_element()
                    }
                    WorkerRunStatus::Failed => {
                        svg().path("icons/close.svg").size(px(12.)).text_color(p.diff_del_fg).into_any_element()
                    }
                    WorkerRunStatus::Queued => {
                        div().size(px(7.)).rounded_full().border_1().border_color(p.ink_3).into_any_element()
                    }
                    WorkerRunStatus::Running => {
                        let dot = div().size(px(7.)).rounded_full().bg(p.signal);
                        let phase = lane_phase(i);
                        if pulse {
                            crate::ui::live_layer::scene_pulse(
                                crate::ui::live_layer::pulse_sine(PULSE_MS, phase, 0.35, 1.0, 0.0),
                                dot,
                            )
                        } else {
                            dot.into_any_element()
                        }
                    }
                };
                let findings = open.then(|| {
                    Some(w.findings.clone()).filter(|t| !t.trim().is_empty())
                });
                let toggle = key.clone();
                div()
                    .w_full()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        a11y_button(
                            div().id(("research-row", i)),
                            p.signal,
                            format!("{}: {state}. {} findings", w.title, if open { "Hide" } else { "Show" }),
                            interactive,
                        )
                        .aria_expanded(open)
                        .w_full()
                        .py_3()
                        .px_2()
                        .rounded(crate::ui::palette::corner(6.))
                        .flex()
                        .items_center()
                        .gap_3()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.research_view.expanded.remove(&toggle) {
                                this.research_view.expanded.insert(toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(div().w(px(12.)).flex_shrink_0().flex().justify_center().child(mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(self.fs(13.5))
                                        .font_medium()
                                        .text_color(p.ink_1)
                                        .truncate()
                                        .child(w.title.clone()),
                                )
                                .child(div().text_size(self.fs(12.)).text_color(p.ink_2).truncate().child(state.clone())),
                        )
                        .child(div().flex_shrink_0().text_size(self.fs(12.)).text_color(p.ink_2).child(meta))
                        .child(
                            svg()
                                .path(if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" })
                                .size(px(11.))
                                .flex_shrink_0()
                                .text_color(p.ink_2),
                        ),
                    )
                    .when_some(findings, |d, findings| {
                        d.child(
                            div()
                                .pl(px(32.))
                                .pr_2()
                                .pb_4()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .text_size(self.fs(12.5))
                                        .line_height(gpui_kit::relative(1.5))
                                        .text_color(p.ink_2)
                                        .child(w.task.clone()),
                                )
                                .child(match findings {
                                    Some(text) => div()
                                        .text_size(self.fs(13.5))
                                        .text_color(p.ink_1)
                                        .child(self.research_text_view(format!("research-find-{key}"), &text, cx))
                                        .into_any_element(),
                                    None => div()
                                        .text_size(self.fs(12.5))
                                        .text_color(p.ink_2)
                                        .child("Nothing reported yet.")
                                        .into_any_element(),
                                }),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        div().w_full().pt_3().flex().flex_col().children(rows).into_any_element()
    }

    /// Questions asked about the finished report with their answers, and where the last one starts.
    fn render_follow_ups(&self, r: &ResearchState, p: &OledPalette, cx: &mut Context<Self>) -> (Vec<AnyElement>, usize) {
        let sess = self.active_session();
        let Some(rep) = &r.report else {
            return (Vec::new(), 0);
        };
        let from = rep.entries_len.min(sess.entries.len());
        let Some(first) = sess.entries[from..].iter().position(|e| matches!(e, FlightEntry::Prompt { .. })) else {
            return (Vec::new(), 0);
        };
        let start = from + first;
        // ponytail: last 40 entries, older follow-ups stay in the chat; window this if threads get long.
        let start = start.max(sess.entries.len().saturating_sub(40));
        let heading = self.research_section("Follow-ups", div().into_any_element(), p);
        let mut out = vec![div().w_full().mt(px(30.)).border_t_1().border_color(p.line).child(heading).into_any_element()];
        let mut last = 0;
        for (i, e) in sess.entries.iter().enumerate().skip(start) {
            match e {
                FlightEntry::Prompt { text, .. } => {
                    last = out.len();
                    out.push(
                        div()
                            .w_full()
                            .pt_5()
                            .pb_1()
                            .text_size(self.fs(15.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .child(text.clone())
                            .into_any_element(),
                    );
                }
                FlightEntry::AgentTurn { id, body, streaming, .. } if !is_delegated_worker_id(id) => {
                    let id = format!("research-follow-{}-{i}", sess.id);
                    if !body.trim().is_empty() {
                        let body = crate::backend::handoff::strip_mu_delegate_blocks(body);
                        out.push(self.research_prose(id, &body, p, cx));
                    } else if *streaming {
                        out.push(
                            div().text_size(self.fs(13.)).text_color(p.ink_2).child("Working on it…").into_any_element(),
                        );
                    }
                }
                FlightEntry::SystemNote { text, is_error: true } => out.push(
                    div().py_2().text_size(self.fs(13.)).text_color(p.diff_del_fg).child(text.clone()).into_any_element(),
                ),
                _ => {}
            }
        }
        (out, last)
    }

    /// Prints the report to a PDF beside its saved file and opens it. Returns where it will be.
    fn save_report_pdf(&mut self, sid: &str, cx: &mut Context<Self>) -> Result<String, String> {
        if self.research_view.saving_pdf.is_some() {
            return Err("A PDF is being saved already".into());
        }
        let rep = self
            .session_by_id(sid)
            .and_then(|s| s.research.as_ref())
            .filter(|r| r.phase == ResearchPhase::Done)
            .and_then(|r| r.report.as_ref())
            .ok_or("There is no finished report to save")?;
        let file = rep.path.as_ref().ok_or("The report has no saved file to put a PDF next to")?;
        let to = PathBuf::from(file).with_extension("pdf");
        let md = match &rep.check {
            Some(c) => research::with_check(&rep.markdown, c),
            None => rep.markdown.clone(),
        };
        let page = crate::report_pdf::page(&research::report_sections(&md).0, &md);
        let shown = to.display().to_string();
        self.research_view.saving_pdf = Some(sid.to_string());
        let job = self.runtime.spawn(crate::report_pdf::save(page, to.clone()));
        cx.spawn(async move |weak, cx| {
            let done = job.await.unwrap_or_else(|e| Err(format!("The PDF could not be made: {e}")));
            let _ = weak.update(cx, |this, cx| {
                this.research_view.saving_pdf = None;
                this.status_notice = Some(match done {
                    Ok(()) => {
                        first_run::open_path_in_explorer(&to);
                        format!("Saved {}", to.display())
                    }
                    Err(e) => e,
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(shown)
    }

    fn open_report_file(&mut self, cx: &mut Context<Self>) {
        let path = self
            .active_session()
            .research
            .as_ref()
            .and_then(|r| r.report.as_ref()?.path.clone());
        if let Some(path) = path {
            let p = PathBuf::from(&path);
            if !p.is_file() || !first_run::open_path_in_explorer(&p) {
                self.status_notice = Some(format!("Couldn't open {path}"));
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        let mut s = Session::new_blank(String::new(), String::new(), Vec::new(), 1);
        s.set_mode(SessionMode::Research);
        s
    }

    fn ask(s: &mut Session, text: &str) -> (ResearchStep, bool, String) {
        s.entries.push(FlightEntry::Prompt {
            id: text.into(),
            text: text.into(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: None,
        });
        let mut prompt = text.to_string();
        let (step, open) = next_step(s, &mut prompt);
        (step, open, prompt)
    }

    #[test]
    fn a_question_plans_first_and_start_sends_the_edited_plan() {
        let mut s = session();
        assert_eq!(ask(&mut s, "Which db?"), (ResearchStep::Plan(vec![]), true, "Which db?".into()));
        let code = r#"{"angles":[{"title":"A","task":"ta"},{"title":"B","task":"tb"}]}"#;
        assert_eq!(plan_preview(code).1, "Research plan · 2 angles");
        assert_eq!(plan_preview("{\"ang").1, "Writing the research plan…");
        let r = s.research.as_mut().unwrap();
        r.take_plan(research::parse_plan(&format!("```mu_research_plan\n{code}\n```")).unwrap());
        assert_eq!(phase_badge(r, false).0, "Plan ready");
        let angles = r.plan.angles.clone();
        // Any other message changes the plan and does not steal the screen.
        assert_eq!(ask(&mut s, "drop B"), (ResearchStep::Plan(angles.clone()), false, "drop B".into()));
        let r = s.research.as_mut().unwrap();
        r.run_ended(true, false);
        r.plan.angles.pop();
        assert_eq!(
            ask(&mut s, "Start"),
            (ResearchStep::Run(vec![angles[0].clone()]), true, "Which db?".into())
        );
        let r = s.research.as_ref().unwrap();
        assert_eq!(question_text(&s, r), "Which db?");
        assert_eq!(phase_badge(r, true).0, "Researching");
    }

    #[test]
    fn a_follow_up_tells_the_lead_what_the_check_found_and_a_check_does_not_reach_it() {
        let mut s = session();
        s.research = Some(unattended("Which db?"));
        assert!(!runs_unattended(&s));
        s.automation_job_id = Some("j".into());
        let prompt = |badge: &str| FlightEntry::Prompt {
            id: String::new(),
            text: "Which db?".into(),
            timestamp: chrono::Local::now(),
            checkpoint: None,
            badge: Some(badge.into()),
        };
        s.entries.push(prompt("Auto"));
        assert!(runs_unattended(&s));
        // Once a person writes in that session, they decide again.
        s.entries.push(prompt("Research"));
        assert!(!runs_unattended(&s));
        assert_eq!(ask(&mut s, "Which db?"), (ResearchStep::Free, true, "Which db?".into()));
        let r = s.research.as_mut().unwrap();
        let claim = crate::model::ClaimCheck {
            claim: "sled is 1.0".into(),
            source: String::new(),
            verdict: ClaimVerdict::Unsupported,
            note: "Still beta".into(),
        };
        let check = SourceCheck { claims: vec![claim], ..Default::default() };
        r.report =
            Some(crate::model::ResearchReport { markdown: "# R".into(), path: None, entries_len: 1, check: Some(check), checking: None });
        r.phase = ResearchPhase::Checking;
        assert!(matches!(ask(&mut s, "").0, ResearchStep::Check { .. }));
        let (step, _, prompt) = ask(&mut s, "Why sled?");
        assert_eq!(step, ResearchStep::Answer);
        assert!(prompt.contains("Still beta") && prompt.ends_with("Why sled?"));
    }

    #[test]
    fn control_options_are_checked() {
        let o = control_options(&json!({"depth": "deep", "sites": ["https://docs.rs/x"]})).unwrap();
        assert_eq!((o.depth, o.sites), (ResearchDepth::Deep, vec!["docs.rs".to_string()]));
        assert_eq!(control_options(&json!({})).unwrap(), ResearchOptions::default());
        assert!(control_options(&json!({"depth": "huge"})).is_err());
        assert!(control_options(&json!({"sites": ["docs"]})).is_err() && control_options(&json!({"sites": 3})).is_err());
    }
}
