//! Side tasks: an agent hands Mu a separate job (`suggest_task`), the user presses Start on the
//! card, and the job runs in its own session, listed under the one it came from.

use std::time::Instant;

use chrono::Local;
use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Transformation, component::StyledExt as _, div,
    prelude::FluentBuilder as _, px, radians, svg,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::MuApp;
use crate::model::{FlightEntry, Session, SessionMode, SessionStatus, SideTask};
use crate::ui::primitives::{ButtonVariant, action_button};

/// Cards a session may have waiting; more would push the conversation off the screen.
const MAX_WAITING: usize = 3;
const MAX_PROMPT_CHARS: usize = 20_000;

/// Keys in `MuApp::folds`: a session's whole card, and one task's row in it.
fn card_fold(session_id: &str) -> String {
    format!("tasks-{session_id}")
}

fn row_fold(task_id: &str) -> String {
    format!("task-{task_id}")
}

/// Reads an agent's suggestion; the error text goes back to the agent.
fn parse_task(params: &Value, waiting: &[SideTask]) -> Result<SideTask, String> {
    let line = |k: &str, max: usize| -> String {
        let raw = params.get(k).and_then(Value::as_str).unwrap_or_default();
        raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
    };
    let (title, why) = (line("title", 80), line("why", 240));
    let prompt = params.get("prompt").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    if title.is_empty() || prompt.is_empty() {
        return Err("Needs `title` and `prompt`".into());
    }
    // Never cut: the user would start something other than what the agent wrote.
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(format!("`prompt` is over {MAX_PROMPT_CHARS} characters"));
    }
    if waiting.iter().any(|t| t.title.eq_ignore_ascii_case(&title)) {
        return Err("A task with this title is already waiting for the user".into());
    }
    if waiting.len() >= MAX_WAITING {
        return Err(format!("{MAX_WAITING} tasks are already waiting for the user; don't suggest more now"));
    }
    Ok(SideTask { id: Uuid::new_v4().to_string(), title, why, prompt })
}

/// The session a task started from `s` is listed under. One level only: a child's tasks become its siblings.
fn family_root(s: &Session) -> String {
    s.parent_id.clone().unwrap_or_else(|| s.id.clone())
}

impl MuApp {
    pub(super) fn suggest_task_control(&mut self, session_id: &str, params: &Value, cx: &mut Context<Self>) -> Value {
        let Some(sess) = self.session_by_id_mut(session_id) else {
            return json!({"ok": false, "error": "Unknown session"});
        };
        match parse_task(params, &sess.side_tasks) {
            Ok(task) => {
                let id = task.id.clone();
                let first = sess.side_tasks.is_empty();
                sess.side_tasks.push(task);
                let (now, motion) = (Instant::now(), self.motion());
                self.leaving_side_tasks.retain(|(sid, ..)| sid != session_id);
                self.folds.borrow_mut().enter(&if first { card_fold(session_id) } else { row_fold(&id) }, now, motion);
                self.persist_session(session_id, cx);
                cx.notify();
                json!({"ok": true, "task_id": id, "note": "The user sees a card and decides. Nothing has started; don't do this job here."})
            }
            Err(error) => json!({"ok": false, "error": error}),
        }
    }

    pub(super) fn dismiss_side_task(&mut self, task_id: &str, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        self.remove_side_task(&sid, task_id);
        self.persist_session(&sid, cx);
        cx.notify();
    }

    /// Takes a task off its session; its row stays drawn until it has closed.
    fn remove_side_task(&mut self, sid: &str, task_id: &str) {
        let Some(sess) = self.session_by_id_mut(sid) else { return };
        let Some(at) = sess.side_tasks.iter().position(|t| t.id == task_id) else { return };
        let task = sess.side_tasks.remove(at);
        let (now, motion) = (Instant::now(), self.motion());
        let folds = self.folds.get_mut();
        self.leaving_side_tasks.retain(|(s, _, t)| s == sid && folds.sample(&row_fold(&t.id), false, now, motion) > 0.);
        self.leaving_side_tasks.push((sid.to_string(), at, task));
    }

    /// Runs a suggested task in a new background session under the active one and returns that
    /// session's id.
    pub(super) fn start_side_task(&mut self, task_id: &str, cx: &mut Context<Self>) -> Result<String, &'static str> {
        let from = self.active_session();
        let Some(task) = from.side_tasks.iter().find(|t| t.id == task_id).cloned() else { return Err("task_not_found") };
        let (from_id, root, dir, nodes) = (from.id.clone(), family_root(from), from.working_dir.clone(), from.nodes.clone());
        if self.closing.is_some() || self.dir_has_fs_op(&dir) {
            self.status_notice = Some("Can't start it right now. Try again in a moment.".into());
            cx.notify();
            return Err("busy");
        }
        let sid = self.new_background_session(dir.clone(), cx);
        let prompt_id = Uuid::new_v4().to_string();
        let mut build = false;
        if let Some(s) = self.session_by_id_mut(&sid) {
            s.nodes = nodes;
            s.title = task.title.clone();
            s.title_locked = true;
            s.parent_id = Some(root.clone());
            s.status = SessionStatus::Running;
            s.entries.push(FlightEntry::Prompt {
                id: prompt_id.clone(),
                text: task.prompt.clone(),
                timestamp: Local::now(),
                checkpoint: None,
                badge: Some("Task".into()),
            });
            build = s.mode() == SessionMode::Build && s.has_folder();
        }
        self.remove_side_task(&from_id, &task.id);
        let motion = self.motion();
        self.folds.get_mut().enter(&super::session_rail::row_fold(&sid), Instant::now(), motion);
        if let Some(s) = self.session_by_id_mut(&root) {
            s.children_folded = false;
        }
        self.persist_sessions(cx);
        self.launch_run_for_session(sid.clone(), task.prompt, Vec::new(), build.then_some(prompt_id), cx);
        self.status_notice = Some(format!("Started “{}” in its own session", task.title));
        cx.notify();
        Ok(sid)
    }

    pub(super) fn toggle_children(&mut self, sid: &str, cx: &mut Context<Self>) {
        if let Some(s) = self.session_by_id_mut(sid) {
            s.children_folded = !s.children_folded;
            self.persist_session(sid, cx);
            cx.notify();
        }
    }

    /// The active session's suggested tasks, above the composer. Out of the way while the agent
    /// waits for an answer or an approval.
    pub(super) fn render_side_tasks(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Workers);
        let sess = self.active_session();
        let mut tasks: Vec<(&SideTask, bool)> = sess.side_tasks.iter().map(|t| (t, false)).collect();
        for (_, at, t) in self.leaving_side_tasks.iter().filter(|(sid, ..)| *sid == sess.id) {
            tasks.insert((*at).min(tasks.len()), (t, true));
        }
        if tasks.is_empty() {
            return None;
        }
        let open = !sess.side_tasks.is_empty() && sess.pending_approval.is_none() && !self.pending_questions.contains_key(&sess.id);
        let (now, motion) = (Instant::now(), self.motion());
        let card_key = card_fold(&sess.id);
        let card_t = self.folds.borrow_mut().sample(&card_key, open, now, motion);
        if card_t <= 0. {
            return None;
        }
        let p = self.palette();
        let corner = crate::ui::palette::corner;
        let interactive = !self.has_modal_overlay_open();
        let many = sess.side_tasks.len() > 1;
        // The last row leaves with the whole card, not on its own.
        let last = sess.side_tasks.is_empty();
        // The line between two rows goes with the rows above it.
        let mut above = 0f32;
        let rows: Vec<AnyElement> = tasks
            .into_iter()
            .filter_map(|(t, leaving)| {
                let open = self.open_side_task.as_deref() == Some(t.id.as_str());
                let (row_key, text_key) = (row_fold(&t.id), format!("task-text-{}", t.id));
                let (row_t, text_t) = {
                    let mut folds = self.folds.borrow_mut();
                    (folds.sample(&row_key, !leaving || last, now, motion), folds.sample(&text_key, open, now, motion))
                };
                if row_t <= 0. {
                    return None;
                }
                let interactive = interactive && !leaving;
                let line_t = above;
                above = above.max(row_t);
                let button = |id: String, variant, label: &'static str, name: String| {
                    crate::ui::a11y::a11y_button(
                        action_button(ElementId::Name(SharedString::from(id)), &p, variant, label, self.fs(12.), corner(6.)),
                        p.signal,
                        name,
                        interactive,
                    )
                };
                let (show, start, dismiss) = (t.id.clone(), t.id.clone(), t.id.clone());
                let row = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .when(line_t > 0., |d| {
                        let gap = px(10. * line_t);
                        d.mt(gap).pt(gap).border_t_1().border_color(gpui_kit::Rgba { a: p.line.a * line_t, ..p.line })
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                crate::ui::a11y::a11y_button(
                                    div().id(ElementId::Name(SharedString::from(format!("task-show-{}", t.id)))),
                                    p.signal,
                                    format!("{} instructions for {}", if open { "Hide" } else { "Show" }, t.title),
                                    interactive,
                                )
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let same = this.open_side_task.as_deref() == Some(show.as_str());
                                    this.open_side_task = (!same).then(|| show.clone());
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div().min_w_0().line_clamp(2).text_size(self.fs(13.)).font_medium().text_color(p.ink_1).child(t.title.clone()),
                                        )
                                        .child(
                                            svg()
                                                .path("icons/chevron-down.svg")
                                                .with_transformation(Transformation::rotate(radians((text_t - 1.) * std::f32::consts::FRAC_PI_2)))
                                                .size(px(11.))
                                                .flex_shrink_0()
                                                .text_color(p.ink_3),
                                        ),
                                )
                                .when(!t.why.is_empty(), |d| {
                                    d.child(div().text_size(self.fs(12.)).text_color(p.ink_2).child(t.why.clone()))
                                }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .gap_1p5()
                                    .child(
                                        button(format!("task-dismiss-{}", t.id), ButtonVariant::Ghost, "Dismiss", format!("Dismiss {}", t.title))
                                            .bg(p.bg_1)
                                            .on_click(cx.listener(move |this, _, _, cx| this.dismiss_side_task(&dismiss, cx))),
                                    )
                                    .child(
                                        button(format!("task-start-{}", t.id), ButtonVariant::Secondary, "Start", format!("Start {}", t.title))
                                            .on_click(cx.listener(move |this, _, _, cx| { let _ = this.start_side_task(&start, cx); })),
                                    ),
                            ),
                    )
                    .when(text_t > 0., |d| {
                        let text = div().pt_2().child(
                            div()
                                .id(ElementId::Name(SharedString::from(format!("task-prompt-{}", t.id))))
                                .w_full()
                                .max_h(px(180.))
                                .overflow_y_scroll()
                                .p_2p5()
                                .rounded(corner(7.))
                                .bg(p.bg_2)
                                .text_size(self.fs(12.))
                                .text_color(p.ink_2)
                                .child(t.prompt.clone()),
                        );
                        d.child(self.folds.borrow().wrap(&text_key, text_t, text))
                    });
                Some(self.folds.borrow().wrap(&row_key, row_t, row).into_any_element())
            })
            .collect();
        let card = div().pb_2().child(
            div()
                .id("side-tasks")
                .w_full()
                .p_3()
                .rounded(corner(10.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .pb_2()
                        .text_size(self.fs(11.5))
                        .text_color(p.ink_3)
                        .child(if many { "Suggested tasks. Each one starts in its own session, in this folder." } else { "Suggested task. It starts in its own session, in this folder." }),
                )
                .children(rows),
        );
        Some(self.folds.borrow().wrap(&card_key, card_t, card).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_needs_a_title_and_instructions_and_only_three_wait() {
        let ok = |t: &str| json!({"title": t, "why": " It\n is slow ", "prompt": " Do it.\nThen test. "});
        let one = parse_task(&ok("Speed  up\nsearch"), &[]).unwrap();
        assert_eq!((one.title.as_str(), one.why.as_str(), one.prompt.as_str()), ("Speed up search", "It is slow", "Do it.\nThen test."));
        assert!(parse_task(&json!({"title": "x"}), &[]).is_err());
        assert!(parse_task(&json!({"title": " ", "prompt": "x"}), &[]).is_err());
        assert!(parse_task(&json!({"title": "x", "prompt": "y".repeat(MAX_PROMPT_CHARS + 1)}), &[]).is_err());
        let mut waiting = vec![one];
        assert!(parse_task(&ok("speed up SEARCH"), &waiting).is_err(), "the same task twice");
        for t in ["b", "c"] {
            waiting.push(parse_task(&ok(t), &waiting).unwrap());
        }
        assert!(parse_task(&ok("d"), &waiting).is_err());
    }

    #[test]
    fn a_childs_tasks_join_the_same_family() {
        let mut s = Session::new_blank(String::new(), String::new(), Vec::new(), 1);
        assert_eq!(family_root(&s), s.id);
        s.parent_id = Some("root".into());
        assert_eq!(family_root(&s), "root");
    }
}
