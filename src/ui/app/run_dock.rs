//! Run dock: the live Steps checklist and the Activity timeline share one card, rendered as the
//! last item of the transcript so it scrolls with the chat instead of covering it. Only one tab's
//! body is open at a time, each body is height-capped, and the folded header still carries both
//! summaries.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled, component::StyledExt as _, div,
    prelude::FluentBuilder as _, px, svg,
};

use super::MuApp;
use crate::model::{ChecklistItem, ChecklistStatus};
use crate::ui::activity::format_duration;
use crate::ui::live_layer::{live_text, pulse_abs_sine, pulse_half_sine, scene_pulse};
use crate::ui::primitives::surface_card;

/// Step rows shown before the list scrolls.
const VISIBLE_STEPS: usize = 7;
const STEP_ROW_H: f32 = 23.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RunDockTab {
    #[default]
    Steps,
    Activity,
}

#[derive(Default)]
pub(crate) struct RunDockState {
    pub(crate) tab: RunDockTab,
    pub(crate) folded: bool,
    /// Long checklists fold their leading finished steps into one row unless this is set.
    pub(crate) show_done: bool,
}

/// Which tab is actually shown, given which ones have content.
pub(crate) fn effective_tab(chosen: RunDockTab, has_steps: bool, has_activity: bool) -> RunDockTab {
    match (has_steps, has_activity) {
        (true, false) => RunDockTab::Steps,
        (false, true) => RunDockTab::Activity,
        _ => chosen,
    }
}

/// How many leading finished steps collapse into a single "N done" row (0 = none).
pub(crate) fn collapsed_done_count(items: &[ChecklistItem], show_done: bool) -> usize {
    if show_done || items.len() <= VISIBLE_STEPS {
        return 0;
    }
    let lead_done = items
        .iter()
        .take_while(|i| i.status == ChecklistStatus::Done)
        .count();
    // Folding a single row saves nothing.
    if lead_done >= 2 { lead_done } else { 0 }
}

impl MuApp {
    fn select_run_dock_tab(&mut self, tab: RunDockTab, cx: &mut Context<Self>) {
        // Compare against the tab actually shown: a stored tab with no content is not "open".
        let shown = effective_tab(
            self.run_dock.tab,
            !self.active_session().checklist.is_empty(),
            self.has_activity(),
        );
        if shown == tab && !self.run_dock.folded {
            self.run_dock.folded = true;
        } else {
            self.run_dock.tab = tab;
            self.run_dock.folded = false;
        }
        cx.notify();
    }

    pub(super) fn render_run_dock(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Checklists);
        let has_steps = !self.active_session().checklist.is_empty();
        let has_activity = self.has_activity();
        if !has_steps && !has_activity {
            return None;
        }
        let p = self.palette();
        let tab = effective_tab(self.run_dock.tab, has_steps, has_activity);
        let folded = self.run_dock.folded;
        let running = self.is_running();
        let items = &self.active_session().checklist;
        let done_n = items
            .iter()
            .filter(|i| i.status == ChecklistStatus::Done)
            .count();
        let failed = items.iter().any(|i| i.status == ChecklistStatus::Failed);
        let current_step = items
            .iter()
            .find(|i| i.status == ChecklistStatus::InProgress)
            .map(|i| i.title.clone());

        let tab_button = |id: &'static str, this_tab: RunDockTab| {
            let open = tab == this_tab && !folded;
            div()
                .id(id)
                .h(px(22.))
                .px(px(8.))
                .rounded(crate::ui::palette::corner(6.))
                .flex()
                .items_center()
                .gap_1p5()
                .flex_shrink_0()
                .cursor_pointer()
                .when(open, |d| d.bg(p.bg_2))
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.select_run_dock_tab(this_tab, cx);
                    }),
                )
        };
        let tab_label = |text: &'static str, open: bool| {
            div()
                .text_size(crate::ui::theme::ts(11.5))
                .font_medium()
                .text_color(if open { p.ink_1 } else { p.ink_2 })
                .child(text)
        };

        let mut tabs = div().flex().items_center().gap_0p5().flex_shrink_0();
        if has_steps {
            let open = tab == RunDockTab::Steps && !folded;
            tabs = tabs.child(
                tab_button("run-dock-tab-steps", RunDockTab::Steps)
                    .child(tab_label("Steps", open))
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(11.))
                            .text_color(if failed { p.diff_del_fg } else { p.ink_3 })
                            .child(format!("{done_n}/{}", items.len())),
                    ),
            );
        }
        if let Some((live, total_ms)) = self.activity_summary() {
            let open = tab == RunDockTab::Activity && !folded;
            let live_clock: AnyElement = if live {
                let snap_at = std::time::Instant::now();
                live_text("run-dock-activity-clock", None, move |_| {
                    let ms = total_ms.saturating_add(snap_at.elapsed().as_millis() as u32);
                    div()
                        .min_w(px(32.))
                        .flex_shrink_0()
                        .child(format_duration(ms))
                        .into_any_element()
                })
                .into_any_element()
            } else {
                format_duration(total_ms).into_any_element()
            };
            tabs = tabs.child(
                tab_button("run-dock-tab-activity", RunDockTab::Activity)
                    .when(live, |d| {
                        let dot = div().w(px(6.)).h(px(6.)).rounded_full().bg(p.signal);
                        d.child(if self.motion().allow_ambient_pulse() {
                            scene_pulse(pulse_half_sine(1400, 0.0, 0.4, 1.0), dot)
                        } else {
                            dot.into_any_element()
                        })
                    })
                    .child(tab_label("Activity", open))
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(11.))
                            .text_color(p.ink_3)
                            .child(live_clock),
                    ),
            );
        }

        // The current step stays readable whenever the step list itself is not on screen.
        let steps_body_visible = tab == RunDockTab::Steps && !folded;
        let live_line = current_step.filter(|_| !steps_body_visible).map(|title| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(crate::ui::theme::ts(11.5))
                .text_color(p.ink_2)
                .child(title)
        });

        // × acts on the open tab: clear finished steps, or hide the activity timeline.
        let close_action = match tab {
            RunDockTab::Steps if !running => Some("Clear steps"),
            RunDockTab::Activity => Some("Hide activity"),
            _ => None,
        };
        let icon_btn = |id: &'static str, icon: &'static str| {
            div()
                .id(id)
                .w(px(22.))
                .h(px(22.))
                .rounded(crate::ui::palette::corner(6.))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .child(svg().path(icon).size(px(12.)).text_color(p.ink_3))
        };

        let header = div()
            .px(px(4.))
            .py(px(4.))
            .flex()
            .items_center()
            .gap_2()
            .child(tabs)
            .child(live_line.unwrap_or_else(|| div().flex_1()))
            .child(
                icon_btn(
                    "run-dock-fold",
                    if folded {
                        "icons/chevron-right.svg"
                    } else {
                        "icons/chevron-down.svg"
                    },
                )
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(if folded {
                        "Show details"
                    } else {
                        "Fold"
                    })
                    .build(window, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.run_dock.folded = !this.run_dock.folded;
                        cx.notify();
                    }),
                ),
            )
            .when_some(close_action, |d, label| {
                d.child(
                    icon_btn("run-dock-close", "icons/close.svg")
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                match tab {
                                    RunDockTab::Steps => {
                                        this.active_session_mut().checklist.clear();
                                        this.run_dock.show_done = false;
                                        this.persist_sessions(cx);
                                    }
                                    RunDockTab::Activity => this.activity.open = false,
                                }
                                cx.notify();
                            }),
                        ),
                )
            });

        let body = if folded {
            None
        } else {
            match tab {
                RunDockTab::Steps => Some(self.render_steps_body(cx)),
                RunDockTab::Activity => self.render_activity_body(cx),
            }
        };

        Some(
            surface_card(&p, false, crate::ui::palette::corner(10.))
                .id("run-dock")
                .relative()
                .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Checklists))
                .child(header)
                .when_some(body, |d, body| {
                    d.child(div().border_t_1().border_color(p.line).child(body))
                })
                .into_any_element(),
        )
    }

    fn render_steps_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Checklists);
        let p = self.palette();
        let items = &self.active_session().checklist;
        let hidden_done = collapsed_done_count(items, self.run_dock.show_done);

        let mut list = div()
            .id("run-dock-steps")
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1p5()
            .when_some(crate::ui::theme::number(crate::ui::theme::tokens::Area::Checklists, crate::ui::theme::tokens::Role::Gap), |d, v| d.gap(px(v)))
            .max_h(px(STEP_ROW_H * VISIBLE_STEPS as f32 + 16.))
            .overflow_y_scroll();

        if hidden_done > 0 {
            list = list.child(
                div()
                    .id("run-dock-done-row")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            this.run_dock.show_done = true;
                            cx.notify();
                        }),
                    )
                    .child(self.step_indicator(usize::MAX, ChecklistStatus::Done))
                    .child(
                        div()
                            .text_size(self.fs(12.5))
                            .line_height(px(17.))
                            .text_color(p.ink_3)
                            .hover(|s| s.text_color(p.ink_1))
                            .child(format!("{hidden_done} steps done")),
                    ),
            );
        }

        for (ci, item) in items.iter().enumerate().skip(hidden_done) {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(self.step_indicator(ci, item.status))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(self.fs(12.5))
                            .line_height(px(17.))
                            .when(item.status == ChecklistStatus::InProgress, |d| {
                                d.font_medium()
                            })
                            .text_color(match item.status {
                                ChecklistStatus::Done => p.ink_3,
                                ChecklistStatus::Failed => p.diff_del_fg,
                                ChecklistStatus::InProgress | ChecklistStatus::Pending => p.ink_1,
                            })
                            .child(item.title.clone()),
                    ),
            );
        }
        list.into_any_element()
    }

    /// Circled check / 2x2 pulsing dots / hollow circle / circled cross.
    fn step_indicator(&self, _ci: usize, status: ChecklistStatus) -> AnyElement {
        use crate::ui::theme::{self, tokens::{Area, Role}};
        let p = self.palette();
        let mark = theme::choice(Area::Checklists, Role::Mark);
        let (square, bare) = (mark.as_deref() == Some("square"), mark.as_deref() == Some("check"));
        let done = if theme::style(Area::Checklists, |s| s.values.contains_key(&Role::Success)).unwrap_or(false) { p.diff_add_fg } else { p.ink_3 };
        let ring = || {
            div()
                .w(px(15.))
                .h(px(15.))
                .flex_shrink_0()
                .map(|d| if square { d.rounded(px(3.)) } else { d.rounded_full() })
                .when(!bare || status == ChecklistStatus::Pending, |d| d.border_1())
                .flex()
                .items_center()
                .justify_center()
        };
        match status {
            ChecklistStatus::Done => ring()
                .border_color(done)
                .child(svg().path("icons/check.svg").size(px(if bare { 12. } else { 9. })).text_color(done))
                .into_any_element(),
            ChecklistStatus::Pending => ring().border_color(p.ink_3).into_any_element(),
            ChecklistStatus::Failed => ring()
                .border_color(p.diff_del_fg)
                .child(svg().path("icons/close.svg").size(px(9.)).text_color(p.diff_del_fg))
                .into_any_element(),
            ChecklistStatus::InProgress => {
                let animate_pulse = self.motion().allow_ambient_pulse();
                let dot = |_dot_i: usize, phase: f32| -> AnyElement {
                    let d = div().w(px(4.)).h(px(4.)).rounded_full().bg(p.ink_1);
                    if animate_pulse {
                        scene_pulse(pulse_abs_sine(900, phase, 0.25, 1.0), d)
                    } else {
                        d.opacity(0.65).into_any_element()
                    }
                };
                let pair = |a: AnyElement, b: AnyElement| {
                    div().flex().items_center().gap(px(2.5)).child(a).child(b)
                };
                div()
                    .w(px(15.))
                    .h(px(15.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.5))
                    .child(pair(dot(0, 0.0), dot(1, 0.25)))
                    .child(pair(dot(2, 0.5), dot(3, 0.75)))
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(statuses: &[ChecklistStatus]) -> Vec<ChecklistItem> {
        statuses
            .iter()
            .enumerate()
            .map(|(i, s)| ChecklistItem {
                title: format!("step {i}"),
                status: *s,
            })
            .collect()
    }

    #[test]
    fn effective_tab_falls_back_to_the_tab_with_content() {
        use RunDockTab::*;
        assert_eq!(effective_tab(Activity, true, false), Steps);
        assert_eq!(effective_tab(Steps, false, true), Activity);
        assert_eq!(effective_tab(Activity, true, true), Activity);
    }

    #[test]
    fn long_checklists_fold_leading_done_steps() {
        use ChecklistStatus::*;
        let short = steps(&[Done, Done, InProgress]);
        assert_eq!(collapsed_done_count(&short, false), 0);
        let long = steps(&[Done, Done, Done, Done, InProgress, Pending, Pending, Pending]);
        assert_eq!(collapsed_done_count(&long, false), 4);
        assert_eq!(collapsed_done_count(&long, true), 0);
        let one_done = steps(&[Done, InProgress, Pending, Pending, Pending, Pending, Pending, Pending]);
        assert_eq!(collapsed_done_count(&one_done, false), 0);
    }
}
