//! Chats in the UI: starting one, the sidebar's Chat / Code switch, and turning it into a project session.

use super::*;
use crate::ui::motion::ease_out_ui;
use std::time::Instant;

/// Turns a blank session without a folder into a chat: one node, the Assistant.
pub(super) fn make_chat(sess: &mut Session) {
    sess.chat = true;
    sess.nodes.truncate(1);
    for n in &mut sess.nodes {
        n.role = "Assistant".into();
        n.ultracode = false;
    }
}

impl MuApp {
    pub(super) fn new_chat(&mut self, cx: &mut Context<Self>) -> String {
        self.create_session_with_folder(None, cx);
        let sess = &mut self.sessions[0];
        make_chat(sess);
        let sid = sess.id.clone();
        self.persist_session(&sid, cx);
        cx.notify();
        sid
    }

    /// `new_chat` from the keyboard, the sidebar or a command: the composer is ready to type in.
    pub(super) fn new_chat_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_chat(cx);
        self.composer_input.update(cx, |s, cx| s.focus(window, cx));
    }

    /// True (with a notice) when `panel` must not open because the active session is a chat.
    pub(super) fn chat_refuses(&mut self, panel: &str, cx: &mut Context<Self>) -> bool {
        let chat = self.active_session().chat;
        if chat {
            self.status_notice = Some(format!("{panel} needs a project. Use Continue in a project first."));
            cx.notify();
        }
        chat
    }

    /// Whichever way a chat became the active session, panels left open by a project go away.
    pub(super) fn close_project_panels_in_chat(&mut self) {
        if !self.active_session().chat {
            return;
        }
        for (open, panel) in [
            (self.diff_open, SidePanel::Diff),
            (self.files_open, SidePanel::Files),
            (self.live_view_open, SidePanel::LiveView),
        ] {
            if open {
                self.toggle_side_panel(panel);
            }
        }
    }

    /// A chat that was just given a folder goes on as an ordinary Build session.
    pub(super) fn continue_chat_in_project(&mut self, sid: &str) {
        let nodes = self.default_new_session_nodes();
        if let Some(sess) = self.session_by_id_mut(sid).filter(|s| s.chat) {
            sess.leave_chat(nodes);
            sess.entries.push(FlightEntry::SystemNote {
                text: format!(
                    "Switched to Code in {}. Agents can now read and edit files here.",
                    sess.project_name()
                ),
                is_error: false,
            });
            self.selected_node_id = None;
        }
    }

    /// The Chat / Code switch: goes back to the session last open on that side, else to its newest,
    /// else starts one. The sidebar follows the open session, so there is no side to store.
    pub(super) fn show_side(&mut self, chat: bool, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() || self.active_session().chat == chat {
            return;
        }
        let here = self.active_session().id.clone();
        let back = self
            .other_side_session
            .replace(here)
            .and_then(|id| self.sessions.iter().position(|s| s.id == id && s.chat == chat));
        // Opening a session closes a compact window's sidebar; switching sides must not.
        let overlay = self.layout.compact_overlay;
        match back.or_else(|| newest_on_side(&self.sessions, chat)) {
            Some(idx) => self.select_session(idx, cx),
            None if chat => drop(self.new_chat(cx)),
            None => self.create_session_with_folder(None, cx),
        }
        self.layout.compact_overlay = overlay;
        self.side_slide_at = Some(Instant::now());
        cx.notify();
    }

    pub(super) fn render_side_switch(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        const SEG_W: f32 = 28.;
        let on_chat = self.active_session().chat;
        let interactive = !self.has_modal_overlay_open();
        let motion = self.motion();
        let slide = side_slide_duration(motion);
        let to = if on_chat { 0. } else { SEG_W };
        let pill = div().absolute().top_0().bottom_0().w(px(SEG_W)).rounded(self.inner_rad()).bg(p.bg_3);
        let pill = if self.side_slide_at.is_some_and(|t| t.elapsed() < slide) {
            pill.with_animation(
                ("side-pill", on_chat as usize),
                motion.animation(slide).with_easing(ease_out_ui()),
                move |el, t| el.left(px(SEG_W - to + (2. * to - SEG_W) * t)),
            )
            .into_any_element()
        } else {
            pill.left(px(to)).into_any_element()
        };
        let segments = [true, false].map(|chat| {
            let active = chat == on_chat;
            // The hidden side says when something there is working or waiting.
            let (mut busy, mut waiting) = (false, false);
            for s in self.sessions.iter().filter(|s| !active && s.chat == chat) {
                waiting |= s.status == SessionStatus::NeedsApproval;
                busy |= s.status == SessionStatus::Running || self.active_runs.contains_key(&s.id);
            }
            let name = if chat { "Chat" } else { "Code" };
            let label = match (waiting, busy) {
                (true, _) => format!("{name}, waiting for you"),
                (_, true) => format!("{name}, working"),
                _ => name.to_string(),
            };
            crate::ui::a11y::a11y_tab(
                div().id(if chat { "side-chat" } else { "side-code" }),
                p.signal,
                label,
                active,
                interactive,
            )
            .relative()
            .w(px(SEG_W))
            .h_full()
            .rounded(self.inner_rad())
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(!active, |d| d.hover(|s| s.bg(p.hover)))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(if chat {
                    "Chat: one model, no project"
                } else {
                    "Code: sessions that work in a project"
                })
                .build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, _, cx| this.show_side(chat, cx)))
            .child(
                svg()
                    .path(if chat { "icons/chat.svg" } else { "icons/code.svg" })
                    .size(px(15.))
                    .text_color(if active { p.ink_1 } else { p.ink_2 }),
            )
            .when(waiting || busy, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right(px(3.))
                        .size(px(5.))
                        .rounded_full()
                        .bg(if waiting { p.warn_fg } else { p.ink_2 }),
                )
            })
        });
        div()
            .flex_shrink_0()
            .p(px(2.))
            .rounded(self.rad())
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line)
            .child(div().relative().h(px(22.)).flex().child(pill).children(segments))
            .into_any_element()
    }
}

/// `sessions` is newest first.
pub(super) fn newest_on_side(sessions: &[Session], chat: bool) -> Option<usize> {
    sessions.iter().position(|s| s.chat == chat && !s.archived)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_opens_its_newest_session_that_is_not_archived() {
        let mut all: Vec<Session> =
            (0..4).map(|i| Session::new_blank(String::new(), String::new(), Vec::new(), i)).collect();
        all[1].chat = true;
        all[1].archived = true;
        assert_eq!(newest_on_side(&all, true), None);
        all[3].chat = true;
        assert_eq!(newest_on_side(&all, true), Some(3));
        assert_eq!(newest_on_side(&all, false), Some(0));
    }
}
