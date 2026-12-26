//! The sidebar's project list on the Code side: show one project's sessions, or start a new project.

use gpui_kit::{Stateful, deferred, rgba};

use super::*;

const PROJECT_MENU_PRIORITY: usize = 1;

/// Two spellings of one folder give the same key. Empty = no folder.
fn project_key(dir: &str) -> String {
    let key = dir.trim().replace('/', "\\");
    let key = key.trim_end_matches('\\');
    if cfg!(windows) { key.to_lowercase() } else { key.to_string() }
}

/// `key` = the picked project, `None` for all of them.
pub(super) fn in_project(s: &Session, key: Option<&str>) -> bool {
    key.is_none_or(|k| !s.chat && project_key(&s.working_dir) == k)
}

#[derive(Debug, PartialEq)]
struct ProjectChoice {
    dir: String,
    name: String,
    count: usize,
}

/// Every folder that has sessions, most recently used first (`sessions` is newest first), "No
/// folder" last. `keep` stays listed when its last session is gone.
fn project_choices(sessions: &[Session], show_archived: bool, keep: Option<&str>) -> Vec<ProjectChoice> {
    let mut out: Vec<(String, ProjectChoice)> = Vec::new();
    for s in sessions.iter().filter(|s| !s.chat && (show_archived || !s.archived)) {
        let key = project_key(&s.working_dir);
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some((_, c)) => c.count += 1,
            None => out.push((key, ProjectChoice { dir: s.working_dir.clone(), name: s.project_name(), count: 1 })),
        }
    }
    if let Some(dir) = keep.filter(|d| !out.iter().any(|(k, _)| *k == project_key(d))) {
        out.push((project_key(dir), ProjectChoice { dir: dir.into(), name: folder_name(dir), count: 0 }));
    }
    // Two folders with one name are told apart by the folder they are in.
    let names: Vec<String> = out.iter().map(|(_, c)| c.name.clone()).collect();
    for (_, c) in &mut out {
        if names.iter().filter(|n| **n == c.name).count() > 1
            && let Some(parent) = std::path::Path::new(&c.dir).parent().and_then(|d| d.file_name())
        {
            c.name = format!("{} ({})", c.name, parent.to_string_lossy());
        }
    }
    out.sort_by_key(|(k, _)| k.is_empty());
    out.into_iter().map(|(_, c)| c).collect()
}

/// Marks the card that asks a chat for its folder.
pub(super) const SWITCH_HEADER: &str = "Switch to Code";
/// Its last option, which opens a folder dialog.
pub(super) const SWITCH_OTHER: &str = "Choose another folder…";

/// Marks the card an agent's `switch_folder` request turns into.
pub(super) const FOLDER_HEADER: &str = "Switch folder";
const FOLDER_YES: &str = "Switch and carry on";
const FOLDER_NO: &str = "Stay here";

/// The folder an agent asked its session to move to; the error text goes back to the agent.
fn asked_folder(params: &serde_json::Value, now: &str) -> Result<PathBuf, String> {
    let raw = params["folder"].as_str().unwrap_or_default().trim();
    let path = std::path::Path::new(raw);
    if !path.is_absolute() {
        return Err("Needs `folder`: the full path of an existing folder".into());
    }
    // Without `..`, so the card names the folder it really is.
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    if !path.is_dir() {
        return Err(format!("There is no folder {}", path.display()));
    }
    if project_key(&path.to_string_lossy()) == project_key(now) {
        return Err("This session already works in that folder".into());
    }
    Ok(path)
}

/// The folder a chat goes on in when the user's own words name it: a known project, or a path.
/// `named` is the model's reading of it; without the user having said it too, it counts for nothing.
fn named_folder(known: &[ProjectChoice], named: &str, said: &str) -> Option<String> {
    let words = |s: &str| {
        let s: String = s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
        format!(" {} ", s.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let (name, text) = (words(named), words(said));
    if name.trim().is_empty() || !text.contains(&name) {
        return None;
    }
    let path = std::path::Path::new(named);
    if path.is_absolute() && path.is_dir() {
        return Some(named.to_string());
    }
    let mut hits = known.iter().filter(|c| words(&c.name) == name || words(&folder_name(&c.dir)) == name);
    let hit = hits.next()?;
    hits.next().is_none().then(|| hit.dir.clone())
}

impl MuApp {
    /// Projects a chat can go on in, most recently used first.
    fn projects_on_disk(&self) -> Vec<ProjectChoice> {
        let mut all = project_choices(&self.sessions, true, None);
        all.retain(|c| !c.dir.trim().is_empty() && std::path::Path::new(&c.dir).is_dir());
        all
    }

    /// Takes the switch block out of a chat's finished answer; the project it named, if there was one.
    pub(super) fn take_chat_switch(&mut self, sid: &str) -> Option<String> {
        let sess = self.session_by_id_mut(sid).filter(|s| s.chat)?;
        let body = sess
            .entries
            .iter_mut()
            .rev()
            .take_while(|e| !matches!(e, FlightEntry::Prompt { .. }))
            .find_map(|e| match e {
                FlightEntry::AgentTurn { body, .. } if !body.trim().is_empty() => Some(body),
                _ => None,
            })?;
        let (rest, project) = crate::chat::take_switch(body)?;
        *body = if rest.is_empty() { "This needs your files, so it goes on in Code.".into() } else { rest };
        Some(project)
    }

    /// A chat asked to go on in Code. True when it did at once; else a card asks for the folder.
    pub(super) fn switch_chat(&mut self, sid: &str, project: &str, cx: &mut Context<Self>) -> bool {
        let Some(sess) = self.session_by_id(sid) else { return false };
        let said: Vec<&str> = sess
            .entries
            .iter()
            .filter_map(|e| match e {
                FlightEntry::Prompt { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let known = self.projects_on_disk();
        if let Some(dir) = named_folder(&known, project, &said.join("\n")) {
            return self.go_on_in_code(sid, dir.into(), cx);
        }
        let mut options: Vec<serde_json::Value> =
            known.iter().take(3).map(|c| json!({"label": c.name, "description": c.dir})).collect();
        options.push(json!({"label": SWITCH_OTHER, "description": "Or make a new one"}));
        let rx = self.ask_from_mu(sid, json!({
            "question": "Which folder is this project in?", "header": SWITCH_HEADER, "options": options,
        }));
        let sid = sid.to_string();
        cx.spawn(async move |weak, cx| {
            let Ok(answer) = rx.await else { return };
            let Some(picked) = answer["answers"][0]["selected"].as_array().and_then(|a| a.last()?.as_str()) else {
                return;
            };
            let dir = match known.iter().find(|c| c.name == picked) {
                Some(c) => Some(PathBuf::from(&c.dir)),
                None if std::path::Path::new(picked).is_dir() => Some(PathBuf::from(picked)),
                None => {
                    let rx = cx.update(|cx| {
                        cx.prompt_for_paths(PathPromptOptions {
                            files: false,
                            directories: true,
                            multiple: false,
                            prompt: Some("Choose a folder".into()),
                        })
                    });
                    rx.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next())
                }
            };
            if let Some(dir) = dir {
                let _ = weak.update(cx, |this, cx| this.go_on_in_code(&sid, dir, cx));
            }
        })
        .detach();
        false
    }

    /// Shows a question card of mu's own on a session.
    pub(super) fn ask_from_mu(&mut self, sid: &str, question: serde_json::Value) -> tokio::sync::oneshot::Receiver<serde_json::Value> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.cancel_pending_question_for(sid);
        self.pending_questions.insert(
            sid.to_string(),
            PendingQuestion {
                id: Uuid::new_v4().to_string(),
                asked_at: std::time::Instant::now(),
                items: parse_question_items(&question),
                active_idx: 0,
                reply: Some(tx),
                secret: None,
            },
        );
        self.remote_tracker.mark_dirty();
        rx
    }

    /// `switch_folder`: an agent wants its session in another folder. A run can't change folder
    /// midway, so the card waits until the turn ends. Only the user's answer switches, whatever
    /// Bypass is set to: the folder is what the session's agents may work in.
    pub(super) fn switch_folder_control(&mut self, sid: &str, params: &serde_json::Value, cx: &mut Context<Self>) -> serde_json::Value {
        let Some(sess) = self.session_by_id(sid).filter(|s| !s.chat) else {
            return json!({"ok": false, "error": "Unknown session"});
        };
        match asked_folder(params, &sess.working_dir) {
            Ok(dir) => {
                self.folder_requests.insert(sid.to_string(), dir);
                if !self.active_runs.contains_key(sid) {
                    self.ask_for_folder(sid, cx);
                }
                json!({"ok": true, "note": "Not switched yet. The user gets a card when your turn ends, so end it now; if they accept, you are started again in that folder."})
            }
            Err(error) => json!({"ok": false, "error": error}),
        }
    }

    /// Shows the card for the folder the session's agent asked for, if it did.
    pub(super) fn ask_for_folder(&mut self, sid: &str, cx: &mut Context<Self>) {
        let Some(dir) = self.folder_requests.remove(sid) else { return };
        let rx = self.ask_from_mu(sid, json!({
            "question": format!("Switch this session to {}?", dir.display()),
            "header": FOLDER_HEADER,
            "options": [
                {"label": FOLDER_YES, "description": "The agent goes on by itself in that folder", "recommended": true},
                {"label": FOLDER_NO, "description": "Nothing changes"},
            ],
        }));
        let sid = sid.to_string();
        cx.spawn(async move |weak, cx| {
            let Ok(answer) = rx.await else { return };
            let Some(picked) = answer["answers"][0]["selected"].as_array().and_then(|a| a.last()?.as_str()) else { return };
            let _ = weak.update(cx, |this, cx| match picked {
                FOLDER_YES => this.go_on_in_folder(&sid, dir, cx),
                FOLDER_NO => {}
                // A phone can type an answer instead: it goes to the agent, and nothing switches.
                said => this.send_for_user(&sid, said.to_string(), "Mobile", cx),
            });
        })
        .detach();
        cx.notify();
    }

    /// Moves the session to `dir` and starts its agent again there.
    fn go_on_in_folder(&mut self, sid: &str, dir: PathBuf, cx: &mut Context<Self>) {
        self.apply_workspace_folder(sid.to_string(), dir.clone(), cx);
        // Another folder still: refused, because a run or a file operation is going on.
        if self.session_by_id(sid).is_some_and(|s| std::path::Path::new(&s.working_dir) == dir) {
            let text = format!("This session now works in {}. Go on with what I asked.", dir.display());
            self.send_for_user(sid, text, "Folder", cx);
        }
    }

    /// Starts the session's next turn with `text`, when none is running.
    pub(super) fn send_for_user(&mut self, sid: &str, text: String, badge: &str, cx: &mut Context<Self>) {
        if self.block_while_running(sid, cx) {
            return;
        }
        let prompt_id = Uuid::new_v4().to_string();
        let Some(sess) = self.session_by_id_mut(sid) else { return };
        sess.status = SessionStatus::Running;
        sess.entries.push(FlightEntry::Prompt {
            id: prompt_id.clone(),
            text: text.clone(),
            timestamp: Local::now(),
            checkpoint: None,
            badge: Some(badge.into()),
        });
        let build = sess.mode() == SessionMode::Build && sess.has_folder();
        self.launch_run_for_session(sid.to_string(), text, Vec::new(), build.then_some(prompt_id), cx);
        self.persist_session(sid, cx);
        cx.notify();
    }

    /// Turns the chat into a Code session in `dir` and sends the user's last message again there.
    fn go_on_in_code(&mut self, sid: &str, dir: PathBuf, cx: &mut Context<Self>) -> bool {
        if !self.session_by_id(sid).is_some_and(|s| s.chat) {
            return false;
        }
        self.apply_workspace_folder(sid.to_string(), dir, cx);
        // Refused: a file operation is running there, or the chat was given another message.
        if self.session_by_id(sid).is_none_or(|s| s.chat) {
            return false;
        }
        self.status_notice = Some("Switched to Code".into());
        if self.active_session().id == sid {
            self.side_slide_at = Some(std::time::Instant::now());
        }
        let last = self.session_by_id(sid).and_then(|s| {
            s.entries.iter().rev().find_map(|e| match e {
                FlightEntry::Prompt { id, text, .. } => Some((id.clone(), text.clone())),
                _ => None,
            })
        });
        let Some((id, text)) = last else { return false };
        // As it was sent, with what was attached; after a restart only its text is left.
        let (prompt, images) = self.chat_sent.remove(sid).unwrap_or((text, Vec::new()));
        self.launch_run_for_session(sid.to_string(), prompt, images, Some(id), cx);
        self.persist_session(sid, cx);
        cx.notify();
        true
    }
}

pub(super) fn folder_name(dir: &str) -> String {
    if dir.trim().is_empty() {
        return "No folder".into();
    }
    std::path::Path::new(dir)
        .file_name()
        .map_or_else(|| dir.to_string(), |n| n.to_string_lossy().into_owned())
}

impl MuApp {
    /// The picked project's key; chats have no project, so nothing is filtered on their side.
    pub(super) fn project_filter_key(&self) -> Option<String> {
        self.project_filter
            .as_deref()
            .filter(|_| !self.active_session().chat)
            .map(project_key)
    }

    pub(super) fn project_filter_name(&self) -> Option<String> {
        self.project_filter
            .as_deref()
            .filter(|_| !self.active_session().chat)
            .map(folder_name)
    }

    /// A session that was just given `dir` must not land outside the list on screen.
    pub(super) fn follow_project(&mut self, dir: &str) {
        if self.project_filter.is_some() {
            self.project_filter = Some(dir.to_string());
        }
    }

    /// Closes the project list on a click anywhere else.
    pub(super) fn render_project_menu_backdrop(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.project_menu_open {
            return None;
        }
        Some(
            deferred(div().id("project-menu-backdrop").absolute().inset_0().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.project_menu_open = false;
                    cx.notify();
                }),
            ))
            .with_priority(PROJECT_MENU_PRIORITY)
            .into_any_element(),
        )
    }

    /// The button and, when open, its list. Both go straight into the filter line, so that the list is
    /// as wide as the line and not as the button.
    pub(super) fn render_project_filter(&self, p: &OledPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.active_session().chat {
            return Vec::new();
        }
        let interactive = !self.has_modal_overlay_open();
        let open = self.project_menu_open;
        let picked = self.project_filter_key();
        let choices = project_choices(&self.sessions, self.show_archived, self.project_filter.as_deref());
        let current = picked
            .as_ref()
            .and_then(|k| choices.iter().find(|c| project_key(&c.dir) == *k))
            .map_or("All projects".to_string(), |c| c.name.clone());

        let trigger = crate::ui::a11y::a11y_button(
            div().id("project-filter"),
            p.signal,
            format!("Project: {current}"),
            interactive,
        )
        .aria_expanded(open)
        .min_w_0()
        .h_full()
        .px(px(8.))
        .rounded(self.inner_rad())
        .flex()
        .items_center()
        .gap(px(5.))
        .cursor_pointer()
        .when(open, |d| d.bg(p.hover))
        .hover(|s| s.bg(p.hover))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(cx.listener(|this, _, _, cx| {
            if !this.has_modal_overlay_open() {
                this.project_menu_open = !this.project_menu_open;
                cx.notify();
            }
        }))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(self.fs(11.5))
                .text_color(if picked.is_some() { p.ink_1 } else { p.ink_2 })
                .when(picked.is_some(), |d| d.font_medium())
                .child(current),
        )
        .child(svg().path("icons/chevron-down.svg").size(px(10.)).flex_shrink_0().text_color(p.ink_3));

        let menu = (open && interactive).then(|| self.render_project_menu(p, choices, picked, cx));
        let button = div().flex_1().min_w_0().h_full().flex().justify_end().child(trigger).into_any_element();
        std::iter::once(button).chain(menu).collect()
    }

    fn render_project_menu(
        &self,
        p: &OledPalette,
        choices: Vec<ProjectChoice>,
        picked: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = |el: Stateful<Div>| {
            el.w_full()
                .flex_shrink_0()
                .h(px(28.))
                .px(px(8.))
                .rounded(self.inner_rad())
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .text_size(self.fs(11.5))
                .text_color(p.ink_1)
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        };
        let total = choices.iter().map(|c| c.count).sum();
        let all = (None, "All projects".to_string(), total);
        let rows = std::iter::once(all)
            .chain(choices.into_iter().map(|c| (Some(c.dir), c.name, c.count)))
            .enumerate()
            .map(|(i, (dir, name, count))| {
                let active = dir.as_deref().map(project_key) == picked;
                row(crate::ui::a11y::a11y_option(
                    div().id(("project-option", i)),
                    p.signal,
                    format!("{name}, {count}"),
                    active,
                    true,
                ))
                .when_some(dir.clone().filter(|d| !d.is_empty()), |d, path| {
                    d.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.project_filter = dir.clone();
                    this.project_menu_open = false;
                    cx.notify();
                }))
                .child(div().w(px(12.)).flex_shrink_0().when(active, |d| {
                    d.child(svg().path("icons/check.svg").size(px(12.)).text_color(p.ink_1))
                }))
                .child(div().flex_1().min_w_0().truncate().when(active, |d| d.font_medium()).child(name))
                .child(div().flex_shrink_0().text_size(self.fs(11.)).text_color(p.ink_3).child(count.to_string()))
            })
            .collect::<Vec<_>>();
        let new_project = row(crate::ui::a11y::a11y_button(div().id("new-project-btn"), p.signal, "New project", true))
            .on_click(cx.listener(|this, _, _, cx| {
                this.project_menu_open = false;
                this.pick_workspace_folder(true, cx);
            }))
            .child(svg().path("icons/plus.svg").size(px(12.)).flex_shrink_0().text_color(p.ink_2))
            .child("New project…");

        let shadow = crate::ui::fluid_overlay::compute_overlay_shadow(
            if p.is_light { rgba(0x382e1f14) } else { rgba(0x00000048) },
            6.0,
            16.0,
            1.0,
        );
        deferred(
            div()
                .id("project-menu")
                .absolute()
                .top(px(28.))
                // As wide as the session cards under it, which start 2 px further out.
                .left(px(-2.))
                .right(px(-2.))
                .p(px(3.))
                .rounded(self.rad())
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line_strong)
                .shadow(vec![shadow])
                .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Menus))
                .occlude()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("project-menu-list")
                        .w_full()
                        .max_h(px(280.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .children(rows),
                )
                .child(div().flex_shrink_0().h(px(1.)).my(px(3.)).bg(p.line))
                .child(new_project),
        )
        .with_priority(PROJECT_MENU_PRIORITY + 1)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sess(dir: &str) -> Session {
        Session::new_blank(dir.into(), String::new(), Vec::new(), 1)
    }

    #[test]
    fn a_chat_goes_only_where_the_user_said() {
        let known = project_choices(&[sess(r"C:\work\my-shop"), sess(r"C:\mu"), sess(r"C:\a\web"), sess(r"C:\b\web")], false, None);
        let go = |named: &str, said: &str| named_folder(&known, named, said);
        assert_eq!(go("mu", "Fix the search in Mu, please").as_deref(), Some(r"C:\mu"));
        assert_eq!(go("my shop", "open my-shop").as_deref(), Some(r"C:\work\my-shop"));
        assert_eq!(go("mu", "that is too much"), None, "only the model named it");
        assert_eq!(go("web", "fix web"), None, "two folders have that name");
        assert_eq!(go("", "fix it"), None);
        let here = env!("CARGO_MANIFEST_DIR");
        assert_eq!(go(here, &format!("look in {here}")).as_deref(), Some(here));
        assert_eq!(go(here, "look around"), None);
    }

    #[test]
    fn an_agent_can_only_ask_for_another_real_folder() {
        let here = env!("CARGO_MANIFEST_DIR");
        let ask = |folder: &str, now: &str| asked_folder(&json!({"folder": folder}), now);
        assert_eq!(ask(here, "").unwrap(), PathBuf::from(here));
        assert_eq!(ask(&format!("{here}/src/.."), "").unwrap(), PathBuf::from(here), "the card shows the real folder");
        assert!(ask(&format!("{here}/"), here).unwrap_err().contains("already"));
        assert!(ask(&format!("{here}/no-such-folder"), "").is_err());
        assert!(ask(&format!("{here}/Cargo.toml"), "").is_err(), "a file");
        assert!(ask("src", "").is_err(), "not a full path");
        assert!(asked_folder(&json!({}), "").is_err());
    }

    #[test]
    fn projects_group_one_folder_and_tell_same_names_apart() {
        let mut all = vec![sess(""), sess(r"C:\work\shop"), sess("C:/work/shop/"), sess(r"C:\old\shop"), sess(r"C:\mu")];
        all.push(Session { chat: true, ..sess("") });
        all.push(Session { archived: true, ..sess(r"C:\gone") });

        let got = project_choices(&all, false, None);
        let rows: Vec<(&str, usize)> = got.iter().map(|c| (c.name.as_str(), c.count)).collect();
        assert_eq!(rows, [("shop (work)", 2), ("shop (old)", 1), ("mu", 1), ("No folder", 1)]);
        assert_eq!(project_choices(&all, true, None).len(), 5);
        assert!(project_choices(&all, false, Some(r"D:\new")).iter().any(|c| c.name == "new" && c.count == 0));

        let key = project_key(r"C:\work\shop");
        let shown: Vec<usize> = (0..all.len()).filter(|&i| in_project(&all[i], Some(&key))).collect();
        assert_eq!(shown, [1, 2]);
        // "No folder" is a project of its own and never means the chats.
        assert_eq!(all.iter().filter(|s| in_project(s, Some(""))).count(), 1);
        assert!(all.iter().all(|s| in_project(s, None)));
    }
}
