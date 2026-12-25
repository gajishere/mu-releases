//! Closing the window hides mu and leaves it working; the tray icon, a second launch or a clicked
//! notification brings it back.

use super::*;
use crate::background::{self, Wake};

/// The answer to the last prompt, or the error that ended it.
fn last_answer(entries: &[FlightEntry]) -> serde_json::Value {
    for e in crate::model::remote_visible_entries(entries).rev() {
        match e {
            FlightEntry::AgentTurn { body, .. } if !body.trim().is_empty() => return json!({"text": body}),
            FlightEntry::SystemNote { text, is_error: true } => return json!({"failed": text}),
            FlightEntry::Prompt { .. } => break,
            _ => {}
        }
    }
    json!({"text": ""})
}

impl MuApp {
    pub fn run_in_background(
        app: &Entity<Self>,
        mut wake: tokio::sync::mpsc::UnboundedReceiver<Wake>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let weak = app.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Ok((hide, first_time)) = weak.update(cx, |this, cx| {
                let d = &mut this.config.desktop;
                let (hide, first_time) = (d.keep_running, d.keep_running && !d.background_notice_shown);
                if first_time {
                    d.background_notice_shown = true;
                    let _ = this.save_config();
                }
                if hide {
                    this.save_window_state(cx);
                }
                (hide, first_time)
            }) else {
                return true;
            };
            if hide {
                background::hide_window(window);
            }
            if first_time {
                notify::send_desktop_notification(
                    "mu is still running",
                    "Your sessions keep working. Open mu again or quit it from its icon beside the clock.",
                    "",
                );
            }
            !hide
        });

        let (weak, handle) = (app.downgrade(), window.window_handle());
        cx.spawn(async move |cx| {
            while let Some(wake) = wake.recv().await {
                match wake {
                    Wake::Show(session) => {
                        let _ = handle.update(cx, |_, window, cx| {
                            background::show_window(window);
                            window.activate_window();
                            if let Some(id) = session {
                                let _ = weak.update(cx, |this, cx| this.select_session_by_id(&id, cx));
                            }
                            window.refresh();
                        });
                    }
                    Wake::Bots(msg) => {
                        let op = msg["op"].as_str().unwrap_or_default().to_string();
                        let value = weak.update(cx, |this, cx| this.answer_bots(&op, &msg, cx)).unwrap_or(json!({}));
                        let reply = json!({"op": "reply", "id": msg["id"], "value": value});
                        // Off this thread: a stuck bots process must never freeze mu.
                        cx.background_executor().spawn(async move { crate::bots::link::tell_bots(&reply) }).await;
                        match op.as_str() {
                            "quit" => Self::close_after_step(weak.clone(), false, cx),
                            "show" => {
                                let id = msg["session"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
                                background::request_show(id);
                            }
                            _ => {}
                        }
                    }
                    Wake::Restart => Self::close_after_step(weak.clone(), true, cx),
                    Wake::Finish => Self::close_after_step(weak.clone(), false, cx),
                    Wake::Quit => {
                        let busy = weak.update(cx, |this, _| this.busy_sessions()).unwrap_or(0);
                        // Nothing is borrowed here: the question runs its own message loop.
                        if busy == 0 || background::confirm_quit(busy) {
                            let _ = cx.update(|cx| cx.quit());
                        }
                    }
                }
            }
        })
        .detach();
        let weak = app.downgrade();
        cx.spawn(async move |cx| {
            // The window comes first.
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = weak.update(cx, |this, cx| {
                this.resume_after_restart(cx);
                this.fetch_computer_driver(true, cx);
            });
        })
        .detach();
        Self::tell_bots_status(app, cx);
        let on = crate::bots::load_config().on;
        if on {
            Self::apply_bots(app.downgrade(), true, cx);
        }
    }

    /// Makes the bots process match the setting; says so when that fails.
    pub(super) fn apply_bots(weak: gpui_kit::WeakEntity<Self>, on: bool, cx: &mut App) {
        cx.spawn(async move |cx| {
            let res = cx.background_executor().spawn(async move { crate::bots::apply(on) }).await;
            if let Err(e) = res {
                let _ = weak.update(cx, |this, cx| {
                    this.status_notice = Some(format!("Bots: {e}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Lets the bots know which sessions work or need the user, whenever that changes.
    fn tell_bots_status(app: &Entity<Self>, cx: &mut App) {
        #[cfg(windows)]
        {
            use crate::bots::link;
            let weak = app.downgrade();
            cx.spawn(async move |cx| {
                let mut sent = (0isize, String::new());
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let Some(bots) = link::find(link::BOTS).map(|h| h.0 as isize) else {
                        sent.0 = 0;
                        continue;
                    };
                    let Ok(status) = weak.read_with(cx, |this, _| this.bots_status()) else { return };
                    let text = status.to_string();
                    if sent == (bots, text.clone()) {
                        continue;
                    }
                    if cx.background_executor().spawn(async move { link::tell_bots(&status) }).await {
                        sent = (bots, text);
                    }
                }
            })
            .detach();
        }
    }

    fn bots_status(&self) -> serde_json::Value {
        let sessions: Vec<_> = self
            .sessions
            .iter()
            .filter(|s| !s.archived)
            .take(60)
            .map(|s| {
                let state = if s.pending_approval.is_some() || self.pending_questions.contains_key(&s.id) {
                    "asks"
                } else if self.active_runs.contains_key(&s.id) || self.workers.has_active_waves(&s.id) || self.bg_reviews.contains_key(&s.id) {
                    "working"
                } else {
                    "idle"
                };
                json!({"id": s.id, "title": s.title, "folder": s.working_dir, "state": state})
            })
            .collect();
        json!({"op": "status", "mu": {
            "exe": std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
            "light": self.config.appearance.surface().is_light(),
            "accent": u32::from(self.palette().signal) >> 8,
            "sessions": sessions,
        }})
    }

    /// Carries out one step of a job the user approved at the bot.
    fn answer_bots(&mut self, op: &str, msg: &serde_json::Value, cx: &mut Context<Self>) -> serde_json::Value {
        let text = |k: &str| msg[k].as_str().unwrap_or_default();
        let sid = text("session");
        match op {
            "new" => {
                let dir = text("folder");
                if !dir.is_empty() && !std::path::Path::new(dir).is_dir() {
                    return json!({"error": format!("The folder {dir} doesn't exist.")});
                }
                let setup = text("setup");
                let nodes = self.templates.iter().find(|t| t.name.eq_ignore_ascii_case(setup)).map(|t| {
                    let mut orch = self.config.orchestration.clone();
                    orch.default_template_id = Some(t.id.clone());
                    crate::config::build_new_session_nodes_with_catalog(&orch, &self.templates, &self.provider_catalog.models)
                });
                if !setup.is_empty() && nodes.is_none() {
                    return json!({"error": format!("There is no setup named {setup} in mu.")});
                }
                let id = self.new_background_session(dir.to_string(), cx);
                if let Some(s) = self.session_by_id_mut(&id) {
                    if let Some(nodes) = nodes {
                        s.nodes = nodes;
                    }
                    if !text("title").is_empty() {
                        s.title = text("title").to_string();
                    }
                }
                if !text("model").is_empty() {
                    let effort = self.session_by_id(&id).and_then(|s| s.nodes.first()).map(|n| n.effort.cli_value()).unwrap_or("high");
                    let params = json!({"stage": 0, "model_id": text("model"), "effort": effort});
                    let catalog = self.provider_catalog.models.clone();
                    let done = self.session_by_id_mut(&id).map(|s| remote_cmds::apply_stage_model(s, &catalog, false, &params));
                    if done.is_none_or(|v| v["ok"] != true) {
                        return json!({"error": format!("mu doesn't know the model {}.", text("model"))});
                    }
                }
                json!({"session_id": id})
            }
            "send" => {
                let reply = self.handle_remote_command("send_prompt", &json!({"session_id": sid, "target": true, "text": text("text")}), cx);
                if let Some(s) = self.session_by_id_mut(sid) {
                    if let Some(FlightEntry::Prompt { badge, .. }) = s.entries.iter_mut().rev().find(|e| matches!(e, FlightEntry::Prompt { .. })) {
                        if badge.as_deref() == Some("Mobile") {
                            *badge = Some("Bot".into());
                        }
                    }
                }
                reply
            }
            "last" => {
                let Some(s) = self.session_by_id(sid) else { return json!({"error": "That session no longer exists."}) };
                last_answer(&s.entries)
            }
            _ => json!({}),
        }
    }

    /// Sessions that quitting would interrupt.
    pub(super) fn busy_sessions(&self) -> usize {
        self.sessions
            .iter()
            .filter(|s| self.active_runs.contains_key(&s.id) || self.workers.has_active_waves(&s.id))
            .count()
    }
}
