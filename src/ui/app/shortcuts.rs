//! Everyday keyboard shortcuts: session switching, stop, zoom, find, and the shortcuts overlay.
//! `SHORTCUTS` is the single list shown by Settings -> Keys & Config and the overlay.

use super::*;
use crate::config::FontScale;

gpui_kit::actions!(
    mu,
    [
        NewSession,
        NewChat,
        StopRun,
        NextSession,
        PrevSession,
        NextWaiting,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        FindInChat,
        FocusChatBox,
        ShowShortcuts,
    ]
);

/// Ctrl+1..9: jump to the Nth visible session (1-based).
#[derive(Clone, PartialEq, gpui_kit::Action)]
#[action(namespace = mu, no_json)]
pub struct JumpToSession(pub usize);

pub const SHORTCUTS: [(&str, &str); 32] = [
    ("Command Palette", "Ctrl K"),
    ("New session", "Ctrl N"),
    ("New chat", "Ctrl Shift N"),
    ("Next session", "Ctrl Tab"),
    ("Previous session", "Ctrl Shift Tab"),
    ("Jump to session 1-9", "Ctrl 1-9"),
    ("Jump to a session waiting for you", "Ctrl Shift J"),
    ("Stop active run", "Ctrl ."),
    ("Stop active run (empty composer)", "Esc"),
    ("Type in the message box", "Ctrl L"),
    ("Find in chat", "Ctrl F"),
    ("Zoom in", "Ctrl ="),
    ("Zoom out", "Ctrl -"),
    ("Reset zoom", "Ctrl 0"),
    ("Keyboard shortcuts", "Ctrl /"),
    ("Toggle Sessions rail", "Ctrl B"),
    ("Toggle Inspector", "Ctrl I"),
    ("Toggle Focus mode", "Ctrl Shift F"),
    ("Toggle Diff lens", "Ctrl D"),
    ("Toggle Live Browser/Desktop", "Ctrl Shift L"),
    ("Toggle File Explorer", "Ctrl E"),
    ("Voice-to-Prompt Dictation", "Ctrl Shift M"),
    ("Toggle Terminal", "Ctrl J"),
    ("Paste Clipboard Image / Text", "Ctrl V"),
    ("Paste image only", "Ctrl Shift V"),
    ("Open Settings", "Ctrl ,"),
    ("Close overlays", "Esc"),
    ("Theme Studio: undo, redo", "Ctrl Z, Ctrl Y"),
    ("Theme Studio: compare with before", "Hold F4"),
    ("Theme Studio: apply", "Ctrl Enter"),
    ("Theme Studio: save as a new theme", "Ctrl Shift S"),
    ("Theme Studio: reset what is selected", "Ctrl Shift Backspace"),
];

pub fn bindings() -> Vec<gpui_kit::KeyBinding> {
    use gpui_kit::KeyBinding as K;
    let mut b = vec![
        K::new("ctrl-n", NewSession, None),
        K::new("ctrl-shift-n", NewChat, None),
        K::new("ctrl-.", StopRun, None),
        K::new("ctrl-tab", NextSession, None),
        K::new("ctrl-shift-tab", PrevSession, None),
        K::new("ctrl-shift-j", NextWaiting, None),
        K::new("ctrl-=", ZoomIn, None),
        K::new("ctrl--", ZoomOut, None),
        K::new("ctrl-0", ZoomReset, None),
        K::new("ctrl-l", FocusChatBox, None),
        K::new("ctrl-f", FindInChat, None),
        K::new("ctrl-/", ShowShortcuts, None),
    ];
    for (n, key) in ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9"]
        .into_iter()
        .enumerate()
    {
        b.push(K::new(key, JumpToSession(n + 1), None));
    }
    b
}

/// Next/previous entry of `order` relative to `current`, wrapping. A `current` outside
/// `order` (e.g. the empty-state draft) goes to the first (forward) or last (backward).
pub fn cycle_in_order(order: &[usize], current: usize, forward: bool) -> Option<usize> {
    if order.is_empty() {
        return None;
    }
    let pos = order.iter().position(|&i| i == current);
    let next = match (pos, forward) {
        (Some(p), true) => (p + 1) % order.len(),
        (Some(p), false) => (p + order.len() - 1) % order.len(),
        (None, true) => 0,
        (None, false) => order.len() - 1,
    };
    Some(order[next])
}

/// The first of `waiting` (ascending) after `current`, wrapping; never `current` itself.
pub fn next_waiting(waiting: &[usize], current: usize) -> Option<usize> {
    let after = waiting.iter().find(|&&i| i > current);
    after.or_else(|| waiting.iter().find(|&&i| i < current)).copied()
}

/// One zoom step through `FontScale::all()`, clamped at both ends.
pub fn step_font_scale(cur: FontScale, up: bool) -> FontScale {
    let all = FontScale::all();
    let i = all.iter().position(|s| *s == cur).unwrap_or(1);
    let j = if up { (i + 1).min(all.len() - 1) } else { i.saturating_sub(1) };
    all[j]
}

impl MuApp {
    /// The rows of the sidebar, top to bottom: only the open side of the Chat / Code switch and the
    /// picked project.
    pub(super) fn session_order(&self) -> Vec<usize> {
        self.rail_sections(SessionFilter::All, "").iter().flat_map(|(_, _, rows)| rows.iter().filter(|r| !r.folded_away).map(|r| r.idx)).collect()
    }

    /// Ctrl+L: back to the chat, ready to type.
    pub(super) fn focus_chat_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_changes_review(cx);
        if self.has_modal_overlay_open() {
            return;
        }
        if self.research_is_open() {
            self.close_research(cx);
        }
        self.composer_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub(super) fn cycle_session(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        let order = self.session_order();
        if let Some(i) = cycle_in_order(&order, self.active_session_idx, forward) {
            self.select_session(i, cx);
        }
    }

    /// Opens the next session that needs an approval or an answer, in either side of the
    /// Chat / Code switch and whatever project is picked.
    pub(super) fn jump_to_waiting(&mut self, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        let waiting: Vec<usize> = (0..self.sessions.len())
            .filter(|&i| {
                let s = &self.sessions[i];
                s.pending_approval.is_some() || self.pending_questions.contains_key(&s.id)
            })
            .collect();
        match next_waiting(&waiting, self.active_session_idx) {
            Some(i) => self.select_session(i, cx),
            None => {
                self.status_notice = Some(
                    if waiting.is_empty() { "No session is waiting for you" } else { "Only this session is waiting for you" }.into(),
                );
                cx.notify();
            }
        }
    }

    pub(super) fn jump_to_session(&mut self, n: usize, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() || n == 0 {
            return;
        }
        if let Some(&i) = self.session_order().get(n - 1) {
            self.select_session(i, cx);
        }
    }

    pub(super) fn zoom(&mut self, to: Option<bool>, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        let cur = self.config.appearance.font_scale;
        let next = match to {
            Some(up) => step_font_scale(cur, up),
            None => FontScale::Default,
        };
        if next != cur {
            self.config.appearance.font_scale = next;
            let _ = self.save_config();
            self.status_notice = Some(format!("Text size: {}", next.label()));
            cx.notify();
        }
    }

    pub(super) fn stop_run_shortcut(&mut self, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        self.stop_active_run(cx);
    }

    /// Esc stops the run only when it has nothing else to dismiss and the composer is empty.
    pub(super) fn esc_should_stop_run(&self, cx: &Context<Self>) -> bool {
        let busy = self.active_runs.contains_key(&self.active_session().id);
        busy && !self.has_dismissible_overlay_open()
            && !self.has_modal_overlay_open()
            && !self.research_is_open()
            && !self.shortcuts_open
            && !self.find.open
            && !self.suggestions.is_open()
            && !self.is_dragging_pane_divider()
            && !self.layout.is_focus_mode()
            && self.layout.compact_overlay.is_none()
            && self.renaming_session.is_none()
            && self.confirm_revert.is_none()
            && self.confirm_delete_session.is_none()
            && self.confirm_discard.is_none()
            && self.confirm_apply_wt.is_none()
            && !self.confirm_codex_fast
            && self.composer_input.read(cx).value().is_empty()
    }

    pub(super) fn open_shortcuts(&mut self, cx: &mut Context<Self>) {
        if self.has_modal_overlay_open() {
            return;
        }
        self.shortcuts_open = true;
        cx.notify();
    }

    pub(super) fn render_shortcuts_overlay(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Dialogs);
        let vis = self.shortcuts_overlay.last_visuals();
        if !vis.visible {
            return None;
        }
        let p = self.palette();
        let mut dim_bg = p.backdrop;
        dim_bg.a *= vis.backdrop_opacity_scale;

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(crate::ui::theme::ts(14.))
                    .font_semibold()
                    .text_color(p.ink_1)
                    .child("Keyboard shortcuts"),
            )
            .child(div().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_3).child("Esc"));

        let list = div()
            .id("shortcuts-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(SHORTCUTS.iter().map(|(label, key)| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .py_1()
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(12.))
                            .text_color(p.ink_2)
                            .child(*label),
                    )
                    .child(crate::ui::primitives::kbd_chip(&p, *key))
            }));

        let overlay = div()
            .id("shortcuts-backdrop")
            .absolute()
            .inset_0()
            .bg(dim_bg)
            .flex()
            .items_center()
            .justify_center()
            .when(vis.interactive, |d| {
                d.occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_overlays_with_window(window, cx);
                    }),
                )
            })
            .child(
                div()
                    .id("shortcuts-card")
                    .relative()
                    .top(px(vis.slide_y_px))
                    .opacity(vis.opacity)
                    .w(px(420.))
                    .max_h(px(560.))
                    .p_5()
                    .rounded(crate::ui::palette::corner(12.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line_strong)
                    .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Dialogs))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(vis.interactive, |d| {
                        d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(header)
                    .child(list),
            );
        Some(overlay.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_with_wrap() {
        let order = [3, 0, 2];
        assert_eq!(cycle_in_order(&order, 3, true), Some(0));
        assert_eq!(cycle_in_order(&order, 2, true), Some(3));
        assert_eq!(cycle_in_order(&order, 3, false), Some(2));
        assert_eq!(cycle_in_order(&order, 0, false), Some(3));
        assert_eq!(cycle_in_order(&order, 9, true), Some(3));
        assert_eq!(cycle_in_order(&order, 9, false), Some(2));
        assert_eq!(cycle_in_order(&[], 0, true), None);
    }

    #[test]
    fn jumps_to_every_waiting_session_in_turn() {
        assert_eq!(next_waiting(&[1, 4], 0), Some(1));
        assert_eq!(next_waiting(&[1, 4], 1), Some(4));
        assert_eq!(next_waiting(&[1, 4], 4), Some(1));
        assert_eq!(next_waiting(&[4], 4), None);
        assert_eq!(next_waiting(&[], 0), None);
    }

    #[test]
    fn zoom_steps_clamp() {
        assert_eq!(step_font_scale(FontScale::Default, true), FontScale::Comfortable);
        assert_eq!(step_font_scale(FontScale::Comfortable, true), FontScale::Comfortable);
        assert_eq!(step_font_scale(FontScale::Default, false), FontScale::Compact);
        assert_eq!(step_font_scale(FontScale::Compact, false), FontScale::Compact);
    }
}
