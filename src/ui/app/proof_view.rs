//! "Check the work": mu runs the project's own tests and shows what came out beside the changes.

use super::*;
use super::remote_wire::{CheckWire, head_str};
use crate::proof::{self, Outcome};
use crate::ui::a11y::a11y_button;
use crate::ui::primitives::{ButtonVariant, action_button};
use std::path::Path;

/// How a project is checked, when the user chose it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Setup {
    command: Option<String>,
    /// Check after every run that changed files.
    auto: bool,
}

enum Phase {
    Running,
    Done(Outcome),
    /// It could not run or was stopped.
    Broken(String),
}

struct Check {
    id: u64,
    command: String,
    phase: Phase,
    /// The changes it looked at.
    seen: u64,
    /// The changes are different now.
    stale: bool,
    picture: Option<PathBuf>,
    open: bool,
    cancel: watch::Sender<bool>,
}

#[derive(Default)]
pub(super) struct Proofs {
    checks: HashMap<String, Check>,
    /// By project folder.
    setups: HashMap<String, Setup>,
    /// The local page each session's agent last looked at.
    pages: HashMap<String, String>,
    last_id: u64,
}

fn setups_path() -> PathBuf {
    MuConfig::config_dir().join("checks.json")
}

impl Proofs {
    pub(super) fn load() -> Self {
        let setups = std::fs::read(setups_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { setups, ..Default::default() }
    }

    fn change_setup(&mut self, dir: &str, f: impl FnOnce(&mut Setup)) -> anyhow::Result<()> {
        f(self.setups.entry(dir.to_string()).or_default());
        self.setups.retain(|_, s| *s != Setup::default());
        crate::storage::atomic_write(&setups_path(), serde_json::to_vec_pretty(&self.setups)?)
    }

    fn auto(&self, dir: &str) -> bool {
        self.setups.get(dir).is_some_and(|s| s.auto)
    }

    pub(super) fn note_page(&mut self, sid: &str, url: &str) {
        if local_address(url).is_some() {
            self.pages.insert(sid.to_string(), url.to_string());
        }
    }

    /// The session's check as the phone shows it.
    pub(super) fn wire(&self, sid: &str) -> Option<CheckWire> {
        let c = self.checks.get(sid)?;
        let (state, headline) = match &c.phase {
            Phase::Running => ("running", ""),
            Phase::Done(o) => (if o.passed { "passed" } else { "failed" }, o.headline.as_str()),
            Phase::Broken(why) => ("broken", why.as_str()),
        };
        Some(CheckWire {
            state,
            command: head_str(&c.command, 1024).to_string(),
            headline: head_str(headline, 2048).to_string(),
            stale: c.stale,
        })
    }

    /// Whether the session has a check, and whether it is running now.
    pub(super) fn status(&self, sid: &str) -> (bool, bool) {
        let c = self.checks.get(sid);
        (c.is_some(), c.is_some_and(|c| matches!(c.phase, Phase::Running)))
    }

    /// Everything the card shows, for the panel's redraw check.
    pub(super) fn sig(&self, sid: &str, dir: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        self.auto(dir).hash(&mut h);
        if let Some(c) = self.checks.get(sid) {
            (c.id, matches!(c.phase, Phase::Running), c.stale, c.open, &c.picture).hash(&mut h);
        }
        h.finish()
    }
}

/// `localhost:5173` for a page on this PC.
fn local_address(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    let (name, port) = host.rsplit_once(':').unwrap_or((host, if url.starts_with("https") { "443" } else { "80" }));
    (["localhost", "127.0.0.1"].contains(&name) && port.parse::<u16>().is_ok()).then(|| format!("{name}:{port}"))
}

/// A picture of the page in a browser of its own, so the user's Live View stays where it is.
async fn picture_of(sid: &str, url: &str) -> Option<PathBuf> {
    let addr = local_address(url)?;
    // A server that is gone would give a picture of the browser's error page.
    tokio::time::timeout(Duration::from_secs(2), tokio::net::TcpStream::connect(&addr)).await.ok()?.ok()?;
    let ctrl = BrowserController::new();
    let room = format!("check-{sid}");
    let out = ctrl.send_action(&room, json!({"action": "open", "url": url, "headed": false})).await;
    ctrl.close().await;
    let shot = out.ok()?.frame_path?;
    // Under a new name: pictures are remembered by their path.
    let dir = shot.parent()?.to_path_buf();
    let name = format!("checked-{}.{}", Uuid::new_v4(), shot.extension()?.to_str()?);
    for old in std::fs::read_dir(&dir).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("checked-")) {
        let _ = std::fs::remove_file(old.path());
    }
    let kept = dir.join(name);
    std::fs::copy(&shot, &kept).ok()?;
    Some(kept)
}

fn duration_label(secs: u64) -> String {
    if secs < 60 { format!("{secs}s") } else { format!("{}m {}s", secs / 60, secs % 60) }
}

fn fix_request(command: &str, out: &Outcome) -> String {
    format!(
        "mu ran `{command}` to check the work and it failed. Find the cause and fix it, then run it again to be sure.\n\n```\n{}\n```",
        out.tail.join("\n")
    )
}

/// The command in `/check with <command>`.
pub(super) fn parse_check_command(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix("/check with ")?.trim();
    (!rest.is_empty() && !rest.contains('\n')).then_some(rest)
}

impl MuApp {
    /// `/check with <command>`: remembers it for this project and runs it.
    pub(super) fn check_with(&mut self, command: &str, cx: &mut Context<Self>) {
        let dir = self.active_session().working_dir.clone();
        if !self.active_session().has_folder() {
            self.status_notice = Some("A check needs a project folder".into());
            cx.notify();
            return;
        }
        if let Err(e) = self.proofs.change_setup(&dir, |s| s.command = Some(command.to_string())) {
            self.status_notice = Some(format!("The command could not be saved: {e}"));
        }
        self.check_active_work(cx);
    }

    pub(super) fn check_active_work(&mut self, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        if let Err(why) = self.start_check(&sid, cx) {
            self.status_notice = Some(why);
        }
        cx.notify();
    }

    pub(super) fn start_check(&mut self, sid: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let sess = if self.active_session().id == sid { Some(self.active_session()) } else { self.session_by_id(sid) };
        let sess = sess.filter(|s| s.has_folder()).ok_or("A check needs a project folder")?;
        let dir = PathBuf::from(&sess.working_dir);
        if self.proofs.checks.get(sid).is_some_and(|c| matches!(c.phase, Phase::Running)) {
            return Err("The check is still running".into());
        }
        let own = self.proofs.setups.get(&sess.working_dir).and_then(|s| s.command.clone());
        let found = own.map(|c| (dir.clone(), c)).or_else(|| proof::find_command(&dir));
        let seen = proof::fingerprint(&sess.diffs);
        let (cancel, rx) = watch::channel(false);
        self.proofs.last_id += 1;
        let id = self.proofs.last_id;
        self.remote_tracker.mark_dirty();
        let Some((run_dir, command)) = found else {
            let phase = Phase::Broken("No tests found in this project. To choose what runs, type /check with and your command, like /check with npm test".into());
            self.proofs.checks.insert(sid.to_string(), Check { id, command: String::new(), phase, seen, stale: false, picture: None, open: false, cancel });
            return Ok(());
        };
        self.proofs.checks.insert(
            sid.to_string(),
            Check { id, command: command.clone(), phase: Phase::Running, seen, stale: false, picture: None, open: false, cancel },
        );
        let page = self.proofs.pages.get(sid).cloned();
        let (rt, sid) = (self.runtime.clone(), sid.to_string());
        cx.spawn(async move |weak, cx| {
            let started = std::time::Instant::now();
            let room = sid.clone();
            let (seen, result, took, picture) = rt
                .spawn(async move {
                    let seen = tokio::task::spawn_blocking(move || proof::fingerprint(&git::working_tree_snapshot(&dir).diffs)).await.unwrap_or(seen);
                    let result = proof::run(&run_dir, &command, rx).await;
                    let took = started.elapsed().as_secs();
                    let picture = match page.filter(|_| result.is_ok()) {
                        Some(url) => picture_of(&room, &url).await,
                        None => None,
                    };
                    (seen, result, took, picture)
                })
                .await
                .unwrap_or_else(|e| (0, Err(format!("The check broke off: {e}")), 0, None));
            let _ = weak.update(cx, |this, cx| this.check_ended(&sid, id, seen, result, took, picture, cx));
        })
        .detach();
        cx.notify();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn check_ended(
        &mut self,
        sid: &str,
        id: u64,
        seen: u64,
        result: Result<Outcome, String>,
        took: u64,
        picture: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.proofs.last_id += 1;
        let new_id = self.proofs.last_id;
        let Some(c) = self.proofs.checks.get_mut(sid).filter(|c| c.id == id) else { return };
        c.id = new_id;
        c.seen = seen;
        c.picture = picture;
        let command = c.command.clone();
        let passed = result.as_ref().ok().map(|o| o.passed);
        if let Ok(o) = &result {
            let verdict = if o.passed { "passed" } else { "failed" };
            let note = format!("mu ran `{command}`: {verdict} in {}. {}.", duration_label(took), o.headline.trim_end_matches('.'));
            // A run that has started meanwhile is still adding to the chat.
            if !self.active_runs.contains_key(sid)
                && let Some(s) = self.session_by_id_mut(sid)
            {
                s.entries.push(FlightEntry::SystemNote { text: note, is_error: false });
                self.persist_session(sid, cx);
            }
        }
        if let Some(c) = self.proofs.checks.get_mut(sid) {
            c.open = passed == Some(false);
            c.phase = match result {
                Ok(o) => Phase::Done(o),
                Err(e) => Phase::Broken(e),
            };
            self.remote_tracker.mark_dirty();
        }
        if let Some(passed) = passed
            && self.config.safety.desktop_notifications
            && (!self.window_active || self.active_session().id != sid)
        {
            let title = self.session_by_id(sid).map(|s| s.title.clone()).unwrap_or_default();
            notify::send_desktop_notification(if passed { "The check passed" } else { "The check failed" }, &title, sid);
        }
        cx.notify();
    }

    /// The changes were read again after a run: marks an older check, and checks if the project wants that.
    pub(super) fn work_changed(&mut self, sid: &str, finished: bool, cx: &mut Context<Self>) {
        let Some(s) = self.session_by_id(sid) else { return };
        let (now, clean, dir) = (proof::fingerprint(&s.diffs), s.diffs.is_empty(), s.working_dir.clone());
        let same = self.proofs.checks.get(sid).is_some_and(|c| c.seen == now);
        if let Some(c) = self.proofs.checks.get_mut(sid) {
            // Nothing left to compare after a commit.
            c.stale = !same && !clean;
            self.remote_tracker.mark_dirty();
        }
        if finished && !clean && !same && self.proofs.auto(&dir) {
            let _ = self.start_check(sid, cx);
        }
    }

    fn fix_failed_check(&mut self, cx: &mut Context<Self>) {
        let sid = self.active_session().id.clone();
        if self.active_runs.contains_key(&sid) {
            self.status_notice = Some("This session is still working".into());
            cx.notify();
            return;
        }
        let Some(Check { command, phase: Phase::Done(out), .. }) = self.proofs.checks.get(&sid) else { return };
        let text = fix_request(command, out);
        self.launch_followup_batch(&sid, vec![(text, vec![])], cx);
        self.persist_session(&sid, cx);
        cx.notify();
    }

    /// Under the changes in the side panel. Nothing without changes, unless something was checked.
    pub(super) fn render_proof(&self, p: &OledPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sess = self.active_session();
        let check = self.proofs.checks.get(&sess.id);
        if !sess.has_folder() || (check.is_none() && sess.diffs.is_empty()) {
            return None;
        }
        let interactive = !self.has_modal_overlay_open();
        let button = |id: &'static str, variant, label: &'static str| {
            a11y_button(action_button(id, p, variant, label, px(11.), crate::ui::palette::corner(5.)), p.signal, label, interactive)
        };
        let auto = self.proofs.auto(&sess.working_dir);
        let tip = |text: &'static str| {
            move |window: &mut Window, cx: &mut gpui_kit::App| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
        };
        let auto_box = a11y_button(div().id("check-auto"), p.signal, "Check each time the agent finishes", interactive)
            .aria_expanded(auto)
            .flex_shrink_0()
            .h_full()
            .px_1()
            .flex()
            .items_center()
            .gap_1p5()
            .cursor_pointer()
            .tooltip(tip("Check each time the agent finishes"))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, _, cx| {
                let dir = this.active_session().working_dir.clone();
                if let Err(e) = this.proofs.change_setup(&dir, |s| s.auto = !auto) {
                    this.status_notice = Some(format!("This could not be saved: {e}"));
                }
                cx.notify();
            }))
            .child(
                div()
                    .size(px(13.))
                    .flex_shrink_0()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(if auto { p.ink_2 } else { p.line_strong })
                    .bg(if auto { p.bg_3 } else { p.bg_0 })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(auto, |d| d.child(svg().path("icons/check.svg").size(px(9.)).text_color(p.ink_1))),
            )
            .child(div().text_size(crate::ui::theme::ts(10.5)).text_color(p.ink_3).child("Auto"));

        let start = |label| {
            button("check-work", ButtonVariant::Secondary, label)
                .flex_1()
                .tooltip(tip("Runs this project's own tests"))
                .on_click(cx.listener(|this, _, _, cx| this.check_active_work(cx)))
        };
        let actions = div().flex().items_center().gap_1p5();
        let body = match check {
            None => div().child(actions.child(start("Check the work")).child(auto_box)),
            Some(c) => {
                let (icon, ink, title, detail): (_, _, &str, String) = match &c.phase {
                    Phase::Running => ("icons/refresh-cw.svg", p.ink_3, "Checking", c.command.clone()),
                    Phase::Done(o) if o.passed => ("icons/check.svg", p.diff_add_fg, "Passed", o.headline.clone()),
                    Phase::Done(o) => ("icons/triangle-alert.svg", p.diff_del_fg, "Failed", o.headline.clone()),
                    Phase::Broken(_) => ("icons/triangle-alert.svg", p.warn_fg, "Not checked", String::new()),
                };
                let tail = match &c.phase {
                    Phase::Done(o) => o.shown(),
                    _ => vec![],
                };
                let running = matches!(c.phase, Phase::Running);
                let failed = matches!(&c.phase, Phase::Done(o) if !o.passed);
                let open = c.open && !tail.is_empty();
                let head = a11y_button(div().id("check-result"), p.signal, format!("{title}. {detail}"), interactive && !tail.is_empty())
                    .aria_expanded(open)
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(!tail.is_empty(), |d| d.cursor_pointer())
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let sid = this.active_session().id.clone();
                        if let Some(c) = this.proofs.checks.get_mut(&sid) {
                            c.open = !c.open;
                            cx.notify();
                        }
                    }))
                    .child(svg().path(icon).size(px(12.)).flex_shrink_0().text_color(ink))
                    .child(div().flex_shrink_0().text_size(crate::ui::theme::ts(11.)).font_medium().text_color(p.ink_1).child(title.to_string()))
                    .child(div().flex_1().min_w_0().truncate().text_size(crate::ui::theme::ts(10.5)).text_color(p.ink_3).child(detail))
                    .when(!tail.is_empty(), |d| {
                        d.child(
                            svg()
                                .path(if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" })
                                .size(px(10.))
                                .flex_shrink_0()
                                .text_color(p.ink_3),
                        )
                    });
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(head)
                    .when_some(if let Phase::Broken(why) = &c.phase { Some(why.clone()) } else { None }, |d, why| {
                        d.child(div().w_full().text_size(crate::ui::theme::ts(10.5)).text_color(p.ink_3).child(why))
                    })
                    .when(c.stale, |d| d.child(div().text_size(crate::ui::theme::ts(10.5)).text_color(p.ink_3).child("Files changed since this check.")))
                    .child(if running {
                        actions.child(button("check-stop", ButtonVariant::Secondary, "Stop").flex_1().on_click(cx.listener(|this, _, _, cx| {
                            let sid = this.active_session().id.clone();
                            if let Some(c) = this.proofs.checks.get(&sid) {
                                let _ = c.cancel.send(true);
                            }
                            cx.notify();
                        })))
                    } else {
                        actions.child(start("Check again")).when(failed, |d| {
                            d.child(
                                button("check-fix", ButtonVariant::AccentSoft, "Ask to fix")
                                    .flex_1()
                                    .on_click(cx.listener(|this, _, _, cx| this.fix_failed_check(cx))),
                            )
                        })
                    }.child(auto_box))
                    .when(open, |d| {
                        d.child(
                            div()
                                .w_full()
                                .p_1p5()
                                .rounded(crate::ui::palette::corner(5.))
                                .bg(p.bg_0)
                                .border_1()
                                .border_color(p.line)
                                .font_family(self.appearance().code_font.clone())
                                .text_size(crate::ui::theme::ts(10.))
                                .text_color(p.ink_2)
                                .child(div().w_full().truncate().text_color(p.ink_3).child(format!("> {}", c.command)))
                                .children(tail.iter().map(|l| div().w_full().truncate().child(l.to_string()))),
                        )
                    })
                    .when_some(c.picture.clone(), |d, pic| {
                        let picture = self.cover_picture(&pic, media_view::INLINE, gpui_kit::relative(1.).into(), p, cx);
                        d.child(div().text_size(crate::ui::theme::ts(10.5)).text_color(p.ink_3).child("The page after the check")).child(
                            a11y_button(div().id("check-picture"), p.signal, "Open the picture of the page", interactive)
                                .w_full()
                                .h(px(130.))
                                .rounded(crate::ui::palette::corner(5.))
                                .overflow_hidden()
                                .border_1()
                                .border_color(p.line)
                                .cursor_pointer()
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_with_system(&pic)))
                                .child(picture),
                        )
                    })
            }
        };
        Some(body.pt_2().border_t_1().border_color(p.line).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_on_this_pc_get_a_picture() {
        assert_eq!(local_address("http://localhost:5173/cart?x=1").as_deref(), Some("localhost:5173"));
        assert_eq!(local_address("http://127.0.0.1/").as_deref(), Some("127.0.0.1:80"));
        for u in ["https://example.com", "http://localhost.evil.com:80/", "file:///C:/a.html", "http://localhost:80@evil.com/"] {
            assert_eq!(local_address(u), None, "{u}");
        }
    }

    #[test]
    fn a_check_command_is_only_taken_when_it_is_meant() {
        assert_eq!(parse_check_command("/check with npm run e2e "), Some("npm run e2e"));
        assert_eq!(parse_check_command("/check the login page"), None);
        assert_eq!(parse_check_command("/check with "), None);
    }
}
