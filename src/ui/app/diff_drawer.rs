//! The changed files in the diff drawer: only the rows on screen are built.
//!
//! Long lines wrap, so rows differ in height. The scroll area keeps the full height of all rows
//! (scrollbar and position stay exact) and the visible ones are laid out inside it.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::{
    AnyElement, AvailableSpace, Context, ElementId, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled, TextRun, TextStyle, Window, canvas,
    component::{StyledExt as _, scroll::ScrollableElement as _, tooltip::Tooltip},
    container_query, div, point, prelude::FluentBuilder as _, px, rems, size,
};

use super::MuApp;
use super::review_comments::LineComment;
use super::review_view::diffs_quick_sig;
use crate::git;
use crate::model::{DiffLineKind, FileDiff};
use crate::ui::review::diff_content_hash;

/// Lines shown of each file; the rest is in the Changes view.
const MAX_LINES: usize = 120;
const LINE_TEXT: Pixels = px(11.);

/// Heights of the parts, in device pixels: layout snaps every part to them.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Metrics {
    header: u64,
    line: u64,
    /// Between the rows of a file.
    row_gap: u64,
    file_gap: u64,
}

struct FileRows {
    hash: u64,
    /// Text rows of lines `0..=i`, wrapped.
    wrapped: Vec<u32>,
}

impl FileRows {
    /// Top of row `row`: 0 is the header, `n` is line `n - 1`.
    fn row_top(&self, row: usize, m: &Metrics) -> u64 {
        match row {
            0 => 0,
            1 => m.header + m.row_gap,
            _ => {
                m.header + m.row_gap * row as u64 + u64::from(self.wrapped[row - 2]) * m.line
            }
        }
    }

    fn row_count(&self) -> usize {
        self.wrapped.len() + 1
    }

    fn height(&self, m: &Metrics) -> u64 {
        self.row_top(self.row_count(), m) - m.row_gap
    }
}

/// Where every row of the drawer is.
#[derive(Default)]
pub(super) struct DiffRows {
    diffs_sig: u64,
    text: Option<(TextStyle, Pixels, Pixels, f32)>,
    metrics: Metrics,
    files: Vec<FileRows>,
    /// Top of each file.
    tops: Vec<u64>,
    height: u64,
}

impl DiffRows {
    fn place(&mut self, metrics: Metrics) {
        self.metrics = metrics;
        self.tops.clear();
        self.height = 0;
        for f in &self.files {
            self.tops.push(self.height);
            self.height += f.height(&metrics) + metrics.file_gap;
        }
        self.height = self.height.saturating_sub(metrics.file_gap);
    }

    fn row_top(&self, file: usize, row: usize) -> u64 {
        self.tops[file] + self.files[file].row_top(row, &self.metrics)
    }

    pub(super) fn file_with(&self, hash: u64) -> Option<usize> {
        self.files.iter().position(|f| f.hash == hash)
    }

    /// The rows that touch `top..bottom`, as `(file, rows)`.
    fn visible(&self, top: f64, bottom: f64) -> Vec<(usize, Range<usize>)> {
        let m = &self.metrics;
        // Everything ending above `top` is skipped, so the last file starting above it may stay.
        let first = self.tops.partition_point(|t| (*t as f64) <= top).saturating_sub(1);
        let mut out = Vec::new();
        for (file, rows) in self.files.iter().enumerate().skip(first) {
            let file_top = self.tops[file] as f64;
            if file_top >= bottom {
                break;
            }
            let from = partition(0..rows.row_count(), |r| {
                file_top + (rows.row_top(r + 1, m) - m.row_gap) as f64 <= top
            });
            let to = partition(from..rows.row_count(), |r| {
                file_top + (rows.row_top(r, m) as f64) < bottom
            });
            if from < to {
                out.push((file, from..to));
            }
        }
        out
    }
}

/// First index in `range` for which `before` is false.
fn partition(range: Range<usize>, before: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (range.start, range.end);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if before(mid) { lo = mid + 1 } else { hi = mid }
    }
    lo
}

/// Counts the text rows a line wraps to, exactly as the text element does.
struct LineWraps {
    style: TextStyle,
    width: Pixels,
    ascii: [Pixels; 128],
}

impl LineWraps {
    fn new(style: TextStyle, width: Pixels, window: &Window) -> Self {
        let text = window.text_system();
        let font = text.resolve_font(&style.font());
        let ascii = std::array::from_fn(|c| match c {
            0x20..0x7f => text.layout_width(font, LINE_TEXT, c as u8 as char),
            _ => Pixels::MAX, // shape it
        });
        Self { style, width, ascii }
    }

    fn rows(&self, line: &str, window: &Window) -> u32 {
        // Most lines are far from the edge; the slack covers kerning.
        let limit = self.width * 0.95;
        let mut w = px(0.);
        if line.bytes().all(|b| {
            w += self.ascii.get(b as usize).copied().unwrap_or(Pixels::MAX);
            w <= limit
        }) {
            return 1;
        }
        let run: TextRun = self.style.to_run(line.len());
        window
            .text_system()
            .shape_text(line.to_string().into(), LINE_TEXT, &[run], Some(self.width), None)
            .map_or(0, |lines| lines.iter().map(|l| l.wrap_boundaries().len() as u32 + 1).sum())
    }
}

impl MuApp {
    /// The scrolling list of changed files.
    pub(super) fn render_diff_drawer_files(
        &self,
        content_needed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Review);
        let entity = cx.entity();
        // The width decides how lines wrap, so the rows are made once the area has its size.
        container_query(move |area, window, cx| {
            entity.update(cx, |this, cx| {
                let p = this.palette();
                let empty = !content_needed || this.active_session().diffs.is_empty();
                let content = if empty {
                    div()
                        .text_size(crate::ui::theme::ts(12.))
                        .text_color(p.ink_3)
                        .child("Working tree clean. No staged or unstaged git changes detected.")
                        .into_any_element()
                } else {
                    let pad = window.pixel_snap(rems(0.75).to_pixels(window.rem_size()));
                    this.sync_diff_rows((area.width - pad * 2.).max(px(0.)), window, cx);
                    let height = px((this.diff_rows.height as f64 / window.scale_factor() as f64) as f32);
                    let entity = cx.entity();
                    canvas(
                        move |bounds, window, cx| {
                            let mask = window.content_mask().bounds;
                            let scale = window.scale_factor() as f64;
                            let at = |y: Pixels| f64::from(f32::from(y - bounds.top())) * scale;
                            let (top, bottom) = (at(mask.top()), at(mask.bottom()));
                            let (mut el, y) = entity.update(cx, |this, cx| {
                                let shown = this.diff_rows.visible(top, bottom);
                                let (file, rows) = shown.first()?.clone();
                                let y = this.diff_rows.row_top(file, rows.start) as f64 / scale;
                                Some((this.render_diff_rows(shown, cx), px(y as f32)))
                            })?;
                            let width = AvailableSpace::Definite(bounds.size.width);
                            el.layout_as_root(size(width, AvailableSpace::MinContent), window, cx);
                            el.prepaint_at(bounds.origin + point(px(0.), y), window, cx);
                            Some(el)
                        },
                        |_, el: Option<AnyElement>, window, cx| {
                            if let Some(mut el) = el {
                                el.paint(window, cx);
                            }
                        },
                    )
                    .w_full()
                    .h(height)
                    .flex_shrink_0()
                    .into_any_element()
                };
                div()
                    .id("diff-scroll")
                    .size_full()
                    .overflow_y_scrollbar()
                    .p_3()
                    .bg(p.bg_0)
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(content)
            })
        })
        .flex_1()
    }

    /// Brings `diff_rows` up to date with the diffs, the width and the text style.
    fn sync_diff_rows(&mut self, width: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let sess = self.active_session();
        let diffs_sig = diffs_quick_sig(&sess.id, &sess.diffs, None);
        let style = window.text_style();
        let (rem, scale) = (window.rem_size(), window.scale_factor());
        let text = (style.clone(), width, rem, scale);
        let same_text = self.diff_rows.text.as_ref() == Some(&text);
        if same_text && self.diff_rows.diffs_sig == diffs_sig {
            return;
        }
        // Files an agent did not touch keep their rows.
        let mut old: HashMap<u64, Vec<u32>> = if same_text {
            self.diff_rows.files.drain(..).map(|f| (f.hash, f.wrapped)).collect()
        } else {
            HashMap::new()
        };
        let snap = |v: Pixels| window.pixel_snap(v);
        let inset = snap(rems(0.25).to_pixels(rem));
        let wraps = LineWraps::new(style.clone(), (width - inset * 2.).max(px(0.)), window);
        let files = self
            .active_session()
            .diffs
            .iter()
            .map(|file| {
                let hash = diff_content_hash(file);
                let wrapped = old.remove(&hash).unwrap_or_else(|| {
                    let mut sum = 0;
                    let lines = file.lines.iter().take(MAX_LINES);
                    lines.map(|l| { sum += wraps.rows(&l.text, window); sum }).collect()
                });
                FileRows { hash, wrapped }
            })
            .collect();
        let device = |v: Pixels| (f32::from(v) * scale).round() as u64;
        let line = style.line_height.to_pixels(LINE_TEXT.into(), rem);
        let mut metrics = Metrics {
            header: 0,
            line: device(snap(line)),
            row_gap: device(inset),
            file_gap: device(snap(rems(1.).to_pixels(rem))),
        };
        self.diff_rows.files = files;
        self.diff_rows.diffs_sig = diffs_sig;
        self.diff_rows.text = Some(text);
        // Headers are one line of text and two buttons: all are as tall as the first.
        let space = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        let header = self.render_diff_file_header(0, cx).layout_as_root(space, window, cx);
        metrics.header = device(header.height);
        self.diff_rows.place(metrics);
    }

    fn render_diff_rows(
        &self,
        shown: Vec<(usize, Range<usize>)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Review);
        let p = self.palette();
        let sess = self.active_session();
        let diffs = &sess.diffs;
        let comments = self.review.comments.get(&sess.id).map(Vec::as_slice).unwrap_or_default();
        let pick = self.review.drawer_pick.filter(|_| self.review_draft().is_some());
        let interactive = !self.has_modal_overlay_open();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_4()
            .children(shown.into_iter().filter_map(|(fi, rows)| {
                let file: &FileDiff = diffs.get(fi)?;
                let lines = rows.start.max(1) - 1..rows.end - 1;
                let hash = self.diff_rows.files.get(fi)?.hash;
                let path = self.drawer_path(fi)?;
                let on_file: Vec<&LineComment> = comments.iter().filter(|c| c.path == path).collect();
                let commented: Vec<bool> = if on_file.is_empty() {
                    Vec::new()
                } else {
                    git::number_diff_lines(&file.lines[..lines.end.min(file.lines.len())])
                        .map(|l| l.is_some_and(|l| on_file.iter().any(|c| c.covers(&l))))
                        .collect()
                };
                let first = lines.start;
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .when(rows.start == 0, |d| d.child(self.render_diff_file_header(fi, cx)))
                        .children(file.lines.get(lines).unwrap_or_default().iter().enumerate().map(|(i, dl)| {
                            let row = first + i;
                            let picked = pick.is_some_and(|(h, a, b)| h == hash && (a.min(b)..=a.max(b)).contains(&row));
                            let marked = picked || commented.get(row) == Some(&true);
                            let (bg, fg) = match dl.kind {
                                DiffLineKind::Header => (p.bg_0, p.ink_3),
                                DiffLineKind::Added => (p.diff_add_bg, p.diff_add_fg),
                                DiffLineKind::Removed => (p.diff_del_bg, p.diff_del_fg),
                                DiffLineKind::Context => (p.bg_0, p.ink_2),
                            };
                            div()
                                .px_1()
                                .bg(bg)
                                .text_size(LINE_TEXT)
                                .text_color(fg)
                                .relative()
                                // Over the red or green, so that stays readable.
                                .when(picked, |d| d.child(div().absolute().inset_0().bg(Rgba { a: 0.16, ..p.signal })))
                                .when(marked, |d| {
                                    let color = if picked { p.signal } else { p.ink_3 };
                                    d.child(div().absolute().left_0().top_0().h_full().w(px(2.)).bg(color))
                                })
                                .when(interactive && dl.kind != DiffLineKind::Header, |d| {
                                    d.cursor_pointer()
                                        .when(!picked, |d| d.hover(|s| s.bg(p.hover)))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                window.prevent_default();
                                                this.pick_drawer_line(hash, row, ev.modifiers.shift, window, cx);
                                            }),
                                        )
                                        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
                                            if ev.pressed_button == Some(MouseButton::Left)
                                                && this.review.drawer_pick.is_some_and(|p| p.0 == hash)
                                            {
                                                this.pick_drawer_line(hash, row, true, window, cx);
                                            }
                                        }))
                                })
                                .child(dl.text.clone())
                        })),
                )
            }))
            .into_any_element()
    }

    /// What a file is called in its header and in comments.
    pub(super) fn drawer_path(&self, fi: usize) -> Option<String> {
        let file = self.active_session().diffs.get(fi)?;
        Some(self.file_diff_meta_for_active(fi).map_or_else(|| file.path.clone(), |m| m.display_label.clone()))
    }

    /// Path, counts and the Stage / Discard buttons of one file. A click acts on the file that was
    /// drawn: the button keeps its path and content hash, never its place in the list.
    fn render_diff_file_header(&self, fi: usize, cx: &mut Context<Self>) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Review);
        let p = self.palette();
        let file: &FileDiff = &self.active_session().diffs[fi];
        let target =
            self.diff_rows.files.get(fi).and_then(|rows| self.file_action_target(fi, rows.hash));
        let meta = self.file_diff_meta_for_active(fi);
        let display_label = self.drawer_path(fi).unwrap_or_default();
        let is_confirming_discard = target
            .as_ref()
            .is_some_and(|t| self.is_discard_armed(t));
        let stage_disabled_reason = match (&target, meta) {
            (Some(t), _) => t.status.stage_disabled_reason(),
            (None, Some(m)) => m
                .stage_disabled_reason()
                .or_else(|| Some("Cannot stage without verified git path".into())),
            (None, None) => Some("Cannot stage without verified git path".into()),
        };
        let discard_disabled_reason = match (&target, meta) {
            (Some(t), _) => t.status.discard_disabled_reason(),
            (None, Some(m)) => m
                .discard_disabled_reason()
                .or_else(|| Some("Cannot discard without verified git path".into())),
            (None, None) => Some("Cannot discard without verified git path".into()),
        };

        let stage_btn = if let Some(reason) = stage_disabled_reason {
            div()
                .id(ElementId::Name(SharedString::from(format!("stage-f-{fi}"))))
                .px(px(5.))
                .py(px(1.))
                .rounded(crate::ui::palette::corner(4.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .opacity(0.45)
                .tooltip(move |window, cx| {
                    Tooltip::new(reason.clone()).build(window, cx)
                })
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(10.))
                        .text_color(p.ink_3)
                        .child("Stage"),
                )
        } else if let Some(t) = target.clone() {
            div()
                .id(ElementId::Name(SharedString::from(format!("stage-f-{fi}"))))
                .px(px(5.))
                .py(px(1.))
                .rounded(crate::ui::palette::corner(4.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.handle_stage_action_click(t.clone(), cx);
                    }),
                )
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(10.))
                        .text_color(p.diff_add_fg)
                        .child("Stage"),
                )
        } else {
            div()
                .id(ElementId::Name(SharedString::from(format!("stage-f-{fi}"))))
                .px(px(5.))
                .py(px(1.))
                .rounded(crate::ui::palette::corner(4.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .opacity(0.45)
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(10.))
                        .text_color(p.ink_3)
                        .child("Stage"),
                )
        };

        let discard_btn = if let Some(reason) = discard_disabled_reason {
            div()
                .id(ElementId::Name(SharedString::from(format!("disc-f-{fi}"))))
                .px(px(5.))
                .py(px(1.))
                .rounded(crate::ui::palette::corner(4.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .opacity(0.45)
                .tooltip(move |window, cx| {
                    Tooltip::new(reason.clone()).build(window, cx)
                })
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(10.))
                        .text_color(p.ink_3)
                        .child("Discard"),
                )
        } else if let Some(t) = target {
            div()
                .id(ElementId::Name(SharedString::from(format!("disc-f-{fi}"))))
                .px(px(5.))
                .py(px(1.))
                .rounded(crate::ui::palette::corner(4.))
                .bg(if is_confirming_discard {
                    p.diff_del_bg
                } else {
                    p.bg_1
                })
                .border_1()
                .border_color(if is_confirming_discard {
                    p.diff_del_fg
                } else {
                    p.line
                })
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.handle_discard_action_click(t.clone(), cx);
                    }),
                )
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(10.))
                        .when(is_confirming_discard, |d| d.font_semibold())
                        .text_color(p.diff_del_fg)
                        .child(if is_confirming_discard {
                            "Confirm discard"
                        } else {
                            "Discard"
                        }),
                )
        } else {
            div()
                .id(ElementId::Name(SharedString::from(format!("disc-f-{fi}"))))
                .px(px(5.))
                .py(px(1.))
                .rounded(crate::ui::palette::corner(4.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .opacity(0.45)
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(10.))
                        .text_color(p.ink_3)
                        .child("Discard"),
                )
        };

        div()
            .pb_1()
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .gap_1()
            .text_size(crate::ui::theme::ts(11.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(p.ink_1)
                    .child(display_label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_color(p.diff_add_fg)
                            .child(format!("+{}", file.added)),
                    )
                    .child(
                        div()
                            .text_color(p.diff_del_fg)
                            .child(format!("-{}", file.removed)),
                    )
                    .child(stage_btn)
                    .child(discard_btn),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{DiffRows, FileRows, Metrics};

    const M: Metrics = Metrics { header: 25, line: 18, row_gap: 4, file_gap: 16 };

    /// One file per slice, one number (its wrapped rows) per line.
    fn rows(files: &[&[u32]]) -> DiffRows {
        let sum = |f: &&[u32]| f.iter().scan(0, |s, n| { *s += n; Some(*s) }).collect();
        let files = files.iter().map(|f| FileRows { hash: 0, wrapped: sum(f) }).collect();
        let mut out = DiffRows { files, ..Default::default() };
        out.place(M);
        out
    }

    #[test]
    fn rows_stack_like_the_laid_out_files() {
        let r = rows(&[&[1, 3], &[], &[1]]);
        assert_eq!([0, 1, 2].map(|i| r.row_top(0, i)), [0, 29, 51]);
        // 51 + three text rows, then the gap between files.
        assert_eq!([r.row_top(1, 0), r.row_top(2, 0), r.row_top(2, 1)], [121, 162, 191]);
        assert_eq!(r.height, 209);
        assert_eq!(rows(&[]).height, 0);
    }

    #[test]
    fn every_position_finds_exactly_the_rows_drawn_there() {
        let long = [1u32, 2].repeat(60);
        let r = rows(&[&[1, 3], &[], &long, &[1], &[]]);
        let flat: Vec<(usize, usize, u64, u64)> = r
            .files
            .iter()
            .enumerate()
            .flat_map(|(f, rows)| {
                let r = &r;
                (0..rows.row_count()).map(move |i| {
                    let top = r.row_top(f, i);
                    (f, i, top, r.tops[f] + rows.row_top(i + 1, &M) - M.row_gap)
                })
            })
            .collect();
        for view in [1u64, 10, 300] {
            for top in 0..r.height + 50 {
                let bottom = top + view;
                let want: Vec<_> = flat
                    .iter()
                    .filter(|row| row.3 > top && row.2 < bottom)
                    .map(|row| (row.0, row.1))
                    .collect();
                let got: Vec<_> = r
                    .visible(top as f64, bottom as f64)
                    .into_iter()
                    .flat_map(|(f, rows)| rows.map(move |i| (f, i)))
                    .collect();
                assert_eq!(got, want, "{top}..{bottom}");
            }
        }
    }
}
