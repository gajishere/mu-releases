//! The changes review's "Last turn" scope, and comments on lines that go to the agent.

use super::review_view::ReviewController;
use gpui_kit::Rgba;
use super::*;
use crate::git::{HunkLine, HunkLineKind};
use crate::ui::review::{DiffViewMode, DiffVirtualRow};

/// More of the diff than this isn't quoted; the line numbers still say where it is.
const QUOTE_LINES: usize = 40;

/// The rows being commented on, as positions in the list of the shown file.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Pick {
    pub file: usize,
    pub content_hash: u64,
    pub mode: DiffViewMode,
    /// The old side of the split view.
    pub left: bool,
    pub anchor: usize,
    pub head: usize,
}

impl Pick {
    pub fn rows(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.min(self.head)..=self.anchor.max(self.head)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LineComment {
    pub path: String,
    /// Line numbers in the file as it is now, and in the version before for removed lines.
    pub new: Option<(u32, u32)>,
    pub old: Option<(u32, u32)>,
    pub code: String,
    pub note: String,
}

impl LineComment {
    /// Whether this comment is about `line`.
    pub fn covers(&self, line: &HunkLine) -> bool {
        let within = |range: Option<(u32, u32)>, n: Option<u32>| {
            range.zip(n).is_some_and(|((from, to), n)| (from..=to).contains(&n))
        };
        if line.kind == HunkLineKind::Removed { within(self.old, line.old_line) } else { within(self.new, line.new_line) }
    }

    pub fn place(&self) -> String {
        let lines = |(from, to): (u32, u32)| if from == to { format!("line {from}") } else { format!("lines {from}-{to}") };
        match (self.new, self.old) {
            (Some(new), _) => lines(new),
            (None, Some(old)) => format!("removed {}", lines(old)),
            (None, None) => String::new(),
        }
    }
}

pub(crate) fn row_line(row: &DiffVirtualRow, left: bool) -> Option<&HunkLine> {
    match row {
        DiffVirtualRow::UnifiedLine { line, .. } => Some(line),
        DiffVirtualRow::SplitLine { row, .. } => if left { row.left.as_ref() } else { row.right.as_ref() },
        _ => None,
    }
}

/// What a comment on `rows` refers to; `None` when they hold no code.
pub(crate) fn comment_on<'a>(path: &str, lines: impl Iterator<Item = &'a HunkLine>, note: &str) -> Option<LineComment> {
    let mut c = LineComment { path: path.into(), new: None, old: None, code: String::new(), note: note.trim().into() };
    let widen = |range: &mut Option<(u32, u32)>, n: Option<u32>| {
        if let Some(n) = n {
            *range = Some(range.map_or((n, n), |(from, to)| (from.min(n), to.max(n))));
        }
    };
    let mut count = 0;
    for line in lines {
        let mark = match line.kind {
            HunkLineKind::Removed => {
                widen(&mut c.old, line.old_line);
                '-'
            }
            kind => {
                widen(&mut c.new, line.new_line);
                if kind == HunkLineKind::Added { '+' } else { ' ' }
            }
        };
        if count < QUOTE_LINES {
            c.code.push(mark);
            c.code.push_str(&line.text);
            c.code.push('\n');
        }
        count += 1;
    }
    if count > QUOTE_LINES {
        c.code.push_str(&format!("({} more lines)\n", count - QUOTE_LINES));
    }
    (count > 0).then_some(c)
}

/// The unbroken runs of changed lines, as first and last position.
fn edits_in<'a>(lines: impl Iterator<Item = Option<&'a HunkLine>>) -> Vec<(usize, usize)> {
    let mut edits: Vec<(usize, usize)> = Vec::new();
    for (i, line) in lines.enumerate() {
        if line.is_some_and(|l| l.kind != HunkLineKind::Context) {
            match edits.last_mut() {
                Some(edit) if edit.1 + 1 == i => edit.1 = i,
                _ => edits.push((i, i)),
            }
        }
    }
    edits
}

/// The message with all comments of a review.
pub(crate) fn comments_message(comments: &[LineComment]) -> String {
    let mut out = String::from("I reviewed your changes. Please go through each comment:\n");
    for (i, c) in comments.iter().enumerate() {
        let mut fence = "```".to_string();
        while c.code.contains(&fence) {
            fence.push('`');
        }
        out.push_str(&format!("\n{}. `{}`, {}: {}\n{fence}diff\n{}{fence}\n", i + 1, c.path, c.place(), c.note, c.code));
    }
    out
}

/// The newest message that could change files, by the snapshot taken before it ran.
fn last_checkpoint(entries: &[FlightEntry]) -> Option<String> {
    entries.iter().rev().find_map(|e| match e {
        FlightEntry::Prompt { checkpoint, .. } => checkpoint.clone(),
        _ => None,
    })
}

impl ReviewController {
    pub(crate) fn shows_turn(&self) -> bool {
        self.turn.is_some()
    }
}

impl MuApp {
    /// Switches the review between everything uncommitted and what changed since the last message.
    pub(crate) fn show_turn_changes(&mut self, on: bool, cx: &mut Context<Self>) {
        self.review.pick = None;
        self.review.pending_discard = None;
        if !on {
            self.review.turn = None;
            self.review.reload();
            cx.notify();
            return;
        }
        let sess = self.active_session();
        let Some(checkpoint) = last_checkpoint(&sess.entries) else {
            self.status_notice = Some("No turn has worked on files in this session yet".into());
            cx.notify();
            return;
        };
        let (sid, dir) = (sess.id.clone(), PathBuf::from(&sess.working_dir));
        let rt = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            let res = rt.spawn_blocking(move || git::changes_since(&dir, &checkpoint)).await;
            let _ = weak.update(cx, |this, cx| {
                if this.active_session().id != sid || !this.review.is_open() {
                    return;
                }
                match res {
                    Ok(Ok(diffs)) => {
                        this.review.turn = Some(Arc::new(diffs));
                        this.review.pick = None;
                        this.review.reload();
                    }
                    Ok(Err(e)) => this.status_notice = Some(format!("Could not read the last turn's changes: {e}")),
                    Err(_) => this.status_notice = Some("Could not read the last turn's changes".into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts, or with `extend` stretches, the picked lines.
    pub(crate) fn pick_review_line(&mut self, row: usize, left: bool, mode: DiffViewMode, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.review.state.selected_file() else { return };
        let (file, content_hash, path) = (self.review.state.selected_file_idx, entry.content_hash, entry.display_label.clone());
        // What was written about lines that are no longer on screen belongs to those lines.
        if self.review.live_pick().is_none() {
            self.add_review_comment(window, cx);
        }
        let same = self.review.live_pick().filter(|p| extend && p.left == left && p.mode == mode);
        let anchor = same.map_or(row, |p| p.anchor);
        let pick = Pick { file, content_hash, mode, left, anchor, head: row };
        if self.review.pick != Some(pick) {
            let (rows, _) = self.review.shown_rows();
            let lines = pick.rows().filter_map(|i| row_line(rows.get(i)?, left));
            let Some(target) = comment_on(&path, lines, "") else { return };
            self.review.draft = Some((self.active_session().id.clone(), target));
            self.review.pick = Some(pick);
            self.review_note_input.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
        }
    }

    /// The same for a line of the diff drawer, found by its file's content hash.
    pub(crate) fn pick_drawer_line(&mut self, hash: u64, row: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fi) = self.diff_rows.file_with(hash) else { return };
        let Some(path) = self.drawer_path(fi) else { return };
        let before = self.review.drawer_pick.filter(|p| p.0 == hash && self.review_draft().is_some());
        let anchor = before.filter(|_| extend).map_or(row, |p| p.1);
        let pick = Some((hash, anchor, row));
        if before == pick {
            return;
        }
        let Some(file) = self.active_session().diffs.get(fi) else { return };
        let last = anchor.max(row).min(file.lines.len().saturating_sub(1));
        let lines: Vec<HunkLine> = git::number_diff_lines(&file.lines[..=last]).skip(anchor.min(row)).flatten().collect();
        let Some(target) = comment_on(&path, lines.iter(), "") else { return };
        // What was written about lines that are no longer picked belongs to those lines.
        if before.is_none() {
            self.add_review_comment(window, cx);
        }
        self.review.pick = None;
        self.review.draft = Some((self.active_session().id.clone(), target));
        self.review.drawer_pick = pick;
        self.review_note_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// "C": comments on the next edit without a comment, in the change that J and K are at.
    pub(crate) fn pick_active_hunk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, Some(mode)) = self.review.shown_rows() else { return };
        let hunk = self.review.state.active_hunk_idx;
        let Some(path) = self.review.state.selected_file().map(|f| f.display_label.clone()) else { return };
        // The new side first: a removal has nothing there.
        let sides: &[bool] = if mode == DiffViewMode::Split { &[false, true] } else { &[false] };
        let edits: Vec<(bool, (usize, usize))> = sides
            .iter()
            .flat_map(|&left| {
                let lines = rows.iter().map(|row| match row {
                    DiffVirtualRow::UnifiedLine { hunk_idx, .. } | DiffVirtualRow::SplitLine { hunk_idx, .. } if *hunk_idx == hunk => {
                        row_line(row, left)
                    }
                    _ => None,
                });
                edits_in(lines).into_iter().map(move |edit| (left, edit))
            })
            .collect();
        let done = self.review.comments.get(&self.active_session().id).map(Vec::as_slice).unwrap_or_default();
        let is_done = |left: bool, first: usize| {
            row_line(&rows[first], left).is_some_and(|l| done.iter().any(|c| c.path == path && c.covers(l)))
        };
        let next = edits.iter().find(|(left, (first, _))| !is_done(*left, *first)).or(edits.first());
        if let Some(&(left, (first, last))) = next {
            self.pick_review_line(first, left, mode, false, window, cx);
            self.pick_review_line(last, left, mode, true, window, cx);
        }
    }

    /// The lines being commented on in this session.
    pub(super) fn review_draft(&self) -> Option<&LineComment> {
        self.review.draft.as_ref().filter(|(sid, _)| *sid == self.active_session().id).map(|(_, c)| c)
    }

    /// Esc: leaves the text field first when something is written, then lets go of the lines.
    pub(crate) fn drop_review_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.review_draft().is_none() {
            return false;
        }
        let input = self.review_note_input.read(cx);
        if !input.value().trim().is_empty() && input.focus_handle(cx).is_focused(window) {
            self.leave_review_note(window, cx);
            self.status_notice = Some("Press Esc again to throw this comment away".into());
        } else {
            self.end_review_draft(window, cx);
        }
        cx.notify();
        true
    }

    fn leave_review_note(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(if self.review.is_open() { &self.review.focus_handle } else { &self.focus_handle }, cx);
    }

    fn end_review_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.review.pick = None;
        self.review.drawer_pick = None;
        self.review.draft = None;
        self.review_note_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.leave_review_note(window, cx);
        cx.notify();
    }

    /// Saves the comment being written, in the session and on the lines it was started for.
    pub(crate) fn add_review_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.review_note_input.read(cx).value().trim().to_string();
        if !note.is_empty() && let Some((sid, comment)) = self.review.draft.take() {
            self.review.comments.entry(sid).or_default().push(LineComment { note, ..comment });
            self.end_review_draft(window, cx);
        }
    }

    pub(crate) fn send_review_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A comment still being written goes along.
        self.add_review_comment(window, cx);
        let sid = self.active_session().id.clone();
        if self.has_dismissible_overlay_open() {
            return;
        }
        let Some(comments) = self.review.comments.remove(&sid).filter(|c| !c.is_empty()) else { return };
        let body = comments_message(&comments);
        self.close_changes_review(cx);
        self.sync_composer_to_active(window, cx);
        let draft = self.composer_input.read(cx).value().trim().to_string();
        let empty = draft.is_empty() && self.staged_images.is_empty() && self.staged_files.is_empty();
        let text = if draft.is_empty() { body } else { format!("{draft}\n\n{body}") };
        self.composer_input.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        if empty {
            self.submit_prompt(window, cx);
        } else {
            self.status_notice = Some("Your comments are under the message you were writing".into());
        }
        cx.notify();
    }

    /// Whether this session has comments to send, or one being written.
    pub(super) fn has_review_comments(&self) -> bool {
        self.review_draft().is_some() || self.review.comments.get(&self.active_session().id).is_some_and(|c| !c.is_empty())
    }

    pub(super) fn render_review_scope_switch(&self, p: &OledPalette, selected_ink: Rgba, cx: &mut Context<Self>) -> Div {
        let turn = self.review.shows_turn();
        let mut group = div()
            .flex_shrink_0()
            .h(px(26.))
            .p(px(2.))
            .rounded(crate::ui::palette::corner(6.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap(px(2.));
        for (on, id, label, hint) in [
            (false, "review-scope-all", "All changes", "Everything that isn't committed, in files git knows"),
            (true, "review-scope-turn", "Last turn", "Changed since your last message, new files included"),
        ] {
            let active = on == turn;
            group = group.child(
                crate::ui::a11y::a11y_tab(div().id(id), p.signal, label, active, !self.has_dismissible_overlay_open())
                    .flex_shrink_0()
                    .h_full()
                    .px(px(7.))
                    .rounded(crate::ui::palette::corner(4.))
                    .bg(if active { p.signal_soft } else { p.bg_2 })
                    .border_1()
                    .border_color(if active { p.signal } else { p.bg_2 })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(!active, |d| d.hover(|s| s.bg(p.hover)))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(hint).build(window, cx))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if on != this.review.shows_turn() {
                            this.show_turn_changes(on, cx);
                        }
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(crate::ui::theme::ts(11.))
                            .font_medium()
                            .text_color(if active { selected_ink } else { p.ink_2 })
                            .child(label),
                    ),
            );
        }
        group
    }

    /// Under the diff: the comments so far, and the one being written. Stacked in the `narrow` drawer.
    pub(super) fn render_review_comment_bar(&self, p: &OledPalette, narrow: bool, cx: &mut Context<Self>) -> Div {
        let p = *p;
        let rad = self.rad();
        let interactive = !self.has_dismissible_overlay_open();
        let picked = self.review_draft();
        let writing = picked.is_some() && !self.review_note_input.read(cx).value().trim().is_empty();
        let comments = self.review.comments.get(&self.active_session().id).map(Vec::as_slice).unwrap_or_default();
        let place = |c: &LineComment| {
            let name = c.path.rsplit(['/', '\\']).next().unwrap_or(&c.path);
            format!("{name}, {}", c.place())
        };
        let button = |id: &'static str, label: String, strong: bool| {
            crate::ui::a11y::a11y_button(div().id(id), p.signal, label.clone(), interactive)
                .flex_shrink_0()
                .h(px(28.))
                .px(px(10.))
                .rounded(rad)
                .bg(if strong { p.ui.accent } else { p.bg_2.into() })
            .map(crate::ui::theme::button)
                .border_1()
                .border_color(if strong { p.signal } else { p.line_strong })
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(|s| s.opacity(0.86))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(crate::ui::theme::ts(12.))
                        .font_medium()
                        .text_color(if strong { p.ui.accent_fg } else { p.ink_1 })
                        .child(label),
                )
        };
        let send = |n: usize| {
            button("review-send-comments", format!("Send {n} comment{} to agent", if n == 1 { "" } else { "s" }), true)
        };

        let list = div()
            .id("review-comments")
            .max_h(px(132.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(comments.iter().enumerate().map(|(i, c)| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py(px(3.))
                    .child(div().flex_shrink_0().max_w(px(if narrow { 130. } else { 260. })).truncate().text_size(crate::ui::theme::ts(11.)).text_color(p.ink_3).child(place(c)))
                    .child(div().flex_1().min_w_0().truncate().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_1).child(c.note.clone()))
                    .child(
                        crate::ui::a11y::a11y_button(
                            icon_button(("review-comment-x", i), &p, 22., false, crate::ui::palette::corner(5.)),
                            p.signal,
                            "Remove this comment",
                            interactive,
                        )
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let sid = this.active_session().id.clone();
                            if let Some(list) = this.review.comments.get_mut(&sid)
                                && i < list.len()
                            {
                                list.remove(i);
                                cx.notify();
                            }
                        }))
                        .child(svg().path("icons/close.svg").size(px(11.)).text_color(p.ink_3)),
                    )
            }));

        let send = (!comments.is_empty()).then(|| {
            send(comments.len() + usize::from(writing)).on_click(cx.listener(|this, _, window, cx| this.send_review_comments(window, cx)))
        });
        let last_row = match picked {
            Some(c) if narrow => div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().truncate().text_size(crate::ui::theme::ts(11.)).text_color(p.ink_2).child(place(c)))
                .child(Input::new(&self.review_note_input))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap_1p5()
                        .child(
                            button("review-add-comment", "Add comment".into(), false)
                                .on_click(cx.listener(|this, _, window, cx| this.add_review_comment(window, cx))),
                        )
                        .children(send),
                ),
            None if narrow => div().flex().justify_end().children(send),
            Some(c) => div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_shrink_0().max_w(px(220.)).truncate().text_size(crate::ui::theme::ts(11.)).text_color(p.ink_2).child(place(c)))
                .child(div().flex_1().min_w_0().child(Input::new(&self.review_note_input)))
                .child(
                    button("review-add-comment", "Add comment".into(), false)
                        .on_click(cx.listener(|this, _, window, cx| this.add_review_comment(window, cx))),
                )
                .children(send),
            None => div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .min_h(px(28.))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(crate::ui::theme::ts(11.5))
                        .text_color(p.ink_3)
                        .child(div().min_w_0().truncate().child("Click a line to comment on it, drag over several, or press"))
                        .child(crate::ui::primitives::kbd_chip(&p, "C")),
                )
                .children(send),
        };

        div()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .bg(p.bg_1)
            .border_t_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap_1()
            .when(!comments.is_empty(), |d| d.child(list))
            .child(last_row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: HunkLineKind, old: u32, new: u32, text: &str) -> HunkLine {
        HunkLine {
            old_line: (kind != HunkLineKind::Added).then_some(old),
            new_line: (kind != HunkLineKind::Removed).then_some(new),
            kind,
            text: text.into(),
        }
    }

    #[test]
    fn a_comment_says_where_it_is_and_quotes_the_lines() {
        use HunkLineKind::*;
        let rows = [line(Context, 7, 7, "fn a() {"), line(Removed, 8, 0, "    old();"), line(Added, 0, 8, "    new(\"```\");")];
        let c = comment_on("src/a.rs", rows.iter(), " Keep the old call ").unwrap();
        assert_eq!((c.new, c.old), (Some((7, 8)), Some((8, 8))));
        assert!(c.covers(&rows[1]) && c.covers(&rows[2]));
        assert!(!c.covers(&line(Added, 0, 9, "")) && !c.covers(&line(Removed, 9, 0, "")));
        assert_eq!(
            comments_message(&[c]),
            "I reviewed your changes. Please go through each comment:\n\n1. `src/a.rs`, lines 7-8: Keep the old call\n````diff\n fn a() {\n-    old();\n+    new(\"```\");\n````\n"
        );
        assert_eq!(edits_in([Some(&rows[1]), Some(&rows[2]), Some(&rows[0]), None, Some(&rows[2])].into_iter()), [(0, 1), (4, 4)]);
        let gone = comment_on("src/a.rs", rows[1..2].iter(), "why?").unwrap();
        assert_eq!(gone.place(), "removed line 8");
        assert_eq!(comment_on("src/a.rs", [].iter(), "x"), None);
        let many: Vec<_> = (1..=50).map(|n| line(Added, 0, n, "x")).collect();
        assert!(comment_on("a", many.iter(), "x").unwrap().code.ends_with("+x\n(10 more lines)\n"));
    }
}
