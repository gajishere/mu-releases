//! The hidden box for a key or password: opened by the user (`/secret STRIPE_KEY`) or by an agent
//! that needs one (`ask_secret`). It sits where a question card does, and the phone can answer it.

use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{MuApp, PendingQuestion, QuestionPromptItem};
use crate::model::FlightEntry;
use crate::secrets;

type Reply = tokio::sync::oneshot::Sender<Value>;

fn send(reply: Option<Reply>, answer: Value) {
    if let Some(tx) = reply {
        let _ = tx.send(answer);
    }
}

fn saved_answer(sid: &str, name: &str) -> Value {
    json!({"ok": true, "saved": name, "how_to_use": secrets::usage(sid)})
}

impl MuApp {
    fn show_secret_card(&mut self, sid: &str, name: &str, question: String, reply: Option<Reply>) {
        self.cancel_pending_question_for(sid);
        self.pending_questions.insert(
            sid.to_string(),
            PendingQuestion {
                id: Uuid::new_v4().to_string(),
                asked_at: std::time::Instant::now(),
                items: vec![QuestionPromptItem {
                    question,
                    header: "Secret".into(),
                    options: Vec::new(),
                    descriptions: Vec::new(),
                    pictures: Vec::new(),
                    recommended: None,
                    multi_select: false,
                    selected: Vec::new(),
                    custom_answer: String::new(),
                }],
                active_idx: 0,
                reply,
                secret: Some(name.to_string()),
            },
        );
        self.remote_tracker.mark_dirty();
    }

    /// Why this session has no use for a secret, if it has none.
    fn no_secrets_here(&self, sid: &str) -> Option<&'static str> {
        match self.session_by_id(sid) {
            None => Some("Unknown session"),
            Some(s) if s.chat => Some("A chat can't run commands, so it can't use a secret. Use a Code session"),
            Some(_) => None,
        }
    }

    /// `/secret [NAME [value]]` typed on this PC. A value typed along goes into the box, never into the chat.
    pub(super) fn open_secret_box(&mut self, name: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        if let Some(why) = self.no_secrets_here(&sid) {
            self.status_notice = Some(why.into());
            cx.notify();
            return;
        }
        let asked = self.pending_questions.get(&sid).map(|q| q.secret.clone());
        // A value for another name must not be saved as the one an agent is waiting for.
        let other = asked.iter().flatten().any(|a| !a.is_empty() && !name.is_empty() && secrets::clean_name(name).as_ref() != Ok(a));
        if matches!(asked, Some(None)) || other {
            self.status_notice = Some("Answer the question above first".into());
            cx.notify();
            return;
        }
        let asked = asked.flatten().filter(|n| !n.is_empty());
        if asked.is_none() {
            secrets::bind(&sid, &self.active_session().working_dir.clone());
            self.show_secret_card(&sid, "", "Save a key or password for agents to use by name.".into(), None);
            // What was cancelled above has nothing left to clear; the box is filled right here.
            self.question_other_dirty = false;
            self.secret_keep = false;
        }
        let (name, value) = (name.to_string(), value.to_string());
        let on_value = asked.is_some() || !name.is_empty();
        self.secret_name_input.update(cx, |s, cx| {
            s.set_value(name, window, cx);
            if !on_value {
                s.focus(window, cx);
            }
        });
        self.secret_value_input.update(cx, |s, cx| {
            s.set_value(value, window, cx);
            s.set_masked(true, window, cx);
            if on_value {
                s.focus(window, cx);
            }
        });
        cx.notify();
    }

    /// `/secret` sent from the phone.
    pub(super) fn secret_from_phone(&mut self, name: &str, value: &str, cx: &mut Context<Self>) -> Value {
        let sid = self.active_session().id.clone();
        if let Some(why) = self.no_secrets_here(&sid) {
            return json!({"ok": false, "error": why});
        }
        let name = match secrets::clean_name(name) {
            Ok(name) => name,
            Err(e) => return json!({"ok": false, "error": e}),
        };
        if value.is_empty() {
            if self.pending_questions.contains_key(&sid) {
                return json!({"ok": false, "error": "Answer the question first"});
            }
            self.show_secret_card(&sid, &name, format!("Type the value of {name}. Agents can use it by name and never see it."), None);
            cx.notify();
            return json!({"ok": true});
        }
        match self.save_secret(&sid, &name, value, false, cx) {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"ok": false, "error": e}),
        }
    }

    /// `ask_secret`: an agent needs a key it doesn't have. It hears that the key was saved, never what it is.
    pub(super) fn ask_secret_control(&mut self, sid: String, params: &Value, reply: Option<Reply>, cx: &mut Context<Self>) {
        if let Some(why) = self.no_secrets_here(&sid) {
            return send(reply, json!({"ok": false, "error": why}));
        }
        let name = match secrets::clean_name(params.get("name").and_then(Value::as_str).unwrap_or("")) {
            Ok(name) => name,
            Err(e) => return send(reply, json!({"ok": false, "error": e})),
        };
        if let Some(s) = self.session_by_id(&sid) {
            secrets::bind(&sid, &s.working_dir.clone());
        }
        let again = params.get("replace").and_then(Value::as_bool).unwrap_or(false);
        if !again && secrets::names(&sid).iter().any(|(n, _)| *n == name) {
            return send(reply, saved_answer(&sid, &name));
        }
        let why = params.get("why").and_then(Value::as_str).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        let why: String = why.chars().take(240).collect();
        let question = if why.is_empty() { format!("The agent needs {name}.") } else { format!("The agent needs {name}: {why}") };
        self.show_secret_card(&sid, &name, question.clone(), reply);
        if self.config.safety.desktop_notifications {
            crate::notify::send_desktop_notification("An agent needs a key", &question, &sid);
        }
        cx.notify();
    }

    fn save_secret(&mut self, sid: &str, name: &str, value: &str, keep: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let name = secrets::clean_name(name)?;
        let dir = self.session_by_id(sid).ok_or("Unknown session")?.working_dir.clone();
        secrets::save(sid, &dir, &name, value, keep)?;
        if let Some(sess) = self.session_by_id_mut(sid) {
            // It may already stand in the conversation, pasted before there was a box for it.
            if let Some(clean) = secrets::redact_entries(&sess.entries) {
                sess.entries = clean.into();
            }
            let how_long = if keep { "for this project, encrypted on this PC" } else { "until mu closes" };
            sess.entries.push(FlightEntry::SystemNote {
                text: format!("Secret {name} saved {how_long}. Agents can use it by name without seeing it."),
                is_error: false,
            });
        }
        self.persist_sessions(cx);
        cx.notify();
        Ok(())
    }

    /// Answers the card with a value typed on this PC or on the phone.
    pub(super) fn answer_secret(&mut self, sid: &str, typed_name: &str, value: &str, keep: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let asked = self.pending_questions.get(sid).and_then(|q| q.secret.clone()).ok_or("No pending question")?;
        let name = secrets::clean_name(if asked.is_empty() { typed_name } else { &asked })?;
        self.save_secret(sid, &name, value, keep, cx)?;
        let reply = self.pending_questions.remove(sid).and_then(|mut q| q.reply.take());
        self.question_other_dirty = true;
        self.remote_tracker.mark_dirty();
        send(reply, saved_answer(sid, &name));
        Ok(())
    }

    pub(super) fn submit_secret_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        let name = self.secret_name_input.read(cx).value().to_string();
        let value = self.secret_value_input.read(cx).value().to_string();
        match self.answer_secret(&sid, &name, &value, self.secret_keep, cx) {
            Ok(()) => self.composer_input.update(cx, |s, cx| s.focus(window, cx)),
            Err(e) => self.status_notice = Some(e),
        }
        cx.notify();
    }

    fn forget_secret(&mut self, name: &str, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        self.status_notice = Some(match secrets::forget(&sid, name) {
            Ok(()) => format!("{name} forgotten"),
            Err(e) => e,
        });
        cx.notify();
    }

    pub(super) fn render_secret_card(&self, name: &str, question: &str, cx: &mut Context<Self>) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Questions);
        let p = self.palette();
        let own = name.is_empty();
        let keep = self.secret_keep;
        let ready = !self.secret_value_input.read(cx).value().trim().is_empty() && (!own || !self.secret_name_input.read(cx).value().trim().is_empty());
        let saved = if own { secrets::names(&self.active_session().id) } else { Vec::new() };
        let small = |text: &'static str| div().text_size(self.fs(11.5)).text_color(p.ink_3).child(text);
        div()
            .id("secret-card")
            .w_full()
            .mb_2()
            .p_3p5()
            .rounded(crate::ui::palette::corner(10.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.signal)
            .relative()
            .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Questions))
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().w(px(7.)).h(px(7.)).rounded_full().bg(p.signal))
                            .child(div().text_size(crate::ui::theme::ts(10.5)).font_medium().text_color(p.signal_soft_fg).child("SECRET"))
                            .when(!own, |d| {
                                d.child(div().px(px(6.)).py(px(1.)).rounded(crate::ui::palette::corner(4.)).bg(p.bg_2).text_size(crate::ui::theme::ts(10.5)).font_medium().text_color(p.ink_2).child(name.to_string()))
                            }),
                    )
                    .child(self.rail_chip("secret-cancel".into(), "Cancel", cx, |this, window, cx| {
                        this.cancel_active_question(window, cx);
                        this.composer_input.update(cx, |s, cx| s.focus(window, cx));
                    })),
            )
            .child(div().text_size(self.fs(13.5)).font_medium().text_color(p.ink_1).child(question.to_string()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(own, |d| d.child(div().w(px(190.)).flex_shrink_0().child(Input::new(&self.secret_name_input))))
                    .child(div().flex_1().min_w_0().child(Input::new(&self.secret_value_input).mask_toggle()))
                    .child(
                        div()
                            .id("secret-save")
                            .px(px(12.))
                            .py(px(5.5))
                            .rounded(crate::ui::palette::corner(6.))
                            .bg(if ready { p.ui.accent } else { p.ui.disabled.unwrap_or(p.bg_3).into() })
                    .map(crate::ui::theme::button)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.submit_secret_box(window, cx)))
                            .child(div().text_size(crate::ui::theme::ts(11.5)).font_medium().text_color(if ready { p.ui.accent_fg } else { p.ink_2 }).child("Save")),
                    ),
            )
            .when(secrets::CAN_KEEP, |d| {
                d.child(
                    div()
                        .id("secret-keep")
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.secret_keep = !this.secret_keep;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .size(px(14.))
                                .flex_shrink_0()
                                .rounded(px(3.5))
                                .border_1()
                                .border_color(if keep { p.signal } else { p.ink_3 })
                                .bg(if keep { p.signal } else { p.bg_0 })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(keep, |d| d.child(svg().path("icons/check.svg").size(px(9.)).text_color(p.signal_fg))),
                        )
                        .child(div().text_size(self.fs(12.)).text_color(p.ink_2).child("Keep for this project"))
                        .child(small(if keep { "Encrypted on this PC" } else { "Otherwise forgotten when mu closes" })),
                )
            })
            .when(!saved.is_empty(), |d| {
                d.child(
                    div().flex().flex_wrap().items_center().gap_1p5().child(small("Saved")).children(saved.into_iter().map(|(n, kept)| {
                        let gone = n.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl(px(7.))
                            .pr(px(3.))
                            .py(px(2.))
                            .rounded(crate::ui::palette::corner(5.))
                            .bg(p.bg_2)
                            .text_size(self.fs(11.))
                            .text_color(p.ink_2)
                            .child(if kept { format!("{n} · kept") } else { n.clone() })
                            .child(self.rail_chip(format!("secret-forget-{n}"), "Forget", cx, move |this, _, cx| this.forget_secret(&gone, cx)))
                    })),
                )
            })
            .into_any_element()
    }
}
