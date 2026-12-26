//! Ctrl+F find bar for the active chat: matches whole transcript entries (prompts, agent text,
//! tool summaries, notes), scrolls to the entry with the rail-search reveal, and marks it.

use super::*;
use crate::model::FlightEntry;
use crate::ui::session_tools::find_ci;

pub struct FindState {
    pub open: bool,
    pub input: Entity<InputState>,
    pub query: String,
    /// Session the `matches` were computed for.
    pub sid: String,
    /// Indices into the session's entries, ascending.
    pub matches: Vec<usize>,
    pub active: usize,
    /// Set by a find jump so `sync_flight_window` re-anchors even when the entry is in view.
    pub force_reveal: bool,
}

impl FindState {
    pub fn new(window: &mut Window, cx: &mut Context<MuApp>) -> Self {
        Self {
            open: false,
            input: cx.new(|cx| InputState::new(window, cx).placeholder("Find in chat")),
            query: String::new(),
            sid: String::new(),
            matches: Vec::new(),
            active: 0,
            force_reveal: false,
        }
    }

    /// Entry index of the current match, only while the bar is open.
    pub fn active_entry(&self) -> Option<usize> {
        if self.open { self.matches.get(self.active).copied() } else { None }
    }
}

fn entry_matches(e: &FlightEntry, q: &str) -> bool {
    match e {
        FlightEntry::Prompt { text, .. } => find_ci(text, q).is_some(),
        FlightEntry::SystemNote { text, .. } => find_ci(text, q).is_some(),
        FlightEntry::AgentTurn { body, tools, .. } => {
            find_ci(body, q).is_some()
                || tools
                    .iter()
                    .any(|t| find_ci(&t.verb, q).is_some() || find_ci(&t.target, q).is_some())
        }
    }
}

pub fn find_matches(entries: &[FlightEntry], q: &str) -> Vec<usize> {
    if q.is_empty() {
        return Vec::new();
    }
    (0..entries.len()).filter(|&i| entry_matches(&entries[i], q)).collect()
}

/// Next/previous match position, wrapping.
pub fn step(active: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        0
    } else if forward {
        (active + 1) % len
    } else {
        (active + len - 1) % len
    }
}

impl MuApp {
    fn recompute_find(&mut self) {
        let sess = self.active_session();
        let m = find_matches(&sess.entries, &self.find.query);
        self.find.sid = sess.id.clone();
        self.find.matches = m;
        if self.find.active >= self.find.matches.len() {
            self.find.active = 0;
        }
    }

    /// Called from render: keep matches in step with the session being shown.
    pub(super) fn sync_find_with_session(&mut self) {
        if self.find.open && self.find.sid != self.active_session().id {
            self.find.active = 0;
            self.recompute_find();
        }
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        // The search covers the chat, so go back to it first.
        if self.research_is_open() {
            self.close_research(cx);
        }
        self.find.open = true;
        self.find.input.update(cx, |s, cx| s.focus(window, cx));
        self.recompute_find();
        cx.notify();
    }

    /// Closes the bar and returns focus to the composer. False when it was not open.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.find.open {
            return false;
        }
        self.find.open = false;
        self.composer_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
        true
    }

    fn reveal_find_match(&mut self, cx: &mut Context<Self>) {
        if let Some(&e) = self.find.matches.get(self.find.active) {
            self.pending_scroll_bottom = false;
            self.pending_reveal = Some((self.find.sid.clone(), e));
            self.find.force_reveal = true;
        }
        cx.notify();
    }

    pub(super) fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.recompute_find();
        self.find.active = step(self.find.active, self.find.matches.len(), forward);
        self.reveal_find_match(cx);
    }

    pub(super) fn on_find_event(&mut self, ev: &InputEvent, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Change => {
                self.find.query = self.find.input.read(cx).value().to_string();
                self.find.active = 0;
                self.recompute_find();
                self.reveal_find_match(cx);
            }
            InputEvent::PressEnter { shift, .. } => self.find_step(!*shift, cx),
            _ => {}
        }
    }

    pub(super) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Menus);
        if !self.find.open {
            return None;
        }
        let p = self.palette();
        let total = self.find.matches.len();
        let count = if self.find.query.is_empty() {
            String::new()
        } else if total == 0 {
            "No results".to_string()
        } else {
            format!("{} of {}", self.find.active + 1, total)
        };
        let nav = |id: &'static str, label: &'static str, fwd: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px(px(7.))
                .py(px(2.))
                .rounded(crate::ui::palette::corner(4.))
                .cursor_pointer()
                .text_size(crate::ui::theme::ts(12.))
                .text_color(p.ink_2)
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| this.find_step(fwd, cx)))
                .child(label)
        };
        Some(
            div()
                .id("find-bar")
                .w_full()
                .flex_shrink_0()
                .px(px(24.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap_2()
                .bg(p.bg_1)
                .border_b_1()
                .border_color(p.line)
                .child(div().flex_1().min_w_0().child(Input::new(&self.find.input).small()))
                .child(
                    div()
                        .min_w(px(64.))
                        .text_size(crate::ui::theme::ts(11.))
                        .text_color(p.ink_3)
                        .child(count),
                )
                .child(nav("find-prev", "\u{2191}", false, cx))
                .child(nav("find-next", "\u{2193}", true, cx))
                .child(
                    div()
                        .id("find-close")
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(crate::ui::palette::corner(4.))
                        .cursor_pointer()
                        .text_size(crate::ui::theme::ts(11.))
                        .text_color(p.ink_3)
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_find(window, cx);
                        }))
                        .child("Esc"),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(t: &str) -> FlightEntry {
        FlightEntry::Prompt {
            id: String::new(),
            text: t.into(),
            timestamp: chrono::Local::now(),
            checkpoint: None,
            badge: None,
        }
    }

    #[test]
    fn matches_case_insensitive_in_order() {
        let e = vec![
            prompt("Hello World"),
            FlightEntry::SystemNote { text: "nothing".into(), is_error: false },
            prompt("say HELLO again"),
        ];
        assert_eq!(find_matches(&e, "hello"), vec![0, 2]);
        assert!(find_matches(&e, "").is_empty());
        assert!(find_matches(&e, "zzz").is_empty());
    }

    #[test]
    fn step_wraps() {
        assert_eq!(step(0, 3, true), 1);
        assert_eq!(step(2, 3, true), 0);
        assert_eq!(step(0, 3, false), 2);
        assert_eq!(step(0, 0, true), 0);
    }
}
