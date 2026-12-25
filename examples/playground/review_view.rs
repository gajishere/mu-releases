use gpui_kit::{
    AnyElement, Context, Div, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
    component::{StyledExt as _, scroll::ScrollableElement as _},
    div, prelude::FluentBuilder as _, px, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::conversation::{DiffHunk, DiffLine, DiffLineKind};
use crate::review::{
    DiffViewMode, REVIEW_DIFF_LINE_H_PX, REVIEW_DIFF_TOP_PAD_PX, REVIEW_HUNK_GAP_PX,
    REVIEW_HUNK_HEADER_H_PX, ReviewState, build_split_rows,
};
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{BadgeTone, chrome_pill, kbd_chip, status_badge};

impl PlaygroundApp {
    pub(crate) fn render_changes_review_stage(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport_w: f32 = window.viewport_size().width.into();
        let split_available = ReviewState::split_available(viewport_w);
        let review = &self.state.review;
        let view_mode = review.effective_view_mode(viewport_w);
        let code_font = self.state.appearance.code_font.clone();
        let rad = px(6.);

        let reviewed_count = review.reviewed_count();
        let total_files = review.total_files();
        let all_reviewed = review.all_reviewed();
        let (hunk_pos, hunk_total) = review.global_hunk_position();
        let can_prev = review.can_prev_change();
        let can_next = review.can_next_change();
        let selected_file = review.selected_file();
        let selected_reviewed = review.is_file_reviewed(selected_file.id);
        let selected_ink = accent_label_ink(p);

        let progress_label = if all_reviewed {
            format!("{reviewed_count}/{total_files} reviewed · Complete")
        } else {
            format!("{reviewed_count}/{total_files} reviewed")
        };

        let toolbar = div()
            .w_full()
            .flex_shrink_0()
            .bg(p.bg_0)
            .border_b_1()
            .border_color(p.line)
            .px_3()
            .py_1p5()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1p5()
                    .min_w_0()
                    .child(
                        chrome_pill("review-back-btn", p, false, rad)
                            .h(px(26.))
                            .px(px(8.))
                            .border_1()
                            .border_color(p.line_strong)
                            .gap_1p5()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.close_changes_review(window, cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/reply.svg")
                                    .size(px(12.))
                                    .text_color(p.ink_2),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(p.ink_1)
                                    .child("Back"),
                            )
                            .child(kbd_chip(p, "Esc")),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .ml(px(2.))
                            .child("Changes"),
                    )
                    .child(status_badge(p, "Local preview", BadgeTone::Neutral))
                    .child(status_badge(
                        p,
                        progress_label,
                        if all_reviewed {
                            BadgeTone::Success
                        } else {
                            BadgeTone::Neutral
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1p5()
                    .child(
                        chrome_pill("review-prev-change-btn", p, false, rad)
                            .h(px(26.))
                            .px(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .when(!can_prev, |d| d.opacity(0.42))
                            .when(can_prev, |d| {
                                d.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.review_prev_change(window, cx);
                                    }),
                                )
                            })
                            .child(
                                svg()
                                    .path("icons/arrow-up.svg")
                                    .size(px(11.))
                                    .text_color(p.ink_2),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_2)
                                    .child("Prev"),
                            )
                            .child(kbd_chip(p, "K")),
                    )
                    .child(
                        div()
                            .px(px(4.))
                            .font_family(code_font.to_string())
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(format!("{hunk_pos}/{hunk_total}")),
                    )
                    .child(
                        chrome_pill("review-next-change-btn", p, false, rad)
                            .h(px(26.))
                            .px(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .when(!can_next, |d| d.opacity(0.42))
                            .when(can_next, |d| {
                                d.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.review_next_change(window, cx);
                                    }),
                                )
                            })
                            .child(
                                svg()
                                    .path("icons/arrow-down.svg")
                                    .size(px(11.))
                                    .text_color(p.ink_2),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_2)
                                    .child("Next"),
                            )
                            .child(kbd_chip(p, "J")),
                    )
                    .when(split_available, |d| d.child(kbd_chip(p, "Ctrl+D"))),
            );

        // Left changed-file list pane
        let left_width = if split_available { px(244.) } else { px(204.) };
        let mut file_list = div()
            .id("review-file-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1p5();

        for (idx, entry) in review.files.iter().enumerate() {
            let is_selected = idx == review.selected_file_idx;
            let is_reviewed = review.is_file_reviewed(entry.id);
            let added = entry.added_count();
            let removed = entry.removed_count();
            let hunks = entry.hunk_count();
            let dir = entry.dir_path();

            file_list = file_list.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "review-file-item-{idx}"
                    ))))
                    .w_full()
                    .px_2p5()
                    .py_2()
                    .rounded(px(6.))
                    .bg(if is_selected { p.signal_soft } else { p.bg_0 })
                    .border_1()
                    .border_color(if is_selected { p.signal } else { p.line })
                    .cursor_pointer()
                    .when(!is_selected, |d| d.hover(|s| s.bg(p.hover)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            this.select_review_file(idx, window, cx);
                        }),
                    )
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .text_color(if is_selected { selected_ink } else { p.ink_1 })
                                    .child(entry.file_name()),
                            )
                            .when(is_reviewed, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .child(
                                            svg()
                                                .path("icons/check.svg")
                                                .size(px(12.))
                                                .text_color(p.diff_add_fg),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(code_font.to_string())
                                    .text_size(px(10.5))
                                    .text_color(p.ink_3)
                                    .child(if dir.is_empty() {
                                        "./".to_string()
                                    } else {
                                        format!("{dir}/")
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .font_family(code_font.to_string())
                                    .text_size(px(10.5))
                                    .font_medium()
                                    .child(
                                        div()
                                            .text_color(p.diff_add_fg)
                                            .child(format!("+{added}")),
                                    )
                                    .child(
                                        div()
                                            .text_color(p.diff_del_fg)
                                            .child(format!("-{removed}")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(10.5))
                            .child(
                                div()
                                    .text_color(p.ink_3)
                                    .child(format!(
                                        "{hunks} {}",
                                        if hunks == 1 { "hunk" } else { "hunks" }
                                    )),
                            )
                            .child(
                                div()
                                    .font_medium()
                                    .text_color(if is_reviewed { p.diff_add_fg } else { p.ink_3 })
                                    .child(if is_reviewed { "Reviewed" } else { "Unreviewed" }),
                            ),
                    ),
            );
        }

        let left_pane = div()
            .w(left_width)
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .bg(p.bg_1)
            .border_r_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_semibold()
                            .text_color(p.ink_2)
                            .child(format!("Files ({total_files})")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .font_family(code_font.to_string())
                            .text_size(px(11.))
                            .font_medium()
                            .child(
                                div()
                                    .text_color(p.diff_add_fg)
                                    .child(format!("+{}", review.total_added_count())),
                            )
                            .child(
                                div()
                                    .text_color(p.diff_del_fg)
                                    .child(format!("-{}", review.total_removed_count())),
                            ),
                    ),
            )
            .child(file_list)
            .when(all_reviewed, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .mx_2()
                        .mb_2()
                        .px_2p5()
                        .py_2()
                        .rounded(px(6.))
                        .bg(p.diff_add_bg)
                        .border_1()
                        .border_color(p.line_strong)
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    svg()
                                        .path("icons/check.svg")
                                        .size(px(12.))
                                        .text_color(p.diff_add_fg),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_semibold()
                                        .text_color(p.ink_1)
                                        .child(format!("All {total_files} files reviewed")),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.ink_2)
                                .child("Local preview · no changes staged"),
                        ),
                )
            });

        // Right dominant diff pane
        let file_header = div()
            .w_full()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .bg(p.bg_1)
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        svg()
                            .path("icons/files.svg")
                            .size(px(13.))
                            .text_color(p.ink_3),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(code_font.to_string())
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .child(selected_file.diff.file_path),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .font_family(code_font.to_string())
                            .text_size(px(11.))
                            .font_medium()
                            .child(
                                div()
                                    .text_color(p.diff_add_fg)
                                    .child(format!("+{}", selected_file.added_count())),
                            )
                            .child(
                                div()
                                    .text_color(p.diff_del_fg)
                                    .child(format!("-{}", selected_file.removed_count())),
                            ),
                    )
                    .child(
                        div()
                            .font_family(code_font.to_string())
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(format!(
                                "Hunk {}/{}",
                                review.active_hunk_idx + 1,
                                selected_file.hunk_count()
                            )),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(split_available, |d| {
                        d.child(self.render_diff_mode_switch(p, view_mode, cx))
                    })
                    .child(
                        div()
                            .id("review-toggle-reviewed-btn")
                            .h(px(26.))
                            .px(px(9.))
                            .rounded(rad)
                            .bg(if selected_reviewed {
                                p.diff_add_bg
                            } else {
                                p.bg_2
                            })
                            .border_1()
                            .border_color(if selected_reviewed {
                                p.diff_add_fg
                            } else {
                                p.line_strong
                            })
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .active(|s| s.opacity(0.76))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.toggle_selected_review_file_reviewed(cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/check.svg")
                                    .size(px(12.))
                                    .text_color(if selected_reviewed {
                                        p.diff_add_fg
                                    } else {
                                        p.ink_3
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_medium()
                                    .text_color(if selected_reviewed {
                                        p.diff_add_fg
                                    } else {
                                        p.ink_1
                                    })
                                    .child(if selected_reviewed {
                                        "Reviewed"
                                    } else {
                                        "Mark reviewed"
                                    }),
                            ),
                    ),
            );

        let mut hunks_col = div()
            .w_full()
            .px_3()
            .py(px(REVIEW_DIFF_TOP_PAD_PX))
            .flex()
            .flex_col()
            .gap(px(REVIEW_HUNK_GAP_PX));

        let total_file_hunks = selected_file.hunk_count();
        for (hunk_idx, hunk) in selected_file.diff.hunks.iter().enumerate() {
            let is_active = hunk_idx == review.active_hunk_idx;
            hunks_col = hunks_col.child(self.render_review_hunk_card(
                hunk_idx,
                total_file_hunks,
                hunk,
                is_active,
                view_mode,
                p,
                &code_font,
                cx,
            ));
        }

        let right_pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .bg(p.bg_0)
            .flex()
            .flex_col()
            .child(file_header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("review-diff-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.review_diff_scroll_handle)
                            .child(hunks_col),
                    )
                    .vertical_scrollbar(&self.review_diff_scroll_handle),
            );

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(p.bg_0)
            .child(toolbar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .child(left_pane)
                    .child(right_pane),
            )
            .into_any_element()
    }

    fn render_diff_mode_switch(
        &self,
        p: &OledPalette,
        active_mode: DiffViewMode,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected_ink = accent_label_ink(p);
        let mut group = div()
            .h(px(26.))
            .p(px(2.))
            .rounded(px(6.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap(px(2.));

        for mode in [DiffViewMode::Unified, DiffViewMode::Split] {
            let is_active = active_mode == mode;
            let id = match mode {
                DiffViewMode::Unified => "review-mode-unified",
                DiffViewMode::Split => "review-mode-split",
            };
            group = group.child(
                div()
                    .id(id)
                    .h_full()
                    .px(px(7.))
                    .rounded(px(4.))
                    .bg(if is_active { p.signal_soft } else { p.bg_2 })
                    .border_1()
                    .border_color(if is_active { p.signal } else { p.bg_2 })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(!is_active, |d| d.hover(|s| s.bg(p.hover)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            this.set_review_view_mode(mode, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(if is_active { selected_ink } else { p.ink_2 })
                            .child(mode.label()),
                    ),
            );
        }

        group
    }

    #[allow(clippy::too_many_arguments)]
    fn render_review_hunk_card(
        &self,
        hunk_idx: usize,
        total_hunks: usize,
        hunk: &DiffHunk,
        is_active: bool,
        view_mode: DiffViewMode,
        p: &OledPalette,
        code_font: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected_ink = accent_label_ink(p);
        let header = div()
            .id(ElementId::Name(SharedString::from(format!(
                "review-hunk-header-{hunk_idx}"
            ))))
            .w_full()
            .h(px(REVIEW_HUNK_HEADER_H_PX))
            .px_2p5()
            .bg(if is_active { p.signal_soft } else { p.bg_2 })
            .border_b_1()
            .border_color(if is_active { p.signal } else { p.line })
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    this.select_review_hunk(hunk_idx, window, cx);
                }),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(code_font.to_string())
                    .text_size(px(11.))
                    .text_color(if is_active { p.ink_1 } else { p.ink_2 })
                    .child(hunk.header),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .font_medium()
                    .text_color(if is_active { selected_ink } else { p.ink_3 })
                    .child(if is_active {
                        format!("Active · Hunk {}/{total_hunks}", hunk_idx + 1)
                    } else {
                        format!("Hunk {}/{total_hunks}", hunk_idx + 1)
                    }),
            );

        let body = match view_mode {
            DiffViewMode::Unified => render_unified_hunk_lines(hunk.lines, p, code_font),
            DiffViewMode::Split => render_split_hunk_lines(hunk.lines, p, code_font),
        };

        div()
            .w_full()
            .min_w_0()
            .rounded(px(7.))
            .bg(p.bg_1)
            .border_1()
            .border_color(if is_active { p.signal } else { p.line_strong })
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_x_scrollbar()
                    .child(body),
            )
    }
}

fn render_unified_hunk_lines(lines: &[DiffLine], p: &OledPalette, code_font: &str) -> Div {
    let mut rows = div()
        .min_w_full()
        .py(px(4.))
        .font_family(code_font.to_string())
        .text_size(px(12.))
        .line_height(px(REVIEW_DIFF_LINE_H_PX))
        .flex()
        .flex_col();

    for line in lines {
        let (row_bg, marker, marker_fg, text_fg) = match line.kind {
            DiffLineKind::Context => (None, " ", p.ink_3, p.ink_2),
            DiffLineKind::Added => (Some(p.diff_add_bg), "+", p.diff_add_fg, p.ink_1),
            DiffLineKind::Removed => (Some(p.diff_del_bg), "-", p.diff_del_fg, p.ink_1),
        };
        let old_str = line.old_line.map_or_else(String::new, |n| n.to_string());
        let new_str = line.new_line.map_or_else(String::new, |n| n.to_string());
        let text = if line.text.is_empty() { " " } else { line.text };

        rows = rows.child(
            div()
                .w_full()
                .h(px(REVIEW_DIFF_LINE_H_PX))
                .px_2()
                .when_some(row_bg, |d, bg| d.bg(bg))
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .w(px(30.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(px(10.5))
                        .text_color(p.ink_3)
                        .child(old_str),
                )
                .child(
                    div()
                        .w(px(30.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(px(10.5))
                        .text_color(p.ink_3)
                        .child(new_str),
                )
                .child(
                    div()
                        .w(px(12.))
                        .flex_shrink_0()
                        .text_center()
                        .font_semibold()
                        .text_color(marker_fg)
                        .child(marker),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .pr_4()
                        .text_color(text_fg)
                        .child(text),
                ),
        );
    }

    rows
}

fn render_split_hunk_lines(lines: &[DiffLine], p: &OledPalette, code_font: &str) -> Div {
    let split_rows = build_split_rows(lines);

    let mut rows = div()
        .w_full()
        .py(px(4.))
        .font_family(code_font.to_string())
        .text_size(px(11.5))
        .line_height(px(18.))
        .flex()
        .flex_col();

    for row in split_rows {
        let left_cell = render_split_cell(row.left, true, p);
        let right_cell = render_split_cell(row.right, false, p);

        rows = rows.child(
            div()
                .w_full()
                .min_h(px(REVIEW_DIFF_LINE_H_PX))
                .flex()
                .items_stretch()
                .child(left_cell)
                .child(right_cell),
        );
    }

    rows
}

fn render_split_cell(line: Option<DiffLine>, is_left: bool, p: &OledPalette) -> Div {
    let base = div()
        .w_1_2()
        .min_w_0()
        .px_2()
        .py(px(1.))
        .flex()
        .items_start()
        .gap_1p5()
        .when(is_left, |d| d.border_r_1().border_color(p.line));

    let Some(line) = line else {
        return base.bg(p.bg_2).child(div().text_color(p.ink_3).child(" "));
    };

    let (row_bg, line_no, marker, marker_fg, text_fg) = match line.kind {
        DiffLineKind::Context => {
            let num = if is_left { line.old_line } else { line.new_line };
            (None, num, " ", p.ink_3, p.ink_2)
        }
        DiffLineKind::Removed => (
            Some(p.diff_del_bg),
            line.old_line,
            "-",
            p.diff_del_fg,
            p.ink_1,
        ),
        DiffLineKind::Added => (
            Some(p.diff_add_bg),
            line.new_line,
            "+",
            p.diff_add_fg,
            p.ink_1,
        ),
    };
    let num_str = line_no.map_or_else(String::new, |n| n.to_string());
    let text = if line.text.is_empty() { " " } else { line.text };

    base.when_some(row_bg, |d, bg| d.bg(bg))
        .child(
            div()
                .w(px(28.))
                .flex_shrink_0()
                .text_right()
                .text_size(px(10.5))
                .text_color(p.ink_3)
                .child(num_str),
        )
        .child(
            div()
                .w(px(12.))
                .flex_shrink_0()
                .text_center()
                .font_semibold()
                .text_color(marker_fg)
                .child(marker),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(text_fg)
                .child(text),
        )
}
