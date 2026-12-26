//! The "Mu Design" add-on on screen: its switch and taste file in Settings, the card that offers to
//! add workers, and pictures inside a question card.

use super::*;
use crate::mu_design;

/// Marks the card that offers to add workers. A new message answers it.
const WORKERS_HEADER: &str = "Workers";
const ALONE: &str = "Go on without";
const ALONE_NOTE: &str = "The user was asked about workers for this and wants none: do every step yourself, one after the other.";

/// A message on its way to the lead, as `launch_run_for_session` takes it.
struct Held {
    prompt: String,
    images: Vec<ImageAttachment>,
    prompt_id: Option<String>,
}

#[derive(Default)]
pub(super) struct MuDesign {
    /// What the scripts need and this PC lacks; `None` until it was looked at.
    missing: Option<Vec<String>>,
    /// "Clear" was pressed once.
    sure: bool,
    /// Messages waiting for the answer about workers, by session.
    held: HashMap<String, Held>,
    /// Sessions that were asked already.
    asked: HashSet<String>,
    /// Sessions whose agent wants the card once its turn ends.
    wanted: HashSet<String>,
}

fn uses_skill(prompt: &str) -> bool {
    prompt.contains(&format!("{}\"{}\"", crate::model::SKILL_MARK, mu_design::NAME))
}

/// The choices, with how many workers each adds. More than can run at once is not offered.
fn worker_choices(global_max: u8) -> Vec<(String, u8, &'static str)> {
    let many = global_max.min(3);
    let mut out = Vec::new();
    if many > 1 {
        out.push((format!("Add {many} workers"), many, "Fastest: several steps run at once. Uses more of your plan"));
    }
    out.push(("Add 1 worker".into(), 1, "A fresh agent for each step, one after the other"));
    out.push((ALONE.into(), 0, "The lead does every step itself"));
    out
}

fn visual_worker(lead: &AgentNode, n: u8) -> AgentNode {
    let mut node = AgentNode::new_subagent();
    node.role = "Visual Worker".into();
    node.brief = "visual worker: designs, builds and checks pages and screens".into();
    // The lead's own model surely runs on this PC.
    node.model = lead.model.clone();
    node.effort = lead.effort;
    node.max_workers = n;
    node
}

impl MuApp {
    // -----------------------------------------------------------------------
    // The switch
    // -----------------------------------------------------------------------

    /// At startup: refreshes the add-on's files after an update.
    pub(super) fn start_mu_design(&mut self, cx: &mut Context<Self>) {
        if self.config.addons.mu_design {
            if let Err(e) = mu_design::set_on(true) {
                self.status_notice = Some(format!("Mu Design could not write its files: {e}"));
            }
            self.look_for_requirements(cx);
        }
    }

    fn switch_mu_design(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Err(e) = mu_design::set_on(on) {
            self.status_notice = Some(format!("Mu Design could not write its files: {e}"));
            cx.notify();
            return;
        }
        self.config.addons.mu_design = on;
        let _ = self.save_config();
        // Agents started from now on know the browser; one at work is left alone.
        let _guard = self.runtime.enter();
        for s in self.sessions.iter().filter(|s| !self.active_runs.contains_key(&s.id)) {
            self.backend_pool.evict_session(&s.id);
        }
        drop(_guard);
        // Gone from the list at once; the scan brings back what the user's folders hold.
        self.discovered_skills.retain(|s| s.source != "mu");
        self.skills_cache_dirty = true;
        self.slash_catalog_dirty = true;
        self.discovered_skills_dir = None;
        self.ensure_workspace_files_indexed(cx);
        self.mu_design.missing = None;
        self.mu_design.sure = false;
        if on {
            self.look_for_requirements(cx);
        }
        self.remote_tracker.mark_dirty();
        cx.notify();
    }

    fn look_for_requirements(&mut self, cx: &mut Context<Self>) {
        let look = self.runtime.spawn_blocking(mu_design::missing);
        cx.spawn(async move |weak, cx| {
            let Ok(missing) = look.await else { return };
            let _ = weak.update(cx, |this, cx| {
                this.mu_design.missing = Some(missing);
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_taste(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.mu_design.sure, true) {
            cx.notify();
            return;
        }
        self.mu_design.sure = false;
        self.status_notice = Some(match std::fs::write(mu_design::taste_file(), "") {
            Ok(()) => "Your taste file is empty again".into(),
            Err(e) => format!("Could not clear the taste file: {e}"),
        });
        cx.notify();
    }

    pub(super) fn render_mu_design_row(&self, sr: &SettingRow, divider: bool, cx: &mut Context<Self>) -> AnyElement {
        use crate::ui::primitives::ButtonVariant::{Danger, Secondary};
        let p = self.palette();
        let on = self.config.addons.mu_design;
        let interactive = crate::ui::a11y::settings_controls_interactive(self.settings_open);
        let button = |id: &'static str, variant, label: &'static str, say: &'static str| {
            crate::ui::a11y::a11y_button(
                crate::ui::primitives::action_button(id, &p, variant, label, px(12.), crate::ui::palette::corner(6.)),
                p.signal,
                say,
                interactive,
            )
        };
        let line = |text: String, color| div().text_size(crate::ui::theme::ts(12.)).text_color(color).child(text);
        let own = self.discovered_skills.iter().chain(&self.skills).any(|s| s.source != "mu" && s.name.eq_ignore_ascii_case(mu_design::NAME));
        let state: Vec<AnyElement> = match &self.mu_design.missing {
            None => vec![line("Looking for Node and a browser\u{2026}".into(), p.ink_3).into_any_element()],
            Some(m) if !m.is_empty() => m.iter().map(|t| line(t.clone(), p.warn_fg).into_any_element()).collect(),
            Some(_) if own => vec![line("Your own mu-design skill is used instead of the one that comes with mu.".into(), p.ink_2).into_any_element()],
            Some(_) => vec![line("Ready. Ask for a page, or type /mu-design.".into(), p.ink_2).into_any_element()],
        };
        let sure = self.mu_design.sure;
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .when(divider, |d| d.pb_3().border_b_1())
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().text_size(crate::ui::theme::ts(13.)).font_medium().text_color(p.ink_1).child(sr.title_el(&p)))
                            .child(div().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_3).child(sr.desc_el(&p)))
                            .children(sr.hint_el(&p)),
                    )
                    .child(self.render_toggle_switch(
                        "mu-design-switch",
                        "Mu Design",
                        on,
                        cx.listener(move |this, _, _, cx| this.switch_mu_design(!on, cx)),
                    )),
            )
            .when(on, |d| {
                d.children(state).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div().flex_1().min_w_0().child(if sure {
                                line("Delete everything it noted about your taste? This can't be undone.".into(), p.ink_2)
                            } else {
                                line("Your taste: what you said about earlier pages. It stays on this PC.".into(), p.ink_3)
                            }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .gap_2()
                                .child(if sure {
                                    button("taste-keep", Secondary, "Keep", "Keep the taste file").on_click(cx.listener(|this, _, _, cx| {
                                        this.mu_design.sure = false;
                                        cx.notify();
                                    }))
                                } else {
                                    button("taste-open", Secondary, "Open", "Open the taste file")
                                        .on_click(cx.listener(|_, _, _, cx| cx.open_with_system(&mu_design::taste_file())))
                                })
                                .child(
                                    button("taste-clear", if sure { Danger } else { Secondary }, "Clear", "Clear the taste file")
                                        .on_click(cx.listener(|this, _, _, cx| this.clear_taste(cx))),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // A setup without workers
    // -----------------------------------------------------------------------

    fn has_no_workers(&self, sid: &str) -> bool {
        self.session_by_id(sid).is_some_and(|s| s.mode() == SessionMode::Build && !s.nodes.iter().skip(1).any(|n| n.is_delegatable()))
    }

    /// `/mu-design` in a setup without workers waits for the user's answer to a card. True when the
    /// message is held; it goes out with the answer, or together with the user's next message.
    pub(super) fn hold_for_workers(
        &mut self,
        sid: &str,
        prompt: &mut String,
        images: &mut Vec<ImageAttachment>,
        prompt_id: &Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending_questions.get(sid).is_some_and(|q| q.items.first().is_some_and(|i| i.header == WORKERS_HEADER)) {
            self.cancel_pending_question_for(sid);
        }
        if let Some(first) = self.mu_design.held.remove(sid) {
            *prompt = format!("{}\n\n{prompt}", first.prompt);
            images.splice(0..0, first.images);
            return false;
        }
        if !mu_design::is_on() || !uses_skill(prompt) || !self.has_no_workers(sid) || !self.mu_design.asked.insert(sid.to_string()) {
            return false;
        }
        self.mu_design.held.insert(
            sid.to_string(),
            Held { prompt: std::mem::take(prompt), images: std::mem::take(images), prompt_id: prompt_id.clone() },
        );
        if let Some(s) = self.session_by_id_mut(sid) {
            s.status = SessionStatus::Idle;
        }
        self.ask_about_workers(sid, cx);
        true
    }

    /// `offer_workers`: the agent is about to use the skill and has nobody to hand work to.
    pub(super) fn offer_workers_control(&mut self, sid: &str, cx: &mut Context<Self>) -> serde_json::Value {
        if self.session_by_id(sid).is_none_or(|s| s.mode() != SessionMode::Build) {
            return json!({"ok": false, "error": "Only a Code session in Build mode can have workers"});
        }
        if !self.has_no_workers(sid) {
            return json!({"ok": true, "note": "This setup has workers already. Hand out the work."});
        }
        if !self.mu_design.asked.insert(sid.to_string()) {
            return json!({"ok": true, "note": ALONE_NOTE});
        }
        self.mu_design.wanted.insert(sid.to_string());
        if !self.active_runs.contains_key(sid) {
            self.offer_workers_if_asked(sid, cx);
        }
        json!({"ok": true, "note": "The user gets a card when your turn ends, so end it now with one line about it. You are started again with the answer."})
    }

    /// At the end of a turn: the card its agent asked for.
    pub(super) fn offer_workers_if_asked(&mut self, sid: &str, cx: &mut Context<Self>) {
        if self.mu_design.wanted.remove(sid) {
            self.ask_about_workers(sid, cx);
        }
    }

    fn ask_about_workers(&mut self, sid: &str, cx: &mut Context<Self>) {
        let choices = worker_choices(self.config.orchestration.global_max_workers);
        let options: Vec<serde_json::Value> =
            choices.iter().enumerate().map(|(i, (label, _, why))| json!({"label": label, "description": why, "recommended": i == 0})).collect();
        let rx = self.ask_from_mu(sid, json!({
            "question": "This setup has no workers. Add some for the design work?",
            "header": WORKERS_HEADER,
            "options": options,
        }));
        if self.config.safety.desktop_notifications {
            notify::send_desktop_notification("Workers for the design work?", "Mu Design is waiting for your answer.", sid);
        }
        let sid = sid.to_string();
        cx.spawn(async move |weak, cx| {
            let Ok(answer) = rx.await else { return };
            let said = answer["answers"][0]["selected"].as_array().and_then(|a| a.last()?.as_str().map(str::to_string));
            let _ = weak.update(cx, |this, cx| this.workers_answered(&sid, said, &choices, cx));
        })
        .detach();
        cx.notify();
    }

    fn workers_answered(&mut self, sid: &str, said: Option<String>, choices: &[(String, u8, &str)], cx: &mut Context<Self>) {
        let held = self.mu_design.held.remove(sid);
        // Dismissed: a message that was sent still goes out, an agent's question ends there.
        if said.is_none() && held.is_none() {
            return;
        }
        let picked = said.as_ref().and_then(|s| choices.iter().find(|(label, ..)| label == s)).map(|c| c.1);
        if let Some(n) = picked.filter(|n| *n > 0)
            && let Some(sess) = self.session_by_id_mut(sid)
            && let Some(node) = sess.nodes.first().map(|lead| visual_worker(lead, n))
        {
            sess.nodes.push(node);
        }
        let mut note = match picked {
            Some(n) if n > 0 => "The user added workers to this session's setup. Hand out the work.".to_string(),
            _ => ALONE_NOTE.to_string(),
        };
        // A phone can type an answer instead.
        if let Some(s) = said.filter(|_| picked.is_none()) {
            note.push_str(&format!(" They answered: {s}"));
        }
        match held {
            Some(h) => {
                if let Some(s) = self.session_by_id_mut(sid) {
                    s.status = SessionStatus::Running;
                }
                self.launch_run_for_session(sid.to_string(), format!("{}\n\n[{note}]", h.prompt), h.images, h.prompt_id, cx);
                self.persist_session(sid, cx);
            }
            None => self.send_for_user(sid, format!("{note} Go on with what I asked."), "Workers", cx),
        }
        self.remote_tracker.mark_dirty();
        cx.notify();
    }
}

/// Makes the pictures of a question's options full paths; the error, for the agent, names the first
/// one that can't be shown.
pub(super) fn check_question_pictures(items: &mut [QuestionPromptItem], folder: Option<&str>) -> Result<(), String> {
    for pic in items.iter_mut().flat_map(|i| &mut i.pictures).filter(|p| !p.is_empty()) {
        *pic = crate::media::checked_files(&json!({"files": [&*pic]}), folder)?.remove(0);
        if crate::media::kind_of(std::path::Path::new(pic)) != Some(crate::media::Kind::Picture) {
            return Err(format!("{pic}: `picture` must be a picture"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_offers_no_more_workers_than_can_run() {
        let n = |max| worker_choices(max).iter().map(|c| c.1).collect::<Vec<_>>();
        assert_eq!(n(4), [3, 1, 0]);
        assert_eq!(n(2), [2, 1, 0]);
        assert_eq!(n(1), [1, 0]);
    }

    #[test]
    fn an_added_worker_is_one_for_visual_work() {
        let lead = AgentNode::new_subagent();
        let node = visual_worker(&lead, 3);
        assert!(node.is_delegatable() && node.max_workers == 3);
        assert_eq!(crate::model::LeadDuties::visual_roles([&node]).len(), 1);
    }

    #[test]
    fn the_skill_is_seen_in_an_expanded_message_only() {
        let skill = crate::config::SlashSkill {
            id: "x".into(),
            name: mu_design::NAME.into(),
            description: String::new(),
            prompt: "body".into(),
            source: "mu".into(),
            skill_dir: Some("C:/cfg/mu-design".into()),
        };
        let (_, full) = MuConfig::expand_universal_skill_prompt("/mu-design a page", &[skill]).unwrap();
        assert!(uses_skill(&full));
        assert!(!uses_skill("/mu-design a page"));
    }

    #[test]
    fn a_question_keeps_only_pictures_that_exist() {
        let dir = std::env::temp_dir().join(format!("mu-ask-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::new(2, 2).save(dir.join("a.png")).unwrap();
        let ask = |pic: &str| parse_question_items(&json!({"question": "Which?", "options": [{"label": "A", "picture": pic}, "B"]}));
        let folder = dir.to_string_lossy().into_owned();
        let mut items = ask("a.png");
        check_question_pictures(&mut items, Some(&folder)).unwrap();
        assert!(std::path::Path::new(&items[0].pictures[0]).is_absolute());
        assert_eq!(items[0].pictures[1], "");
        let first = items[0].pictures[0].clone();
        let asked = PendingQuestion { id: "q".into(), asked_at: std::time::Instant::now(), items, active_idx: 0, reply: None, secret: None };
        let wire = serde_json::to_value(runtime_perf::question_wire(&asked)).unwrap();
        assert_eq!(wire["items"][0]["pictures"][0], first, "the phone gets them too");
        assert!(check_question_pictures(&mut ask("gone.png"), Some(&folder)).is_err());
        assert!(ask("")[0].pictures.is_empty(), "no pictures, no list");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
